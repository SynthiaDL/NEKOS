//! Session initialization and branch validation using component-owned planning-state codecs.
use crate::components::persistence::Result;
use crate::components::planning::persistence::{planning_document, planning_state};
use crate::components::planning::state::PlanningState;
use crate::contracts::persistence::{Boundary, Session};
use crate::storage::Storage;

pub async fn create_session(
    storage: &Storage,
    initial_time: &str,
    player_character: &str,
) -> Result<Session> {
    storage
        .create_session_with_documents(
            initial_time,
            player_character,
            vec![planning_document(&PlanningState::default())?],
        )
        .await
        .map_err(Into::into)
}

pub async fn create_session_from_scene(
    storage: &Storage,
    scene_id: &str,
    player_character: &str,
) -> Result<Session> {
    storage
        .create_session_from_scene_with_documents(
            scene_id,
            player_character,
            vec![planning_document(&PlanningState::default())?],
        )
        .await
        .map_err(Into::into)
}

pub async fn fork_before_validating_planning(
    storage: &Storage,
    session_id: &str,
    target_turn_id: &str,
) -> Result<Session> {
    let session = storage.get_session(session_id).await?;
    let history = storage.history(session_id).await?;
    let target = history
        .iter()
        .find(|t| t.id == target_turn_id)
        .ok_or_else(|| crate::storage::Error::TurnNotFound(target_turn_id.into()))?;
    let boundary = Boundary {
        head: target.parent_turn_id.clone(),
        ..session.boundary()
    };
    planning_state(storage, &boundary).await?;
    storage
        .fork_before(session_id, target_turn_id)
        .await
        .map_err(Into::into)
}
