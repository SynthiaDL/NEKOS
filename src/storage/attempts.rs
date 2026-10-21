//! Generation attempts and durable stage diagnostics.
use super::Storage;
use crate::contracts::persistence::{AttemptStatus, GenerationAttempt, GenerationStage};
use crate::storage::Result;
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
                        attempt.status.as_str(),
                        attempt.status.error()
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
                        stage.backend,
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
                            status: AttemptStatus::decode(&row.get::<_, String>(4)?, row.get(5)?)
                                .map_err(|e| {
                                rusqlite::Error::FromSqlConversionFailure(
                                    4,
                                    rusqlite::types::Type::Text,
                                    Box::new(e),
                                )
                            })?,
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
                            row.get::<_, u32>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, String>(4)?,
                            row.get::<_, String>(5)?,
                            row.get::<_, String>(6)?,
                            row.get::<_, u64>(7)?,
                            row.get::<_, u32>(8)?,
                            row.get::<_, u64>(9)?,
                        ))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .await?;
        rows.into_iter()
            .map(|row| {
                Ok(GenerationStage {
                    attempt_id: row.0,
                    stage_index: row.1,
                    stage: row.2,
                    backend: row.3,
                    model: row.4,
                    output: row.5,
                    usage: serde_json::from_str(&row.6)?,
                    duration_ms: row.7,
                    request_attempts: row.8,
                    retry_wait_ms: row.9,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stored_attempt_rejects_inconsistent_status_error() {
        let storage = Storage::open(":memory:").await.unwrap();
        let session = storage
            .create_session_with_documents("time", "canon", "player", vec![])
            .await
            .unwrap();
        storage
            .start_attempt(GenerationAttempt {
                id: "attempt".into(),
                session_id: session.id.clone(),
                request_id: "request".into(),
                parent_turn_id: None,
                status: AttemptStatus::Running,
            })
            .await
            .unwrap();
        storage
            .connection
            .call(|db| {
                db.execute("UPDATE generation_attempts SET error='unexpected'", [])?;
                Ok::<(), rusqlite::Error>(())
            })
            .await
            .unwrap();
        assert!(storage.attempts(&session.id).await.is_err());
    }
}
