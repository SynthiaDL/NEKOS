//! Planning owns the encoding and validation of committed planning-state documents.
use crate::components::persistence::Result;
use crate::components::planning::state::{
    CheckedPlanningState, PlanningState, StoredPlanningState,
};
use nekos_contracts::persistence::{Boundary, Document};
use nekos_storage::Storage;
use std::collections::BTreeMap;

pub const PLANNING: &str = "nekos.planning";

pub fn planning_document(state: &CheckedPlanningState) -> Result<Document> {
    Ok(Document::encode(PLANNING, PlanningState::VERSION, state)?)
}

fn decode_planning_document(document: Option<Document>) -> Result<CheckedPlanningState> {
    let document = document.ok_or(crate::components::error::Error::IncompatiblePlanningState)?;
    let (_, version, payload) = document.into_parts();
    if version != PlanningState::VERSION {
        return Err(crate::components::error::Error::IncompatiblePlanningState.into());
    }
    let payload = payload.ok_or(crate::components::error::Error::IncompatiblePlanningState)?;
    if payload.get("version").and_then(serde_json::Value::as_u64) != Some(u64::from(version)) {
        return Err(crate::components::error::Error::IncompatiblePlanningState.into());
    }
    StoredPlanningState::decode(&serde_json::to_string(&payload)?).map_err(Into::into)
}

pub async fn planning_state(
    storage: &Storage,
    boundary: &Boundary,
) -> Result<CheckedPlanningState> {
    let document = storage.document_at(boundary, PLANNING).await?;
    decode_planning_document(document)
}

/// Resolve historical `PlanningState` snapshots at `target_indices` along `transcript_turn_ids`
/// using batched inheritance lookups and decoding only the effective selected targets.
pub async fn planning_states_at_turns(
    storage: &Storage,
    boundary: &Boundary,
    transcript_turn_ids: &[String],
    target_indices: &[usize],
) -> Result<BTreeMap<usize, CheckedPlanningState>> {
    let documents = storage
        .inherited_documents_at_turns(boundary, transcript_turn_ids, target_indices, PLANNING)
        .await?;
    let mut states = BTreeMap::new();
    for (index, document) in documents {
        states.insert(index, decode_planning_document(document)?);
    }
    Ok(states)
}

#[cfg(test)]
#[path = "persistence_tests.rs"]
mod tests;
