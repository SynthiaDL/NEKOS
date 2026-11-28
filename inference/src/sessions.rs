//! Owned inference lanes, explicit prefix-cache coordination and cost-based rotation.
use std::{
    collections::HashMap,
    sync::{Arc, Weak},
};
use tokio::sync::Mutex;

/// Serialize explicit prefix-cache creation and renewal for one cache key.
#[derive(Default)]
pub(crate) struct PrefixCacheLocks(Mutex<PrefixCacheLockMap>);
type PrefixCacheLockMap = HashMap<(String, String), Weak<Mutex<()>>>;

impl PrefixCacheLocks {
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

/// Explicit ownership shared by one foreground and its inference tasks.
#[derive(Clone)]
pub struct SessionLanes {
    owner: Arc<nekos_storage::ForegroundOwner>,
    registry: Arc<std::sync::OnceLock<tokio::sync::mpsc::UnboundedSender<LaneEvent>>>,
    tasks: tokio_util::task::TaskTracker,
    pub(crate) finalizers: tokio_util::task::TaskTracker,
    pub(crate) stop: tokio_util::sync::CancellationToken,
}

struct CachedWorker {
    key: String,
    worker: crate::LiveWorker,
}
struct LaneGrant {
    cached: Option<CachedWorker>,
    returned: tokio::sync::oneshot::Sender<Option<CachedWorker>>,
    cleanup: tokio_util::task::TaskTracker,
}
type Waiter = tokio::sync::oneshot::Sender<LaneGrant>;
#[derive(Clone, Hash, PartialEq, Eq)]
pub(crate) enum LaneKey {
    Component(String),
    Base(String),
}
enum LaneEvent {
    Acquire(LaneKey, Waiter),
    Empty(LaneKey, u64),
}
type Queue = tokio::sync::mpsc::UnboundedSender<(u64, Waiter)>;

/// Each lane transfers its state to exactly one request at a time, including
/// cancellation cleanup. A cancelled waiter leaves the previous worker intact.
async fn serve_lane(
    mut requests: tokio::sync::mpsc::UnboundedReceiver<(u64, Waiter)>,
    lane: LaneKey,
    registry: tokio::sync::mpsc::WeakUnboundedSender<LaneEvent>,
) {
    let mut completed = None;
    let mut cached: Option<CachedWorker> = None;
    let cleanup = tokio_util::task::TaskTracker::new();
    cleanup.close();
    loop {
        cleanup.wait().await;
        if cached.is_none()
            && let Some(sequence) = completed.take()
            && let Some(registry) = registry.upgrade()
        {
            let _ = registry.send(LaneEvent::Empty(lane.clone(), sequence));
        }
        let waiter = if let Some(worker) = &mut cached {
            tokio::select! {
                biased;
                _ = worker.worker.generation.changed() => { cached.take(); continue; }
                next = requests.recv() => next,
            }
        } else {
            requests.recv().await
        };
        let Some((sequence, waiter)) = waiter else {
            break;
        };
        completed = Some(sequence);
        let (returned, finished) = tokio::sync::oneshot::channel();
        let grant = LaneGrant {
            cached,
            returned,
            cleanup: cleanup.clone(),
        };
        cached = match waiter.send(grant) {
            Ok(()) => finished.await.unwrap_or(None),
            Err(unused) => unused.cached,
        };
    }
    drop(cached);
    cleanup.wait().await;
}

impl SessionLanes {
    pub fn new(owner: Arc<nekos_storage::SessionOwner>) -> crate::Result<Self> {
        Ok(Self::for_owner(Arc::new(
            nekos_storage::ForegroundOwner::claim(owner)?,
        )))
    }

    fn for_owner(owner: Arc<nekos_storage::ForegroundOwner>) -> Self {
        Self {
            owner,
            registry: Arc::default(),
            tasks: tokio_util::task::TaskTracker::new(),
            finalizers: tokio_util::task::TaskTracker::new(),
            stop: tokio_util::sync::CancellationToken::new(),
        }
    }

    pub fn owner(&self) -> &Arc<nekos_storage::SessionOwner> {
        self.owner.owner()
    }

    pub async fn reset(&mut self) {
        let fresh = Self::for_owner(self.owner.clone());
        std::mem::replace(self, fresh).close().await;
    }

