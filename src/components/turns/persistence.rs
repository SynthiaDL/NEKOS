//! Encode and reconstruct turns at the workflow-selected atomic commit boundary.
use super::{CompletedTurn, PendingTurn};
use crate::components::persistence::{Error, Result};
use crate::components::writing::persistence::{
    narrative_document, narratives, writer_response_document,
};
use nekos_contracts::persistence::{ArchivedTurn, CommitBatch, Document};
use nekos_storage::Storage;

pub async fn commit_turn(storage: &Storage, pending: PendingTurn) -> Result<CompletedTurn> {
    Ok(persist_turn(storage, pending, vec![]).await?.0)
}

/// Workflows add arbitrary component state to the same atomic gameplay commit.
pub async fn commit_turn_with_documents(
    storage: &Storage,
    pending: PendingTurn,
    documents: Vec<Document>,
) -> Result<CompletedTurn> {
    Ok(persist_turn(storage, pending, documents).await?.0)
}

/// Return the inserted metadata only when this call actually advanced the head.
pub(crate) async fn persist_turn(
    storage: &Storage,
    pending: PendingTurn,
    mut documents: Vec<Document>,
) -> Result<(CompletedTurn, Option<ArchivedTurn>)> {
    let super::prepared::PreparedTurnParts {
        world_snapshot,
        end_time,
        result,
    } = pending.content.into_parts();
    documents.push(narrative_document(&result)?);
    documents.push(writer_response_document(
        pending.writer_model,
        pending.writer_response,
    )?);
    if let Some(world) = world_snapshot {
        documents.push(world.into_document()?);
    }
    let receipt = storage
        .commit_batch(CommitBatch {
            expected: pending.expected,
            turn_id: pending.turn_id,
            request_id: pending.request_id,
            turn_sequence: pending.turn_sequence,
            user_input: pending.user_input,
            end_time,
            usage: pending.usage,
            attempt_id: pending.attempt_id,
            documents,
        })
        .await?;
    if receipt.inserted {
        Ok((
            CompletedTurn {
                turn_id: receipt.turn.id.clone(),
                request_id: receipt.turn.request_id.clone(),
                narrative: result.narrative.clone(),
                end_time: receipt.turn.end_time.clone(),
            },
            Some(receipt.turn),
        ))
    } else {
        Ok((completed_turn(storage, receipt.turn).await?, None))
    }
}

async fn completed_turn(storage: &Storage, turn: ArchivedTurn) -> Result<CompletedTurn> {
    let draft = narratives(storage, std::slice::from_ref(&turn.id))
        .await?
        .remove(&turn.id)
        .ok_or_else(|| Error::InvalidStoredDocument("committed narrative is missing".into()))?;
    Ok(CompletedTurn {
        turn_id: turn.id,
        request_id: turn.request_id,
        narrative: draft.into_narrative(),
        end_time: turn.end_time,
    })
}

pub async fn completed_by_request(
    storage: &Storage,
    session_id: &str,
    request_id: &str,
) -> Result<Option<CompletedTurn>> {
    match storage.turn_by_request(session_id, request_id).await? {
        Some(turn) => Ok(Some(completed_turn(storage, turn).await?)),
        None => Ok(None),
    }
}
