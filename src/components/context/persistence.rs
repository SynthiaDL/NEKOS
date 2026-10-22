//! Assemble committed context from the neutral store and component-owned narratives.
use super::{StoryContext, TranscriptTurn};
use crate::components::persistence::{Error, Result};
use crate::components::writing::persistence::narratives;
use crate::contracts::persistence::Session;
use crate::storage::Storage;

pub async fn transcript(storage: &Storage, session_id: &str) -> Result<Vec<TranscriptTurn>> {
    let turns = storage.history(session_id).await?;
    let ids = turns.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
    let mut texts = narratives(storage, &ids).await?;
    turns
        .into_iter()
        .map(|turn| {
            let narrative = texts
                .remove(&turn.id)
                .ok_or_else(|| {
                    Error::InvalidStoredDocument(format!("missing narrative for {}", turn.id))
                })?
                .narrative;
            Ok(TranscriptTurn { turn, narrative })
        })
        .collect()
}

pub async fn load_context(storage: &Storage, session_id: &str) -> Result<StoryContext> {
    let session = storage.get_session(session_id).await?;
    // Pin history to the head captured above, even if a different request commits concurrently.
    let transcript = transcript_at(storage, &session).await?;
    let initial_time = storage.session_initial_time(session_id).await?;
    let current_time = transcript
        .last()
        .map_or(initial_time, |t| t.turn.end_time.clone());
    let scene_context = match &session.scene_id {
        Some(id) => storage.scene_context(id).await?,
        None => String::new(),
    };
    Ok(StoryContext {
        session,
        current_time,
        scene_context,
        transcript,
    })
}

async fn transcript_at(storage: &Storage, session: &Session) -> Result<Vec<TranscriptTurn>> {
    let turns = storage
        .history_from_head(session.last_turn_id.clone(), None)
        .await?;
    let mut texts = narratives(
        storage,
        &turns.iter().map(|t| t.id.clone()).collect::<Vec<_>>(),
    )
    .await?;
    turns
        .into_iter()
        .map(|turn| {
            let narrative = texts
                .remove(&turn.id)
                .ok_or_else(|| Error::InvalidStoredDocument("missing committed narrative".into()))?
                .narrative;
            Ok(TranscriptTurn { turn, narrative })
        })
        .collect()
}

pub async fn search_history(
    storage: &Storage,
    session_id: &str,
    query: &str,
) -> Result<Vec<TranscriptTurn>> {
    if query.is_empty() {
        return Ok(vec![]);
    }
    Ok(transcript(storage, session_id)
        .await?
        .into_iter()
        .filter(|t| t.turn.user_input.contains(query) || t.narrative.contains(query))
        .take(20)
        .collect())
}
