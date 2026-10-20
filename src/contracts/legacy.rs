//! Historical diagnostic/cache records, not part of the active component contract.
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CorrectorThread {
    pub id: i64,
    pub session_id: String,
    pub lane: String,
    pub thread_id: String,
    pub fingerprint: String,
    pub full_context: bool,
    pub last_synced_turn_id: Option<String>,
    pub state: String,
    pub pending_attempt_id: Option<String>,
    pub pending_turn_id: Option<String>,
    pub cold_seed_tokens: u64,
    pub last_input_tokens: u64,
    pub last_cached_input_tokens: u64,
    pub last_cache_write_input_tokens: u64,
    pub ewma_new_tokens: u64,
    pub usage_calls: u64,
    pub seed_input_chars: u64,
    pub ewma_growth_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WriterCache {
    pub session_id: String,
    pub model: String,
    pub fingerprint: String,
    pub anchor_turn_id: Option<String>,
    pub cache_name: String,
    pub expires_at: String,
    pub cached_tokens: u64,
}