    pub async fn close(self) {
        self.finalizers.close();
        self.finalizers.wait().await;
        self.stop.cancel();
        self.tasks.close();
        self.tasks.wait().await;
    }

    pub(crate) async fn lease(&self, lane: LaneKey, key: &str) -> crate::Result<ConversationLease> {
        use tokio::sync::mpsc;
        if self.stop.is_cancelled() {
            return Err(crate::Error::Incomplete("session lanes closed".into()));
        }
        let registry = self.registry.get_or_init(|| {
            let (tx, mut incoming) = mpsc::unbounded_channel::<LaneEvent>();
            let registry = tx.downgrade();
            let tasks = self.tasks.clone();
            let stop = self.stop.clone();
            let owner = self.owner.clone();
            tasks.clone().spawn(async move {
                let mut entries: HashMap<LaneKey, (u64, Queue)> = HashMap::new();
                let mut sequence = 0;
                while let Some(event) = tokio::select! { biased; () = stop.cancelled() => None, e = incoming.recv() => e } {
                    match event {
                        LaneEvent::Acquire(lane, waiter) => {
                            sequence += 1;
                            let (latest, queue) = entries.entry(lane.clone()).or_insert_with(|| {
                                let (queue, requests) = mpsc::unbounded_channel();
                                let owner = owner.clone();
                                let registry = registry.clone();
                                tasks.spawn(async move {
                                    let _owner = owner;
                                    serve_lane(requests, lane, registry).await;
                                });
                                (sequence, queue)
                            });
                            *latest = sequence;
                            let _ = queue.send((sequence, waiter));
                        }
                        // A queued successor still needs this lane, even if its
                        // predecessor returned no process. Retire only after both agree.
                        LaneEvent::Empty(lane, completed) => {
                            if entries.get(&lane).is_some_and(|(latest, _)| *latest == completed) {
                                entries.remove(&lane);
                            }
                        }
                    }
                }
            });
            tx
        });
        let (waiter, grant) = tokio::sync::oneshot::channel();
        registry
            .send(LaneEvent::Acquire(lane, waiter))
            .map_err(|_| crate::Error::Incomplete("session lanes closed".into()))?;
        let grant = grant
            .await
            .map_err(|_| crate::Error::Incomplete("lane closed".into()))?;
        Ok(ConversationLease {
            _owner: self.owner.clone(),
            grant: Some(grant),
            key: key.into(),
            release_notice: None,
        })
    }
}

pub(crate) struct ConversationLease {
    _owner: Arc<nekos_storage::ForegroundOwner>,
    grant: Option<LaneGrant>,
    key: String,
    pub(crate) release_notice: Option<tokio::sync::oneshot::Sender<()>>,
}
impl ConversationLease {
    pub(crate) fn cleanup(&self) -> tokio_util::task::TaskTracker {
        self.grant.as_ref().expect("checked out").cleanup.clone()
    }
    pub(crate) async fn begin_call(&mut self) {
        if let Some(grant) = self.grant.as_mut() {
            grant.cached.take_if(|w| w.key != self.key);
            grant.cleanup.wait().await;
        }
    }
    pub(crate) fn take_worker(&mut self) -> Option<crate::LiveWorker> {
        self.grant
            .as_mut()?
            .cached
            .take()
            .filter(|w| w.key == self.key && !w.worker.generation.has_changed().unwrap_or(true))
            .map(|w| w.worker)
    }
    pub(crate) fn return_worker(&mut self, worker: crate::LiveWorker) {
        self.grant.as_mut().expect("checked out").cached = Some(CachedWorker {
            key: self.key.clone(),
            worker,
        });
    }
    pub(crate) fn invalidate(&mut self) {
        if let Some(grant) = self.grant.as_mut() {
            grant.cached.take_if(|worker| worker.key == self.key);
        }
    }
}
impl Drop for ConversationLease {
    fn drop(&mut self) {
        if let Some(grant) = self.grant.take() {
            let _ = grant.returned.send(grant.cached);
        }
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
    use super::{PrefixCacheLocks, economic_period_for};
    use std::sync::Arc;

    #[tokio::test]
    async fn live_lanes_share_a_lock_and_retired_keys_are_reclaimed() {
        let locks = PrefixCacheLocks::default();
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
