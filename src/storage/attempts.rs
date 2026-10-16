//! Generation attempts and durable stage diagnostics.
use super::Storage;
use crate::Result;
use crate::runtime_types::{GenerationAttempt, GenerationStage};
use tokio_rusqlite::rusqlite;

impl Storage {
    pub async fn start_attempt(&self, attempt: GenerationAttempt) -> Result<()> {
        self.connection
            .call(move |db| {
                db.execute(
                    "INSERT INTO generation_attempts
                     (id, session_id, request_id, parent_turn_id, status, error)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    rusqlite::params![
                        attempt.id,
                        attempt.session_id,
                        attempt.request_id,
                        attempt.parent_turn_id,
                        attempt.status,
                        attempt.error
                    ],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn record_stage(&self, stage: GenerationStage) -> Result<()> {
        let usage = serde_json::to_string(&stage.usage)?;
        self.connection
            .call(move |db| {
                db.execute(
                    "INSERT INTO generation_stages
                     (attempt_id, stage_index, stage, provider, model, output, usage_json,
                      duration_ms, request_attempts, retry_wait_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    rusqlite::params![
                        stage.attempt_id,
                        i64::from(stage.stage_index),
                        stage.stage,
                        stage.provider,
                        stage.model,
                        stage.output,
                        usage,
                        i64::try_from(stage.duration_ms).unwrap_or(i64::MAX),
                        i64::from(stage.request_attempts),
                        i64::try_from(stage.retry_wait_ms).unwrap_or(i64::MAX)
                    ],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn fail_attempt(&self, attempt_id: &str, error: &str) -> Result<()> {
        let values = (attempt_id.to_owned(), error.to_owned());
        self.connection
            .call(move |db| {
                let tx = db.transaction()?;
                tx.execute(
                    "UPDATE generation_attempts
                     SET status = 'failed', error = ?2, finished_at = unixepoch()
                     WHERE id = ?1",
                    rusqlite::params![values.0, values.1],
                )?;
                tx.commit()?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub(super) async fn mark_attempt_duplicate(
        &self,
        attempt_id: &str,
        turn_id: &str,
    ) -> Result<()> {
        let values = (attempt_id.to_owned(), turn_id.to_owned());
        self.connection
            .call(move |db| {
                db.execute(
                    "UPDATE generation_attempts
                     SET status = 'duplicate', linked_turn_id = ?2, finished_at = unixepoch()
                     WHERE id = ?1",
                    rusqlite::params![values.0, values.1],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn attempts(&self, session_id: &str) -> Result<Vec<GenerationAttempt>> {
        let session_id = session_id.to_owned();
        Ok(self
            .connection
            .call(move |db| {
                let mut statement = db.prepare(
                    "SELECT id, session_id, request_id, parent_turn_id, status, error
                 FROM generation_attempts WHERE session_id = ?1 ORDER BY created_at, id",
                )?;
                statement
                    .query_map([session_id], |row| {
                        Ok(GenerationAttempt {
                            id: row.get(0)?,
                            session_id: row.get(1)?,
                            request_id: row.get(2)?,
                            parent_turn_id: row.get(3)?,
                            status: row.get(4)?,
                            error: row.get(5)?,
                        })
                    })?
                    .collect()
            })
            .await?)
    }

    pub async fn stages(&self, attempt_id: &str) -> Result<Vec<GenerationStage>> {
        let attempt_id = attempt_id.to_owned();
        let rows = self
            .connection
            .call(move |db| {
                let mut statement = db.prepare(
                    "SELECT attempt_id, stage_index, stage, provider, model, output, usage_json,
                            duration_ms, request_attempts, retry_wait_ms
                 FROM generation_stages WHERE attempt_id = ?1 ORDER BY stage_index",
                )?;
                statement
                    .query_map([attempt_id], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, i64>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, String>(4)?,
                            row.get::<_, String>(5)?,
                            row.get::<_, String>(6)?,
                            row.get::<_, i64>(7)?,
                            row.get::<_, i64>(8)?,
                            row.get::<_, i64>(9)?,
                        ))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .await?;
        rows.into_iter()
            .map(|row| {
                Ok(GenerationStage {
                    attempt_id: row.0,
                    stage_index: row.1 as u32,
                    stage: row.2,
                    provider: row.3,
                    model: row.4,
                    output: row.5,
                    usage: serde_json::from_str(&row.6)?,
                    duration_ms: row.7.max(0) as u64,
                    request_attempts: row.8.max(0) as u32,
                    retry_wait_ms: row.9.max(0) as u64,
                })
            })
            .collect()
    }
}
