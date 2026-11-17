//! Planning owns the encoding and validation of committed planning-state documents.
use crate::components::persistence::Result;
use crate::components::planning::state::PlanningState;
use crate::contracts::persistence::{Boundary, Document};
use crate::storage::Storage;

pub const PLANNING: &str = "nekos.planning";

pub fn planning_document(state: &PlanningState) -> Result<Document> {
    if state.version != PlanningState::VERSION {
        return Err(crate::components::error::Error::IncompatiblePlanningState.into());
    }
    Ok(Document::encode(PLANNING, PlanningState::VERSION, state)?)
}

pub async fn planning_state(storage: &Storage, boundary: &Boundary) -> Result<PlanningState> {
    let document = storage
        .document_at(boundary, PLANNING)
        .await?
        .ok_or(crate::components::error::Error::IncompatiblePlanningState)?;
    let (_, version, payload) = document.into_parts();
    if version != PlanningState::VERSION {
        return Err(crate::components::error::Error::IncompatiblePlanningState.into());
    }
    let payload = payload.ok_or(crate::components::error::Error::IncompatiblePlanningState)?;
    if payload.get("version").and_then(serde_json::Value::as_u64) != Some(u64::from(version)) {
        return Err(crate::components::error::Error::IncompatiblePlanningState.into());
    }
    PlanningState::decode(&serde_json::to_string(&payload)?).map_err(Into::into)
}
