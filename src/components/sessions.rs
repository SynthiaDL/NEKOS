//! Session initialization and branch validation using component-owned planning-state codecs.
use crate::components::options::persistence::copy_options_for_fork;
use crate::components::persistence::Result;
use crate::components::planning::persistence::{planning_document, planning_state};
use crate::components::planning::state::PlanningState;
use nekos_contracts::persistence::{Boundary, Session};
use nekos_storage::{SessionOwner, Storage};
use std::sync::Arc;

pub async fn create_session(
    storage: &Storage,
    initial_time: &str,
    player_character: &str,
) -> Result<Session> {
    Ok(
        create_owned_session(storage, initial_time, player_character)
            .await?
            .0,
    )
}

pub async fn create_owned_session(
    storage: &Storage,
    initial_time: &str,
    player_character: &str,
) -> Result<(Session, Arc<SessionOwner>)> {
    storage
        .create_owned_session_with_documents(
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
    Ok(
        create_owned_session_from_scene(storage, scene_id, player_character)
            .await?
            .0,
    )
}

pub async fn create_owned_session_from_scene(
    storage: &Storage,
    scene_id: &str,
    player_character: &str,
) -> Result<(Session, Arc<SessionOwner>)> {
    storage
        .create_owned_session_from_scene_with_documents(
            scene_id,
            player_character,
            vec![planning_document(&PlanningState::default())?],
        )
        .await
        .map_err(Into::into)
}

pub async fn fork_at_validating_planning(
    storage: &Storage,
    session_id: &str,
    head_turn_id: Option<&str>,
) -> Result<Session> {
    Ok(fork_owned(storage, session_id, head_turn_id, true).await?.0)
}

pub async fn fork_owned(
    storage: &Storage,
    session_id: &str,
    head_turn_id: Option<&str>,
    planning_enabled: bool,
) -> Result<(Session, Arc<SessionOwner>)> {
    if planning_enabled {
        let session = storage.get_session(session_id).await?;
        let boundary = Boundary {
            session_id: session_id.to_owned(),
            head: head_turn_id.map(str::to_owned),
            context_revision: session.context_revision,
        };
        planning_state(storage, &boundary).await?;
    }
    let (child, owner) = storage.fork_owned_at(session_id, head_turn_id).await?;
    copy_options_for_fork(storage, session_id, head_turn_id, &child).await?;
    Ok((child, owner))
}

pub async fn fork_before_validating_planning(
    storage: &Storage,
    session_id: &str,
    target_turn_id: &str,
) -> Result<Session> {
    let history = storage.history(session_id).await?;
    let target = history
        .iter()
        .find(|t| t.id == target_turn_id)
        .ok_or_else(|| nekos_storage::Error::TurnNotFound(target_turn_id.into()))?;
    fork_at_validating_planning(storage, session_id, target.parent_turn_id.as_deref()).await
}
