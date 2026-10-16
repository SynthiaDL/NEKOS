//! The single atomic gameplay commit, including concurrency and idempotency checks.
use super::Storage;
use crate::Error;
use crate::Result;
use crate::runtime_types::{CompletedTurn, PendingTurn};
use tokio_rusqlite::rusqlite;

impl Storage {
    #[allow(clippy::too_many_lines)]
    pub async fn commit_turn(&self, pending: PendingTurn) -> Result<CompletedTurn> {
        let activity_json = pending
            .world_snapshot
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let expected_parent = pending.parent_turn_id.clone();
        let options_json = serde_json::to_string(&pending.result.options)?;
        let usage_json = serde_json::to_string(&pending.usage)?;
        let writer_response_json = serde_json::to_string(&pending.writer_response)?;
        let completed = CompletedTurn {
            turn_id: pending.turn_id.clone(),
            request_id: pending.request_id.clone(),
            narrative: pending.result.narrative.clone(),
            options: pending.result.options.clone(),
            end_time: pending.end_time.clone(),
        };
        let request_id = pending.request_id.clone();
        let session_id = pending.session_id.clone();
        let attempt_id = pending.attempt_id.clone();
        let result = self
            .connection
            .call(move |db| {
                let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                let (current_last, current_revision) = tx.query_row(
                    "SELECT h.last_turn_id, s.context_revision
                     FROM session_last_turns h JOIN sessions s ON s.id = h.session_id
                     WHERE h.session_id = ?1",
                    [&pending.session_id],
                    |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, i64>(1)?)),
                )?;
                if current_last != expected_parent
                    || u64::try_from(current_revision).unwrap_or(0) != pending.context_revision
                {
                    return Ok(false);
                }
                tx.execute(
                    "INSERT INTO turns
                     (id, session_id, parent_turn_id, request_id, turn_sequence, user_input, end_time, usage_json)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    rusqlite::params![
                        pending.turn_id,
                        pending.session_id,
                        pending.parent_turn_id,
                        pending.request_id,
                        pending.turn_sequence as i64,
                        pending.user_input,
                        pending.end_time,
                        usage_json
                    ],
                )?;
                tx.execute(
                    "INSERT INTO narrative_outputs(turn_id, natural_language_text, options_json)
                     VALUES (?1, ?2, ?3)",
                    rusqlite::params![pending.turn_id, pending.result.narrative, options_json],
                )?;
                tx.execute(
                    "INSERT INTO writer_responses(turn_id, model, content_json)
                     VALUES (?1, ?2, ?3)",
                    rusqlite::params![
                        pending.turn_id,
                        pending.writer_model,
                        writer_response_json
                    ],
                )?;
                tx.execute(
                    "UPDATE session_last_turns SET last_turn_id = ?2 WHERE session_id = ?1",
                    rusqlite::params![pending.session_id, pending.turn_id],
                )?;

                if let Some(state) = &activity_json {
                    tx.execute("INSERT INTO world_snapshots(turn_id, state_json) VALUES (?1, ?2)",
                        rusqlite::params![pending.turn_id, state])?;
                }
                tx.execute(
                    "UPDATE generation_attempts
                     SET status = 'completed', linked_turn_id = ?2, finished_at = unixepoch()
                     WHERE id = ?1",
                    rusqlite::params![pending.attempt_id, pending.turn_id],
                )?;
                tx.commit()?;
                Ok(true)
            })
            .await;
        match result {
            Ok(true) => Ok(completed),
            Ok(false) => {
                if let Some(existing) = self.completed_by_request(&session_id, &request_id).await? {
                    self.mark_attempt_duplicate(&attempt_id, &existing.turn_id)
                        .await?;
                    Ok(existing)
                } else {
                    Err(Error::ConcurrentTurnConflict)
                }
            }
            Err(error) if is_unique_request_error(&error) => {
                let existing = self
                    .completed_by_request(&session_id, &request_id)
                    .await?
                    .ok_or(error)?;
                self.mark_attempt_duplicate(&attempt_id, &existing.turn_id)
                    .await?;
                Ok(existing)
            }
            Err(error) => Err(error.into()),
        }
    }
}

fn is_unique_request_error(error: &tokio_rusqlite::Error) -> bool {
    matches!(error, tokio_rusqlite::Error::Error(rusqlite::Error::SqliteFailure(code, _))
        if code.code == rusqlite::ErrorCode::ConstraintViolation)
}
