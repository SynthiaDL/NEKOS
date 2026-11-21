//! Generic physical conversation locks and backend-configured rotation.
use std::{
    collections::HashMap,
    sync::{Arc, Weak},
};
use tokio::sync::Mutex;

/// Serialize calls sharing one persisted provider conversation.
#[derive(Default)]
pub(crate) struct ConversationLocks(Mutex<ConversationLockMap>);
type ConversationLockMap = HashMap<(String, String), Weak<Mutex<()>>>;

impl ConversationLocks {
    pub(crate) async fn get(&self, session_id: &str, conversation_key: &str) -> Arc<Mutex<()>> {
        let mut locks = self.0.lock().await;
        // The registry does not own idle lanes. Serialize upgrade/replacement so
        // all live owners and waiters for a key still share exactly one mutex.
        locks.retain(|_, lock| lock.strong_count() > 0);
        let entry = locks
            .entry((session_id.into(), conversation_key.into()))
            .or_default();
        if let Some(lock) = entry.upgrade() {
            return lock;
        }
        let lock = Arc::new(Mutex::new(()));
        *entry = Arc::downgrade(&lock);
        lock
    }
}

/// All readers and writers of a reusable physical conversation share this lease.
pub(crate) struct ConversationLease {
    _local: tokio::sync::OwnedMutexGuard<()>,
    _file: Option<std::fs::File>,
    pub(crate) release_notice: Option<tokio::sync::oneshot::Sender<()>>,
}

impl ConversationLease {
    pub(crate) async fn acquire(
        store: Option<&nekos_storage::Storage>,
        session: &str,
        key: &str,
    ) -> crate::Result<Self> {
        let local = crate::shared_locks()
            .get(session, key)
            .await
            .lock_owned()
            .await;
        let file =
            if let Some(store) = store.filter(|s| s.path() != std::path::Path::new(":memory:")) {
                let database = store.path().to_owned();
                let suffix = format!(
                    ".base-{:032x}.lock",
                    xxhash_rust::xxh3::xxh3_128(key.as_bytes())
                );
                let file = tokio::task::spawn_blocking(move || {
                    let mut path = database.canonicalize()?.into_os_string();
                    path.push(suffix);
                    std::fs::File::options()
                        .read(true)
                        .write(true)
                        .create(true)
                        .truncate(false)
                        .open(path)
                })
                .await??;
                loop {
                    match file.try_lock() {
                        Ok(()) => break,
                        Err(std::fs::TryLockError::WouldBlock) => {
                            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                        }
                        Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
                    }
                }
                Some(file)
            } else {
                None
            };
        Ok(Self {
            _local: local,
            _file: file,
            release_notice: None,
        })
    }
}

/// Minimum relative net token savings required to justify reusing a session
/// instead of starting fresh (`n = 1`). Below this threshold, reuse adds context
/// length and tail latency without meaningful cost reduction.
const MIN_REUSE_SAVINGS_RATIO: f64 = 0.10;

/// Backend-configured economic period. No provider prices are inferred here.
/// Returns `Some(1)` when even optimal reuse saves less than `MIN_REUSE_SAVINGS_RATIO`
/// compared to starting fresh every call.
#[allow(
    clippy::cast_precision_loss,
    reason = "the economic cost model is a floating-point estimate of token counts and periods"
)]
pub(crate) fn economic_period_for(clean: u64, growth: u64, read_ratio: f64) -> Option<u64> {
    if clean == 0 || growth == 0 {
        return None;
    }
    let a = (1.0 - read_ratio) * clean.saturating_sub(growth) as f64;
    if a < MIN_REUSE_SAVINGS_RATIO * clean as f64 {
        return Some(1);
    }
    let b = read_ratio * growth as f64 / 2.0;
    let optimum = (a / b).sqrt().floor().max(2.0);
    // u64::MAX rounds up to 2^64 in f64. An unrepresentable period
    // cannot be reached by the call counter; hard input limits still apply.
    if !optimum.is_finite() || optimum >= 18_446_744_073_709_551_616.0 {
        return None;
    }
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "optimum is explicitly floored, finite, and in [2, 2^64)"
    )]
    let low = optimum as u64;
    let high = low.checked_add(1)?;
    let cost = |n: u64| a / n as f64 + b * (n - 1) as f64;
    let best = if cost(high) < cost(low) { high } else { low };
    let savings_ratio = (a - cost(best)) / clean as f64;
    if savings_ratio < MIN_REUSE_SAVINGS_RATIO {
        return Some(1);
    }
    Some(best)
}

#[cfg(test)]
mod tests {
    use super::{ConversationLocks, economic_period_for};
    use std::sync::Arc;

    #[tokio::test]
    async fn live_lanes_share_a_lock_and_retired_keys_are_reclaimed() {
        let locks = ConversationLocks::default();
        let first = locks.get("session", "lane").await;
        let guard = Arc::clone(&first).lock_owned().await;
        let weak = Arc::downgrade(&first);
        drop(first);
        let second = locks.get("session", "lane").await;
        assert!(Arc::ptr_eq(&second, &weak.upgrade().unwrap()));
        assert!(second.try_lock().is_err());
        drop(guard);
        assert!(second.try_lock().is_ok());
        drop(second);
        assert!(weak.upgrade().is_none());
        for index in 0..100 {
            drop(locks.get("session", &index.to_string()).await);
        }
        let active = locks.get("session", "active").await;
        assert_eq!(locks.0.lock().await.len(), 1);
        assert!(Arc::ptr_eq(&active, &locks.get("session", "active").await));
    }

    #[test]
    fn economic_periods_outside_the_counter_range_do_not_overflow() {
        assert_eq!(economic_period_for(100, 10, 1e-300), None);
        assert_eq!(economic_period_for(u64::MAX, 1, f64::from_bits(1)), None);
        assert_eq!(economic_period_for(10, 100, 0.1), Some(1));
        // Full-history snapshot where reuse only saves ~3.4% (< 10%) rotates immediately (`n = 1`).
        assert_eq!(economic_period_for(155_000, 129_000, 0.1), Some(1));
        assert!(economic_period_for(100, 10, 1e-30).is_some_and(|period| period > 1_000_000));
    }
    #[test]
    fn economic_rotation_uses_the_configured_backend_price() {
        assert_eq!(economic_period_for(40000, 6000, 0.1), Some(10));
        assert!(economic_period_for(40000, 6000, 0.5).unwrap() < 10);
        assert_eq!(economic_period_for(0, 6000, 0.1), None);
        assert_eq!(economic_period_for(40000, 0, 0.1), None);
    }
}
