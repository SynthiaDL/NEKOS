//! Generation attempts and durable stage diagnostics.
use super::Storage;
use crate::Result;
use nekos_contracts::backend::CacheStrategyKind;
use nekos_contracts::persistence::{
    AttemptKind, AttemptStatus, Boundary, CheckedGenerationAttempt, Document, DocumentError,
    GenerationAttempt, GenerationAttemptData, GenerationStage,
};
use std::{collections::BTreeMap, fmt::Write as _};
use tokio_rusqlite::rusqlite;

impl Storage {
    pub async fn start_attempt(&self, attempt: CheckedGenerationAttempt) -> Result<()> {
        let attempt = attempt.into_parts();
        self.connection
            .call(move |db| {
                db.execute(
                    "INSERT INTO generation_attempts
                     (id, session_id, request_id, parent_turn_id, kind, status, error, linked_turn_id)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    rusqlite::params![
                        attempt.id,
                        attempt.session_id,
                        attempt.request_id,
                        attempt.parent_turn_id,
                        attempt.kind.as_str(),
                        attempt.status.as_str(),
                        attempt.status.error(),
                        attempt.linked_turn_id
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
                insert_stage(db, &stage, &usage)?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    /// Publish the outcome and all stages of a standalone prewarm in one transaction.
    pub async fn record_prewarm(
        &self,
        session: String,
        head: Option<String>,
        request_id: String,
        first: GenerationStage,
        diagnostic: Option<GenerationStage>,
        failure: Option<String>,
    ) -> Result<()> {
        let status = if failure.is_some() {
            "failed"
        } else {
            "completed"
        };
        let first_usage = serde_json::to_string(&first.usage)?;
        let diagnostic_usage = diagnostic
            .as_ref()
            .map(|s| serde_json::to_string(&s.usage))
            .transpose()?;
        self.connection
            .call(move |db| {
                let tx = db.transaction()?;
                tx.execute(
                    "INSERT INTO generation_attempts
                (id, session_id, parent_turn_id, request_id, kind, status, error, finished_at)
                VALUES (?1, ?2, ?3, ?4, 'prewarm', ?5, ?6, unixepoch())",
                    rusqlite::params![first.attempt_id, session, head, request_id, status, failure],
                )?;
                insert_stage(&tx, &first, &first_usage)?;
                if let Some((stage, usage)) = diagnostic.zip(diagnostic_usage) {
                    insert_stage(&tx, &stage, &usage)?;
                }
                tx.commit()?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn cancel_attempt(&self, attempt_id: &str) -> Result<()> {
        let attempt_id = attempt_id.to_owned();
        self.connection
            .call(move |db| {
                let tx = db.transaction()?;
                tx.execute(
                    "UPDATE generation_attempts
                     SET status = 'cancelled', error = NULL, finished_at = unixepoch()
                     WHERE id = ?1 AND linked_turn_id IS NULL AND status = 'running'",
                    rusqlite::params![attempt_id],
                )?;
                tx.commit()?;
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
                     WHERE id = ?1 AND linked_turn_id IS NULL AND status = 'running'",
                    rusqlite::params![values.0, values.1],
                )?;
                tx.commit()?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn complete_read_only_attempt(&self, attempt_id: &str) -> Result<()> {
        let attempt = attempt_id.to_owned();
        self.connection
            .call(move |db| finish_read_only(db, &attempt).map(|_| ()))
            .await?;
        Ok(())
    }

    /// Publish derived data only while the attempt still owns its original boundary.
    pub async fn publish_read_only_result(
        &self,
        expected: Boundary,
        attempt_id: String,
        kind: AttemptKind,
        namespace: String,
        documents: BTreeMap<String, Document>,
    ) -> Result<()> {
        self.connection
            .call_raw(move |db| {
                let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                if super::documents::read_boundary(&tx, &expected.session_id)? != expected {
                    return Err(crate::Error::ConcurrentTurnConflict);
                }
                let matches: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM generation_attempts
                     WHERE id = ?1 AND session_id = ?2 AND parent_turn_id IS ?3 AND kind = ?4)",
                    rusqlite::params![
                        attempt_id,
                        expected.session_id,
                        expected.head,
                        kind.as_str()
                    ],
                    |row| row.get(0),
                )?;
                if !matches || finish_read_only(&tx, &attempt_id)? != 1 {
                    return Err(crate::Error::InvalidStoredDocument(
                        "expected a running read-only attempt at this boundary".into(),
                    ));
                }
                crate::DerivedDocuments(&tx).write(&namespace, &documents)?;
                tx.commit()?;
                Ok(())
            })
            .await?
    }

    pub async fn attempts(&self, session_id: &str) -> Result<Vec<CheckedGenerationAttempt>> {
        let session_id = session_id.to_owned();
        Ok(self
            .connection
            .call(move |db| {
                let mut statement = db.prepare(
                    "SELECT id, session_id, request_id, parent_turn_id, kind, status, error,
                            linked_turn_id, created_at, finished_at
                     FROM generation_attempts
                     WHERE session_id = ?1
                     ORDER BY created_at, id",
                )?;
                statement
                    .query_map([session_id], attempt_from_row)?
                    .collect()
            })
            .await?)
    }

    pub async fn get_attempt(&self, attempt_id: &str) -> Result<Option<CheckedGenerationAttempt>> {
        let attempt_id = attempt_id.to_owned();
        Ok(self
            .connection
            .call(move |db| {
                let mut statement = db.prepare(
                    "SELECT id, session_id, request_id, parent_turn_id, kind, status, error,
                            linked_turn_id, created_at, finished_at
                     FROM generation_attempts
                     WHERE id = ?1",
                )?;
                let mut rows = statement.query_map([attempt_id], attempt_from_row)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await?)
    }

    pub async fn attempts_filtered(
        &self,
        session_id: &str,
        kind: Option<AttemptKind>,
        status: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Vec<CheckedGenerationAttempt>> {
        let session_id = session_id.to_owned();
        let status = status.map(str::to_owned);
        Ok(self
            .connection
            .call(move |db| {
                let mut sql = String::from(
                    "SELECT id, session_id, request_id, parent_turn_id, kind, status, error,
                            linked_turn_id, created_at, finished_at
                     FROM generation_attempts
                     WHERE session_id = ?1",
                );
                let mut params: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(session_id)];
                if let Some(kind) = kind {
                    params.push(Box::new(kind.as_str().to_owned()));
                    let _ = write!(sql, " AND kind = ?{}", params.len());
                }
                if let Some(st) = status {
                    params.push(Box::new(st));
                    let _ = write!(sql, " AND status = ?{}", params.len());
                }
                sql.push_str(" ORDER BY created_at DESC, id DESC");
                if let Some(lim) = limit {
                    // SQLite LIMIT takes a signed 64-bit integer; saturating huge query bounds
                    // does not persist data and matches an unbounded row cap.
                    params.push(Box::new(i64::try_from(lim).unwrap_or(i64::MAX)));
                    let _ = write!(sql, " LIMIT ?{}", params.len());
                }
                let mut statement = db.prepare(&sql)?;
                let params_ref: Vec<&dyn rusqlite::ToSql> =
                    params.iter().map(AsRef::as_ref).collect();
                statement
                    .query_map(params_ref.as_slice(), attempt_from_row)?
                    .collect()
            })
            .await?)
    }

    pub async fn completed_attempt_for_turn(
        &self,
        turn_id: &str,
    ) -> Result<Option<CheckedGenerationAttempt>> {
        let turn_id = turn_id.to_owned();
        Ok(self
            .connection
            .call(move |db| {
                let mut statement = db.prepare(
                    "SELECT id, session_id, request_id, parent_turn_id, kind, status, error,
                            linked_turn_id, created_at, finished_at
                     FROM generation_attempts
                     WHERE linked_turn_id = ?1 AND kind = 'turn' AND status = 'completed'
                     ORDER BY created_at DESC
                     LIMIT 1",
                )?;
                let mut rows = statement.query_map([turn_id], attempt_from_row)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await?)
    }

    pub async fn stages(&self, attempt_id: &str) -> Result<Vec<GenerationStage>> {
        let attempt_id = attempt_id.to_owned();
        let rows = self
            .connection
            .call(move |db| {
                let mut statement = db.prepare(
                    "SELECT attempt_id, stage_index, stage, backend, model, input, output, usage_json,
                            duration_ms, request_attempts, retry_wait_ms, cli_version,
                            instructions_bytes, session_reused, physical_input_tokens, context_window,
                            cache_strategy, prefix_cache_key, compacted
                     FROM generation_stages
                     WHERE attempt_id = ?1
                     ORDER BY stage_index",
                )?;
                statement
                    .query_map([attempt_id], StageRow::from_row)?
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .await?;
        rows.into_iter()
            .map(|row| {
                Ok(GenerationStage {
                    attempt_id: row.attempt_id,
                    stage_index: row.stage_index,
                    stage: row.stage,
                    backend: row.backend,
                    model: row.model,
                    input: row.input,
                    output: row.output,
                    usage: serde_json::from_str(&row.usage_json)?,
                    duration_ms: row.duration_ms,
                    request_attempts: row.request_attempts,
                    retry_wait_ms: row.retry_wait_ms,
                    cli_version: row.cli_version,
                    instructions_bytes: row.instructions_bytes,
                    session_reused: row.session_reused,
                    cache_strategy: row.cache_strategy,
                    prefix_cache_key: row.prefix_cache_key,
                    compacted: row.compacted,
                    physical_input_tokens: row.physical_input_tokens,
                    context_window: row.context_window,
                })
            })
            .collect()
    }
}

// Keep SQLite decoding separate from JSON decoding so each retains its error boundary.
struct StageRow {
    attempt_id: String,
    stage_index: u32,
    stage: String,
    backend: String,
    model: String,
    input: Option<String>,
    output: String,
    usage_json: String,
    duration_ms: u64,
    request_attempts: u32,
    retry_wait_ms: u64,
    cli_version: Option<String>,
    instructions_bytes: Option<u64>,
    session_reused: Option<bool>,
    cache_strategy: Option<CacheStrategyKind>,
    prefix_cache_key: Option<String>,
    compacted: Option<bool>,
    physical_input_tokens: Option<u64>,
    context_window: Option<u64>,
}

fn decode_optional_bool(
    row: &rusqlite::Row<'_>,
    index: usize,
    column: &str,
) -> rusqlite::Result<Option<bool>> {
    match row.get::<_, Option<i64>>(index)? {
        None => Ok(None),
        Some(0) => Ok(Some(false)),
        Some(1) => Ok(Some(true)),
        Some(invalid) => Err(rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Integer,
            Box::new(DocumentError::InvalidStoredDocument(format!(
                "invalid generation_stages.{column} value: {invalid}"
            ))),
        )),
    }
}

impl StageRow {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        let session_reused = decode_optional_bool(row, 13, "session_reused")?;
        let cache_strategy = row
            .get::<_, Option<String>>(16)?
            .map(|raw| {
                CacheStrategyKind::decode(&raw).map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(
                        16,
                        rusqlite::types::Type::Text,
                        Box::new(e),
                    )
                })
            })
            .transpose()?;
        let compacted = decode_optional_bool(row, 18, "compacted")?;
        Ok(Self {
            attempt_id: row.get(0)?,
            stage_index: row.get(1)?,
            stage: row.get(2)?,
            backend: row.get(3)?,
            model: row.get(4)?,
            input: row.get(5)?,
            output: row.get(6)?,
            usage_json: row.get(7)?,
            duration_ms: row.get(8)?,
            request_attempts: row.get(9)?,
            retry_wait_ms: row.get(10)?,
            cli_version: row.get(11)?,
            instructions_bytes: row.get(12)?,
            session_reused,
            physical_input_tokens: row.get(14)?,
            context_window: row.get(15)?,
            cache_strategy,
            prefix_cache_key: row.get(17)?,
            compacted,
        })
    }
}

fn attempt_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<CheckedGenerationAttempt> {
    let kind = AttemptKind::decode(&row.get::<_, String>(4)?).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let status = AttemptStatus::decode(&row.get::<_, String>(5)?, row.get(6)?).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(e))
    })?;
    let linked_turn_id: Option<String> = row.get(7)?;
    GenerationAttempt::new(GenerationAttemptData {
        id: row.get(0)?,
        session_id: row.get(1)?,
        request_id: row.get(2)?,
        parent_turn_id: row.get(3)?,
        kind,
        status,
        linked_turn_id,
        created_at: row.get(8)?,
        finished_at: row.get(9)?,
    })
    .check()
    .map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(7, rusqlite::types::Type::Text, Box::new(e))
    })
}

fn finish_read_only(db: &rusqlite::Connection, attempt: &str) -> rusqlite::Result<usize> {
    db.execute("UPDATE generation_attempts SET status='completed',error=NULL,finished_at=unixepoch()
        WHERE id=?1 AND kind IN ('options','prewarm') AND status='running' AND linked_turn_id IS NULL", [attempt])
}

fn encode_optional_u64(value: Option<u64>, column: &str) -> rusqlite::Result<Option<i64>> {
    value
        .map(|raw| {
            i64::try_from(raw).map_err(|_| {
                rusqlite::Error::ToSqlConversionFailure(Box::new(
                    DocumentError::InvalidStoredDocument(format!(
                        "generation_stages.{column} exceeds SQLite i64::MAX: {raw}"
                    )),
                ))
            })
        })
        .transpose()
}

fn insert_stage(
    db: &rusqlite::Connection,
    stage: &GenerationStage,
    usage: &str,
) -> rusqlite::Result<()> {
    let instructions_bytes = encode_optional_u64(stage.instructions_bytes, "instructions_bytes")?;
    let physical_input_tokens =
        encode_optional_u64(stage.physical_input_tokens, "physical_input_tokens")?;
    let context_window = encode_optional_u64(stage.context_window, "context_window")?;
    db.execute(
        "INSERT INTO generation_stages
         (attempt_id, stage_index, stage, backend, model, input, output, usage_json,
          duration_ms, request_attempts, retry_wait_ms, cli_version,
          instructions_bytes, session_reused, physical_input_tokens, context_window,
          cache_strategy, prefix_cache_key, compacted)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
        rusqlite::params![
            stage.attempt_id,
            i64::from(stage.stage_index),
            stage.stage,
            stage.backend,
            stage.model,
            stage.input,
            stage.output,
            usage,
            // Diagnostic durations saturate only above i64::MAX per persistence.md.
            i64::try_from(stage.duration_ms).unwrap_or(i64::MAX),
            i64::from(stage.request_attempts),
            i64::try_from(stage.retry_wait_ms).unwrap_or(i64::MAX),
            stage.cli_version,
            instructions_bytes,
            stage.session_reused.map(i64::from),
            physical_input_tokens,
            context_window,
            stage.cache_strategy.map(CacheStrategyKind::as_str),
            stage.prefix_cache_key,
            stage.compacted.map(i64::from),
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stored_attempt_rejects_inconsistent_status_error_and_records_linked_turns() {
        let storage = Storage::open(":memory:").await.unwrap();
        let session = storage
            .create_session_with_documents("time", "player", vec![])
            .await
            .unwrap();
        storage
            .start_attempt(CheckedGenerationAttempt::running(
                "attempt".into(),
                session.id.clone(),
                "request".into(),
                None,
                AttemptKind::Turn,
            ))
            .await
            .unwrap();
        assert_eq!(
            storage.attempts(&session.id).await.unwrap()[0].linked_turn_id,
            None
        );
        storage
            .connection
            .call(|db| {
                db.execute("UPDATE generation_attempts SET error='unexpected'", [])?;
                Ok::<(), rusqlite::Error>(())
            })
            .await
            .unwrap();
        assert!(storage.attempts(&session.id).await.is_err());

        storage
            .connection
            .call(|db| {
                db.execute("UPDATE generation_attempts SET error=NULL", [])?;
                Ok::<(), rusqlite::Error>(())
            })
            .await
            .unwrap();
        storage
            .commit_batch(nekos_contracts::persistence::CommitBatch {
                expected: session.boundary(),
                turn_id: "turn-1".into(),
                request_id: "request".into(),
                turn_sequence: 1,
                user_input: "hello".into(),
                end_time: "time".into(),
                usage: vec![],
                attempt_id: "attempt".into(),
                documents: vec![],
            })
            .await
            .unwrap();
        let attempts = storage.attempts(&session.id).await.unwrap();
        assert_eq!(attempts.len(), 1);
        assert_eq!(attempts[0].kind, AttemptKind::Turn);
        assert_eq!(attempts[0].status, AttemptStatus::Completed);
        assert_eq!(attempts[0].linked_turn_id.as_deref(), Some("turn-1"));

        // Failing after commit must never overwrite an already-linked attempt into an invalid
        // (status = 'failed', linked_turn_id = Some) row.
        storage
            .fail_attempt("attempt", "post-commit readback error")
            .await
            .unwrap();
        let after_fail = storage.attempts(&session.id).await.unwrap();
        assert_eq!(after_fail[0].status, AttemptStatus::Completed);
        assert_eq!(after_fail[0].linked_turn_id.as_deref(), Some("turn-1"));

        // Cancelling after commit must also never overwrite an already-linked attempt.
        storage.cancel_attempt("attempt").await.unwrap();
        let after_cancel = storage.attempts(&session.id).await.unwrap();
        assert_eq!(after_cancel[0].status, AttemptStatus::Completed);

        assert!(
            GenerationAttempt::new(GenerationAttemptData {
                id: "unlinked-completed".into(),
                session_id: session.id.clone(),
                request_id: "request-2".into(),
                parent_turn_id: None,
                kind: AttemptKind::Turn,
                status: AttemptStatus::Completed,
                linked_turn_id: None,
                created_at: 0,
                finished_at: None,
            })
            .check()
            .is_err()
        );

        storage
            .connection
            .call(|db| {
                db.execute("UPDATE generation_attempts SET linked_turn_id=NULL", [])?;
                Ok::<(), rusqlite::Error>(())
            })
            .await
            .unwrap();
        assert!(storage.attempts(&session.id).await.is_err());

        storage
            .connection
            .call(|db| {
                db.execute(
                    "UPDATE generation_attempts SET status='running', linked_turn_id='turn-1'",
                    [],
                )?;
                Ok::<(), rusqlite::Error>(())
            })
            .await
            .unwrap();
        assert!(storage.attempts(&session.id).await.is_err());
    }

    #[tokio::test]
    async fn options_attempts_complete_without_turn_and_filter_orthogonally() {
        let storage = Storage::open(":memory:").await.unwrap();
        let session = storage
            .create_session_with_documents("time", "player", vec![])
            .await
            .unwrap();
        storage
            .start_attempt(CheckedGenerationAttempt::running(
                "turn-attempt".into(),
                session.id.clone(),
                "req-turn".into(),
                None,
                AttemptKind::Turn,
            ))
            .await
            .unwrap();
        storage
            .commit_batch(nekos_contracts::persistence::CommitBatch {
                expected: session.boundary(),
                turn_id: "turn-1".into(),
                request_id: "req-turn".into(),
                turn_sequence: 1,
                user_input: "hello".into(),
                end_time: "time".into(),
                usage: vec![],
                attempt_id: "turn-attempt".into(),
                documents: vec![],
            })
            .await
            .unwrap();

        storage
            .start_attempt(CheckedGenerationAttempt::running(
                "opt-1".into(),
                session.id.clone(),
                "req-opt-1".into(),
                Some("turn-1".into()),
                AttemptKind::Options,
            ))
            .await
            .unwrap();
        storage.complete_read_only_attempt("opt-1").await.unwrap();
        let opt = storage.get_attempt("opt-1").await.unwrap().unwrap();
        assert_eq!(opt.kind, AttemptKind::Options);
        assert_eq!(opt.status, AttemptStatus::Completed);
        assert_eq!(opt.linked_turn_id, None);
        assert!(opt.finished_at.is_some());

        // complete_read_only_attempt must not affect turn attempts.
        storage
            .start_attempt(CheckedGenerationAttempt::running(
                "turn-running".into(),
                session.id.clone(),
                "req-turn-2".into(),
                Some("turn-1".into()),
                AttemptKind::Turn,
            ))
            .await
            .unwrap();
        storage
            .complete_read_only_attempt("turn-running")
            .await
            .unwrap();
        assert_eq!(
            storage
                .get_attempt("turn-running")
                .await
                .unwrap()
                .unwrap()
                .status,
            AttemptStatus::Running
        );

        let all = storage
            .attempts_filtered(&session.id, None, None, None)
            .await
            .unwrap();
        assert_eq!(all.len(), 3);
        let options_completed = storage
            .attempts_filtered(
                &session.id,
                Some(AttemptKind::Options),
                Some("completed"),
                None,
            )
            .await
            .unwrap();
        assert_eq!(options_completed.len(), 1);
        assert_eq!(options_completed[0].id, "opt-1");
        let turn_completed = storage
            .attempts_filtered(
                &session.id,
                Some(AttemptKind::Turn),
                Some("completed"),
                None,
            )
            .await
            .unwrap();
        assert_eq!(turn_completed.len(), 1);
        assert_eq!(turn_completed[0].id, "turn-attempt");
        assert_eq!(
            storage
                .completed_attempt_for_turn("turn-1")
                .await
                .unwrap()
                .unwrap()
                .id,
            "turn-attempt"
        );
    }

    #[tokio::test]
    async fn generation_stage_cli_audit_metadata_round_trips_and_encodes_bool_as_zero_one() {
        let storage = Storage::open(":memory:").await.unwrap();
        let session = storage
            .create_session_with_documents("time", "player", vec![])
            .await
            .unwrap();
        storage
            .start_attempt(CheckedGenerationAttempt::running(
                "attempt".into(),
                session.id,
                "req".into(),
                None,
                AttemptKind::Turn,
            ))
            .await
            .unwrap();

        let stages = vec![
            GenerationStage {
                attempt_id: "attempt".into(),
                stage_index: 0,
                stage: "writer".into(),
                backend: "openai-compatible".into(),
                model: "gpt-test".into(),
                input: Some("in-0".into()),
                output: "out-0".into(),
                usage: nekos_contracts::Usage::ZERO,
                duration_ms: 10,
                request_attempts: 1,
                retry_wait_ms: 0,
                cli_version: None,
                instructions_bytes: None,
                session_reused: None,
                cache_strategy: None,
                prefix_cache_key: None,
                compacted: None,
                physical_input_tokens: None,
                context_window: None,
            },
            GenerationStage {
                attempt_id: "attempt".into(),
                stage_index: 1,
                stage: "writer".into(),
                backend: "claude-cli".into(),
                model: "sonnet".into(),
                input: Some("in-1".into()),
                output: "out-1".into(),
                usage: nekos_contracts::Usage::ZERO,
                duration_ms: 20,
                request_attempts: 1,
                retry_wait_ms: 0,
                cli_version: Some("claude-code 1.2.3".into()),
                instructions_bytes: Some(4096),
                session_reused: Some(false),
                cache_strategy: Some(CacheStrategyKind::SingleSessionOnly),
                prefix_cache_key: Some("prefix-1".into()),
                compacted: Some(false),
                physical_input_tokens: Some(120_000),
                context_window: Some(200_000),
            },
            GenerationStage {
                attempt_id: "attempt".into(),
                stage_index: 2,
                stage: "writer".into(),
                backend: "claude-cli".into(),
                model: "sonnet".into(),
                input: Some("in-2".into()),
                output: "out-2".into(),
                usage: nekos_contracts::Usage::ZERO,
                duration_ms: 30,
                request_attempts: 1,
                retry_wait_ms: 0,
                cli_version: Some("claude-code 1.2.3".into()),
                instructions_bytes: Some(0),
                session_reused: Some(true),
                cache_strategy: Some(CacheStrategyKind::ExplicitCrossSession),
                prefix_cache_key: Some("prefix-2".into()),
                compacted: Some(true),
                physical_input_tokens: Some(0),
                context_window: Some(200_000),
            },
            GenerationStage {
                attempt_id: "attempt".into(),
                stage_index: 3,
                stage: "writer".into(),
                backend: "codex-app-server".into(),
                model: "gpt-test".into(),
                input: Some("in-3".into()),
                output: "out-3".into(),
                usage: nekos_contracts::Usage::ZERO,
                duration_ms: 40,
                request_attempts: 1,
                retry_wait_ms: 0,
                cli_version: None,
                instructions_bytes: None,
                session_reused: Some(true),
                cache_strategy: Some(CacheStrategyKind::SingleSessionOnly),
                prefix_cache_key: None,
                compacted: Some(false),
                physical_input_tokens: None,
                context_window: None,
            },
        ];

        for stage in &stages {
            storage.record_stage(stage.clone()).await.unwrap();
        }

        assert_eq!(storage.stages("attempt").await.unwrap(), stages);

        let raw_flags: Vec<(Option<i64>, Option<String>, Option<i64>)> = storage
            .connection
            .call(|db| {
                let mut stmt = db.prepare(
                    "SELECT session_reused, cache_strategy, compacted FROM generation_stages
                     WHERE attempt_id = 'attempt' ORDER BY stage_index",
                )?;
                stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                    .collect()
            })
            .await
            .unwrap();
        assert_eq!(
            raw_flags,
            vec![
                (None, None, None),
                (Some(0), Some("single_session_only".into()), Some(0)),
                (Some(1), Some("explicit_cross_session".into()), Some(1)),
                (Some(1), Some("single_session_only".into()), Some(0)),
            ]
        );

        // Legacy `implicit_cross_session` was retired in v15 and must fail on readback.
        storage
            .connection
            .call(|db| {
                db.execute(
                    "UPDATE generation_stages SET cache_strategy = 'implicit_cross_session'
                     WHERE attempt_id = 'attempt' AND stage_index = 1",
                    [],
                )?;
                Ok::<(), rusqlite::Error>(())
            })
            .await
            .unwrap();
        let err = storage.stages("attempt").await.unwrap_err();
        assert!(matches!(err, crate::Error::Database(_)), "{err}");
        assert!(err.to_string().contains("implicit_cross_session"), "{err}");
    }

    #[tokio::test]
    async fn cancel_and_fail_do_not_overwrite_completed_read_only_attempts() {
        let storage = Storage::open_in_memory().await.unwrap();
        let session = storage
            .create_session_with_documents("time", "player", vec![])
            .await
            .unwrap();

        for (id, kind) in [
            ("opt-completed", AttemptKind::Options),
            ("prewarm-completed", AttemptKind::Prewarm),
        ] {
            storage
                .start_attempt(CheckedGenerationAttempt::running(
                    id.into(),
                    session.id.clone(),
                    format!("req-{id}"),
                    None,
                    kind,
                ))
                .await
                .unwrap();
            storage.complete_read_only_attempt(id).await.unwrap();

            storage.cancel_attempt(id).await.unwrap();
            let after_cancel = storage.get_attempt(id).await.unwrap().unwrap();
            assert_eq!(after_cancel.status, AttemptStatus::Completed);
            assert_eq!(after_cancel.linked_turn_id, None);

            storage.fail_attempt(id, "late failure").await.unwrap();
            let after_fail = storage.get_attempt(id).await.unwrap().unwrap();
            assert_eq!(after_fail.status, AttemptStatus::Completed);
            assert_eq!(after_fail.linked_turn_id, None);
        }

        storage
            .record_prewarm(
                session.id.clone(),
                None,
                "req-standalone-prewarm".into(),
                GenerationStage {
                    attempt_id: "prewarm-standalone".into(),
                    stage_index: 0,
                    stage: "prewarm".into(),
                    backend: "fake".into(),
                    model: "fake-model".into(),
                    input: None,
                    output: "{}".into(),
                    usage: nekos_contracts::Usage::ZERO,
                    duration_ms: 5,
                    request_attempts: 1,
                    retry_wait_ms: 0,
                    cli_version: None,
                    instructions_bytes: None,
                    session_reused: None,
                    cache_strategy: None,
                    prefix_cache_key: None,
                    compacted: None,
                    physical_input_tokens: None,
                    context_window: None,
                },
                None,
                None,
            )
            .await
            .unwrap();
        storage.cancel_attempt("prewarm-standalone").await.unwrap();
        storage
            .fail_attempt("prewarm-standalone", "late failure")
            .await
            .unwrap();
        assert_eq!(
            storage
                .get_attempt("prewarm-standalone")
                .await
                .unwrap()
                .unwrap()
                .status,
            AttemptStatus::Completed
        );

        // Running attempts still transition cleanly and remain immutable once terminal.
        for (id, kind) in [
            ("opt-cancel", AttemptKind::Options),
            ("prewarm-cancel", AttemptKind::Prewarm),
            ("turn-cancel", AttemptKind::Turn),
        ] {
            storage
                .start_attempt(CheckedGenerationAttempt::running(
                    id.into(),
                    session.id.clone(),
                    format!("req-{id}"),
                    None,
                    kind,
                ))
                .await
                .unwrap();
            storage.cancel_attempt(id).await.unwrap();
            assert_eq!(
                storage.get_attempt(id).await.unwrap().unwrap().status,
                AttemptStatus::Cancelled
            );
            storage.fail_attempt(id, "should not overwrite").await.unwrap();
            assert_eq!(
                storage.get_attempt(id).await.unwrap().unwrap().status,
                AttemptStatus::Cancelled
            );
        }

        for (id, kind) in [
            ("opt-fail", AttemptKind::Options),
            ("prewarm-fail", AttemptKind::Prewarm),
            ("turn-fail", AttemptKind::Turn),
        ] {
            storage
                .start_attempt(CheckedGenerationAttempt::running(
                    id.into(),
                    session.id.clone(),
                    format!("req-{id}"),
                    None,
                    kind,
                ))
                .await
                .unwrap();
            storage.fail_attempt(id, "expected failure").await.unwrap();
            assert_eq!(
                storage.get_attempt(id).await.unwrap().unwrap().status,
                AttemptStatus::Failed {
                    error: "expected failure".into()
                }
            );
            storage.cancel_attempt(id).await.unwrap();
            assert_eq!(
                storage.get_attempt(id).await.unwrap().unwrap().status,
                AttemptStatus::Failed {
                    error: "expected failure".into()
                }
            );
        }
    }
}
