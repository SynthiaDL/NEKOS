//! Session initialization and branch validation using component-owned planning-state codecs.
use crate::components::options::persistence::inherit_options;
use crate::components::persistence::Result;
use crate::components::planning::persistence::{planning_document, planning_state};
use crate::components::planning::state::CheckedPlanningState;
use crate::components::scenes::SceneFile;
use nekos_contracts::persistence::{Boundary, SceneRecord, Session};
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
            vec![planning_document(&CheckedPlanningState::initial())?],
        )
        .await
        .map_err(Into::into)
}

pub async fn create_session_from_scene(
    storage: &Storage,
    scene: &SceneFile,
    player_character: &str,
) -> Result<Session> {
    Ok(
        create_owned_session_from_scene(storage, scene, player_character)
            .await?
            .0,
    )
}

pub async fn create_owned_session_from_scene(
    storage: &Storage,
    scene: &SceneFile,
    player_character: &str,
) -> Result<(Session, Arc<SessionOwner>)> {
    storage
        .create_owned_session_from_scene_with_documents(
            SceneRecord {
                id: scene.id().clone(),
                title: scene.title().clone(),
                initial_time: scene.initial_time().clone(),
                context: scene.context().clone(),
            },
            player_character,
            vec![planning_document(&CheckedPlanningState::initial())?],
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
    let source_boundary = storage.boundary(session_id).await?;
    if planning_enabled {
        let boundary = Boundary {
            session_id: source_boundary.session_id.clone(),
            head: head_turn_id.map(str::to_owned),
            context_revision: source_boundary.context_revision,
        };
        planning_state(storage, &boundary).await?;
    }
    storage
        .fork_owned_at_boundary(&source_boundary, head_turn_id, inherit_options)
        .await
}

pub async fn fork_before_validating_planning(
    storage: &Storage,
    session_id: &str,
    target_turn_id: &str,
) -> Result<Session> {
    let source_boundary = storage.boundary(session_id).await?;
    let history = storage.history_at(&source_boundary).await?;
    let target = history
        .iter()
        .find(|t| t.id == target_turn_id)
        .ok_or_else(|| nekos_storage::Error::TurnNotFound(target_turn_id.into()))?;
    let head = target.parent_turn_id.as_deref();
    let boundary = Boundary {
        session_id: source_boundary.session_id.clone(),
        head: head.map(str::to_owned),
        context_revision: source_boundary.context_revision,
    };
    planning_state(storage, &boundary).await?;
    Ok(storage
        .fork_owned_at_boundary(&source_boundary, head, inherit_options)
        .await?
        .0)
}
