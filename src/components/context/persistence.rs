//! Assemble committed context from the neutral store and component-owned narratives.
use super::{StoryContext, TranscriptTurn};
use crate::components::persistence::{Error, Result};
use crate::components::writing::persistence::narratives;
use nekos_contracts::persistence::{ArchivedTurn, Boundary};
use nekos_storage::Storage;

pub async fn transcript(storage: &Storage, boundary: &Boundary) -> Result<Vec<TranscriptTurn>> {
    let turns = storage.history_at(boundary).await?;
    hydrate_transcript(storage, turns).await
}

pub async fn load_context(storage: &Storage, session_id: &str) -> Result<StoryContext> {
    let session = storage.get_session(session_id).await?;
    // Pin history to the boundary captured above, even if a different request commits concurrently.
    let transcript = transcript(storage, &session.boundary()).await?;
    let current_time = match transcript.last() {
        Some(last) => last.turn.end_time.clone(),
        None => storage.session_initial_time(session_id).await?,
    };
    let scene_context = storage
        .session_scene(&session.id)
        .await?
        .map_or_else(String::new, |scene| scene.context);
    Ok(StoryContext {
        session,
        current_time,
        scene_context,
        transcript,
    })
}

// Forks copy the scene but their own initial clock can be the fork point.
// The opening belongs to the original scene, even on a nested branch.
pub(crate) async fn opening_time(
    storage: &Storage,
    story: &StoryContext,
) -> Result<Option<String>> {
    if story.scene_context.is_empty() {
        return Ok(None);
    }
    let session = &story.session;
    let time = if session.fork_origin.is_some() {
        let root = storage.root_session_id(&session.id).await?;
        storage.session_initial_time(&root).await?
    } else if story.transcript.is_empty() {
        story.current_time.clone()
    } else {
        storage.session_initial_time(&session.id).await?
    };
    Ok(Some(time))
}

async fn hydrate_transcript(
    storage: &Storage,
    turns: Vec<ArchivedTurn>,
) -> Result<Vec<TranscriptTurn>> {
    let ids = turns.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
    let mut texts = narratives(storage, &ids).await?;
    turns
        .into_iter()
        .map(|turn| {
            let narrative = texts
                .remove(&turn.id)
                .ok_or_else(|| {
                    Error::InvalidStoredDocument(format!(
                        "missing committed narrative for {}",
                        turn.id
                    ))
                })?
                .into_narrative();
            Ok(TranscriptTurn { turn, narrative })
        })
        .collect()
}

pub async fn search_history(
    storage: &Storage,
    boundary: &Boundary,
    query: &str,
) -> Result<Vec<TranscriptTurn>> {
    if query.is_empty() {
        return Ok(vec![]);
    }
    Ok(transcript(storage, boundary)
        .await?
        .into_iter()
        .filter(|t| t.turn.user_input.contains(query) || t.narrative.contains(query))
        .take(20)
        .collect())
}
