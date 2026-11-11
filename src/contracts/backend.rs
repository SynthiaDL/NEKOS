//! Durable, business-neutral provider conversation and cache records.
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Authority {
    pub session_id: String,
    pub lane: String,
    pub context_revision: u64,
    pub parent_turn_id: Option<String>,
    pub attempt_id: Option<String>,
    pub request_id: String,
    pub committed_turn_ids: Vec<String>,
}
impl Authority {
    pub fn boundary(&self) -> crate::contracts::persistence::Boundary {
        crate::contracts::persistence::Boundary {
            session_id: self.session_id.clone(),
            head: self.parent_turn_id.clone(),
            context_revision: self.context_revision,
        }
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConversationState {
    Clean,
    Pending,
    InFlight,
    Stale,
}
impl ConversationState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::Pending => "pending",
            Self::InFlight => "in_flight",
            Self::Stale => "stale",
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackendConversation {
    #[serde(default)]
    pub owner_id: String,
    pub key: String,
    pub backend: String,
    pub model: String,
    pub authority: Authority,
    pub invocation_id: String,
    pub fingerprint: String,
    pub backend_identity: String,
    pub handle: Option<String>,
    pub state: ConversationState,
    pub history_count: usize,
    pub history_digest: String,
    pub calls: u64,
    pub seed_chars: u64,
    pub cold_input_tokens: u64,
    pub last_input_tokens: u64,
    pub growth_tokens: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrefixCache {
    pub name: String,
    pub expires_at: String,
    pub cached_tokens: u64,
    pub message_count: usize,
    pub digest: String,
}
