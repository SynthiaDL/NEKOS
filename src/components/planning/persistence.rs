//! Planning owns the encoding and validation of committed planning-state documents.
use crate::components::persistence::Result;
use crate::components::planning::state::PlanningState;
use crate::contracts::persistence::{Boundary, Document, Session};
use crate::storage::Storage;

pub const PLANNING: &str = "nekos.planning";

pub fn planning_document(state: &PlanningState) -> Result<Document> {
    Ok(Document::encode(PLANNING, state.version, state)?)
}

pub async fn planning_state(storage: &Storage, session: &Session) -> Result<PlanningState> {
    let document = storage
        .document_at(&Boundary::from(session), PLANNING)
        .await?
        .ok_or(crate::components::error::Error::IncompatiblePlanningState)?;
    let (_, version, payload) = document.into_parts();
    if version != 16 {
        return Err(crate::components::error::Error::IncompatiblePlanningState.into());
    }
    PlanningState::decode(&serde_json::to_string(
        &payload.ok_or(crate::components::error::Error::IncompatiblePlanningState)?,
    )?)
    .map_err(Into::into)
}
