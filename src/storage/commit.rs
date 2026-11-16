//! Atomic commits of opaque business documents, with branch/revision CAS and request idempotency.
use super::{
    Storage,
    documents::{DocumentOwner, validate_documents, write_documents},
};
use crate::contracts::persistence::{
    ArchivedTurn, Boundary, CommitBatch, CommitReceipt, CommitStore,
};
use crate::storage::{Error, Result};
use tokio_rusqlite::{rusqlite, rusqlite::OptionalExtension};

impl Storage {
    pub async fn commit_batch(&self, batch: CommitBatch) -> Result<CommitReceipt> {
        validate_documents(&batch.documents)?;
        let usage = serde_json::to_string(&batch.usage)?;
        let receipt = self
            .connection
            .call(move |db| {
                let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                if let Some(turn) =
                    turn_by_request(&tx, &batch.expected.session_id, &batch.request_id)?
                {
                    tx.execute(
                        "UPDATE generation_attempts
                         SET status = 'duplicate', error = NULL, linked_turn_id = ?2,
                             finished_at = unixepoch()
                         WHERE id = ?1 AND kind = 'turn'",
                        rusqlite::params![batch.attempt_id, turn.id],
                    )?;
                    tx.commit()?;
                    return Ok(Some(CommitReceipt {
                        turn,
                        inserted: false,
                    }));
                }
                let current = tx.query_row(
                    "SELECT h.last_turn_id, s.context_revision
                     FROM session_last_turns h
                     JOIN sessions s ON s.id = h.session_id
                     WHERE h.session_id = ?1",
                    [&batch.expected.session_id],
                    |r| {
                        Ok(Boundary {
                            session_id: batch.expected.session_id.clone(),
                            head: r.get(0)?,
                            context_revision: r.get(1)?,
                        })
                    },
                )?;
                if current != batch.expected {
                    return Ok(None);
                }
                let turn = ArchivedTurn {
                    id: batch.turn_id,
                    session_id: batch.expected.session_id,
                    parent_turn_id: batch.expected.head,
                    request_id: batch.request_id,
                    turn_sequence: batch.turn_sequence,
                    user_input: batch.user_input,
                    end_time: batch.end_time,
                };
                tx.execute(
                    "INSERT INTO turns
                     (id, session_id, parent_turn_id, request_id, turn_sequence,
                      user_input, end_time, usage_json)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    rusqlite::params![
                        turn.id,
                        turn.session_id,
                        turn.parent_turn_id,
                        turn.request_id,
                        turn.turn_sequence,
                        turn.user_input,
                        turn.end_time,
                        usage
                    ],
                )?;
                write_documents(&tx, DocumentOwner::TurnCommit(&turn.id), &batch.documents)?;
                tx.execute(
                    "UPDATE session_last_turns SET last_turn_id = ?2 WHERE session_id = ?1",
                    rusqlite::params![turn.session_id, turn.id],
                )?;
                tx.execute(
                    "UPDATE generation_attempts
                     SET status = 'completed', error = NULL, linked_turn_id = ?2,
                         finished_at = unixepoch()
                     WHERE id = ?1 AND kind = 'turn'",
                    rusqlite::params![batch.attempt_id, turn.id],
                )?;
                tx.commit()?;
                Ok(Some(CommitReceipt {
                    turn,
                    inserted: true,
                }))
            })
            .await?;
        receipt.ok_or(Error::ConcurrentTurnConflict)
    }
    pub async fn turn_by_request(
        &self,
        session_id: &str,
        request_id: &str,
    ) -> Result<Option<ArchivedTurn>> {
        let session = session_id.to_owned();
        let request = request_id.to_owned();
        Ok(self
            .connection
            .call(move |db| turn_by_request(db, &session, &request))
            .await?)
    }
    pub async fn turn(&self, turn_id: &str) -> Result<ArchivedTurn> {
        let id = turn_id.to_owned();
        self.connection
            .call(move |db| {
                db.query_row(
                    "SELECT id, session_id, parent_turn_id, request_id,
                            turn_sequence, user_input, end_time
                     FROM turns
                     WHERE id = ?1",
                    [id],
                    turn_from_row,
                )
                .optional()
            })
            .await?
            .ok_or_else(|| Error::TurnNotFound(turn_id.to_owned()))
    }
}
fn turn_by_request(
    db: &rusqlite::Connection,
    session: &str,
    request: &str,
) -> rusqlite::Result<Option<ArchivedTurn>> {
    db.query_row(
        "SELECT id, session_id, parent_turn_id, request_id,
                turn_sequence, user_input, end_time
         FROM turns
         WHERE session_id = ?1 AND request_id = ?2",
        rusqlite::params![session, request],
        turn_from_row,
    )
    .optional()
}
pub(super) fn turn_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ArchivedTurn> {
    Ok(ArchivedTurn {
        id: r.get(0)?,
        session_id: r.get(1)?,
        parent_turn_id: r.get(2)?,
        request_id: r.get(3)?,
        turn_sequence: r.get(4)?,
        user_input: r.get(5)?,
        end_time: r.get(6)?,
    })
}
impl CommitStore for Storage {
    type Error = Error;
    async fn document_at(
        &self,
        boundary: &crate::contracts::persistence::Boundary,
        kind: &str,
    ) -> Result<Option<crate::contracts::persistence::Document>> {
        Storage::document_at(self, boundary, kind).await
    }
    async fn commit_batch(&self, batch: CommitBatch) -> Result<CommitReceipt> {
        Storage::commit_batch(self, batch).await
    }
}
