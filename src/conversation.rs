//! Shared persisted conversation rotation policy.
pub(crate) const HARD_INPUT_LIMIT: u64 = 256_000;
pub(crate) fn estimate_clean_tokens(
    record: &crate::runtime_types::CorrectorThread,
    chars: u64,
) -> u64 {
    record.cold_seed_tokens.saturating_mul(chars) / record.seed_input_chars.max(1)
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
pub(crate) fn economic_period(
    record: &crate::runtime_types::CorrectorThread,
    chars: u64,
) -> Option<u64> {
    let g = record.ewma_growth_tokens;
    if record.seed_input_chars == 0 || record.cold_seed_tokens == 0 || g == 0 {
        return None;
    }
    let c = estimate_clean_tokens(record, chars);
    // U ~= g: use physical prompt growth, not cache misses (eviction is not growth).
    // Minimize A/L + B*(L-1), with A=.9*(C-U), B=.1*g/2.
    let a = 0.9 * c.saturating_sub(g) as f64;
    let b = 0.05 * g as f64;
    let low = ((a / b).sqrt().floor() as u64).max(2);
    let high = low.saturating_add(1);
    let cost = |l: u64| a / l as f64 + b * (l - 1) as f64;
    Some(if cost(high) < cost(low) { high } else { low })
}

pub(crate) fn should_rotate(
    record: &crate::runtime_types::CorrectorThread,
    clean_chars: u64,
) -> bool {
    if record
        .last_input_tokens
        .saturating_add(if record.ewma_growth_tokens > 0 {
            record.ewma_growth_tokens
        } else {
            record.ewma_new_tokens.min(8192)
        })
        >= HARD_INPUT_LIMIT
    {
        return true;
    }
    if record.last_input_tokens > 0 && record.seed_input_chars == 0 {
        return true;
    }
    economic_period(record, clean_chars).is_some_and(|period| record.usage_calls >= period)
}

/// Serialize calls sharing one persisted provider conversation.
#[derive(Default)]
pub(crate) struct LaneLocks(tokio::sync::Mutex<LaneMap>);
type LaneMap = std::collections::HashMap<(String, String), std::sync::Arc<tokio::sync::Mutex<()>>>;

impl LaneLocks {
    pub(crate) async fn get(
        &self,
        session: &str,
        lane: &str,
    ) -> std::sync::Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.0.lock().await;
        std::sync::Arc::clone(
            locks
                .entry((session.into(), lane.into()))
                .or_insert_with(|| std::sync::Arc::new(tokio::sync::Mutex::new(()))),
        )
    }
}

/// Durable consumers may record a session before any user input is sent.
/// The transport knows neither gameplay attempts nor canonical story state.
pub(crate) trait ConversationHooks: Send + Sync {
    fn initialized(&self, id: &str) -> impl std::future::Future<Output = crate::Result<()>> + Send;
    fn failed(&self) -> impl std::future::Future<Output = crate::Result<()>> + Send;
}

impl ConversationHooks for () {
    fn initialized(&self, _: &str) -> impl std::future::Future<Output = crate::Result<()>> + Send {
        std::future::ready(Ok(()))
    }
    fn failed(&self) -> impl std::future::Future<Output = crate::Result<()>> + Send {
        std::future::ready(Ok(()))
    }
}
