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
    pub fn boundary(&self) -> crate::persistence::Boundary {
        crate::persistence::Boundary {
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
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CacheStrategyKind {
    ImplicitCrossSession,
    ExplicitCrossSession,
    SingleSessionOnly,
}
impl CacheStrategyKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ImplicitCrossSession => "implicit_cross_session",
            Self::ExplicitCrossSession => "explicit_cross_session",
            Self::SingleSessionOnly => "single_session_only",
        }
    }
    pub fn decode(raw: &str) -> Result<Self, crate::persistence::DocumentError> {
        match raw {
            "implicit_cross_session" => Ok(Self::ImplicitCrossSession),
            "explicit_cross_session" => Ok(Self::ExplicitCrossSession),
            "single_session_only" => Ok(Self::SingleSessionOnly),
            _ => Err(crate::persistence::DocumentError::InvalidStoredDocument(
                format!("invalid cache strategy: {raw}"),
            )),
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackendConversation {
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
    pub anchor_entry_id: Option<String>,
    pub synced_entry_ids: Vec<String>,
    pub history_count: usize,
    pub history_digest: String,
    pub calls: u64,
    pub compaction_generation: u64,
    pub last_input_tokens: Option<u64>,
    pub last_used_at: Option<i64>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PrefixCache {
    ImplicitAnchor {
        anchor_entry_id: Option<String>,
        active_turns: usize,
        compaction_generation: u64,
        last_input_tokens: Option<u64>,
        last_used_at: Option<i64>,
    },
    ExplicitRemote {
        name: String,
        expires_at: String,
        cached_tokens: u64,
        anchor_entry_id: Option<String>,
        synced_entry_ids: Vec<String>,
        message_count: usize,
        digest: String,
        compaction_generation: u64,
        last_input_tokens: Option<u64>,
    },
}
