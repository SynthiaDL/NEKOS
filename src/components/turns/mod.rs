//! Business context and tentative/completed turn records.
use crate::components::writing::SuggestedOption;
use crate::contracts::Usage;
use crate::inference::types::ModelContent;
#[derive(Debug, Clone)]
pub struct PendingTurn {
    pub content: PreparedTurn,
    pub turn_id: String,
    pub request_id: String,
    pub session_id: String,
    pub parent_turn_id: Option<String>,
    pub turn_sequence: u64,
    pub user_input: String,

    pub usage: Vec<Usage>,
    pub attempt_id: String,
    pub writer_model: String,
    pub writer_response: ModelContent,
    pub context_revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletedTurn {
    pub turn_id: String,
    pub request_id: String,
    pub narrative: String,
    pub options: Vec<SuggestedOption>,
    pub end_time: String,
}

pub mod persistence;
pub mod time;

mod prepared;
pub use prepared::PreparedTurn;
