//! Business context and tentative/completed turn records.
use crate::{
    contracts::{
        Usage,
        persistence::{ArchivedTurn, Session},
    },
    domain::narrative::{SuggestedOption, TurnDraft},
    inference::types::ModelContent,
};
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TranscriptTurn {
    pub turn: ArchivedTurn,
    pub narrative: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CommittedContext {
    pub session: Session,
    pub current_time: String,
    pub scene_context: String,
    pub transcript: Vec<TranscriptTurn>,
    pub character_canon: String,
}

#[derive(Debug, Clone)]
pub struct PendingTurn {
    pub world_snapshot: Option<crate::domain::world::WorldState>,
    pub turn_id: String,
    pub request_id: String,
    pub session_id: String,
    pub parent_turn_id: Option<String>,
    pub turn_sequence: u64,
    pub user_input: String,
    pub end_time: String,
    pub result: TurnDraft,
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
