//! Legacy Corrector record access retained for migration diagnostics.
//! Active inference lifecycle is implemented by storage/backend.rs and inference::Runtime.
//! Persistent Corrector conversation lifecycle and synchronization state.
use super::Storage;
use crate::Error;
use crate::Result;
use crate::contracts::legacy::CorrectorThread;
use tokio_rusqlite::rusqlite;
use tokio_rusqlite::rusqlite::OptionalExtension;

impl Storage {
    pub async fn active_corrector_thread(
        &self,
        session_id: &str,
        lane: &str,
    ) -> Result<Option<CorrectorThread>> {
        self.active_corrector_thread_for_backend(session_id, lane, "codex-app-server")
            .await
    }

    pub async fn active_corrector_thread_for_backend(
        &self,
        session_id: &str,
        lane: &str,
        backend: &str,
    ) -> Result<Option<CorrectorThread>> {
        let values = (session_id.to_owned(), lane.to_owned(), backend.to_owned());
        Ok(self
            .connection
            .call(move |db| {
                db.query_row(
                    "SELECT id, session_id, lane, thread_id, fingerprint, full_context,
                        last_synced_turn_id, state, pending_attempt_id, pending_turn_id,
                        cold_seed_tokens, last_input_tokens, last_cached_input_tokens,
                        last_cache_write_input_tokens, ewma_new_tokens, usage_calls, seed_input_chars, ewma_growth_tokens
                 FROM corrector_threads
                 WHERE session_id = ?1 AND lane = ?2 AND backend = ?3 AND active = 1",
                    rusqlite::params![values.0, values.1, values.2],
                    corrector_thread_from_row,
                )
                .optional()
            })
            .await?)
    }

    pub async fn corrector_threads_for_attempt(
        &self,
        attempt_id: &str,
    ) -> Result<Vec<CorrectorThread>> {
        self.corrector_threads_for_attempt_and_backend(attempt_id, "codex-app-server")
            .await
    }

    pub async fn corrector_threads_for_attempt_and_backend(
        &self,
        attempt_id: &str,
        backend: &str,
    ) -> Result<Vec<CorrectorThread>> {
        let attempt_id = attempt_id.to_owned();
        let backend = backend.to_owned();
        Ok(self
            .connection
            .call(move |db| {
                let mut statement = db.prepare(
                    "SELECT id, session_id, lane, thread_id, fingerprint, full_context,
                        last_synced_turn_id, state, pending_attempt_id, pending_turn_id,
                        cold_seed_tokens, last_input_tokens, last_cached_input_tokens,
                        last_cache_write_input_tokens, ewma_new_tokens, usage_calls, seed_input_chars, ewma_growth_tokens
                 FROM corrector_threads WHERE active = 1 AND pending_attempt_id = ?1 AND backend = ?2",
                )?;
                statement
                    .query_map(rusqlite::params![attempt_id, backend], corrector_thread_from_row)?
                    .collect()
            })
            .await?)
    }

    pub async fn replace_corrector_thread(
        &self,
        session_id: &str,
        lane: &str,
        thread_id: &str,
        fingerprint: &str,
        full_context: bool,
    ) -> Result<CorrectorThread> {
        self.replace_corrector_thread_for_backend(
            session_id,
            lane,
            thread_id,
            fingerprint,
            full_context,
            "codex-app-server",
        )
        .await
    }

    pub async fn replace_corrector_thread_for_backend(
        &self,
        session_id: &str,
        lane: &str,
        thread_id: &str,
        fingerprint: &str,
        full_context: bool,
        backend: &str,
    ) -> Result<CorrectorThread> {
        let values = (
            session_id.to_owned(),
            lane.to_owned(),
            thread_id.to_owned(),
            fingerprint.to_owned(),
            full_context,
            backend.to_owned(),
        );
        self.connection
            .call(move |db| {
                let tx = db.transaction()?;
                tx.execute(
                "UPDATE corrector_threads SET active = 0, state = 'stale', updated_at = unixepoch()
                 WHERE session_id = ?1 AND lane = ?2 AND backend = ?3 AND active = 1",
                rusqlite::params![values.0, values.1, values.5],
            )?;
                tx.execute(
                    "INSERT INTO corrector_threads
                 (session_id, lane, thread_id, fingerprint, full_context, backend)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    rusqlite::params![values.0, values.1, values.2, values.3, values.4, values.5],
                )?;
                tx.commit()?;
                Ok(())
            })
            .await?;
        self.active_corrector_thread_for_backend(session_id, lane, backend)
            .await?
            .ok_or_else(|| Error::InvalidModelOutput("failed to persist Codex thread".into()))
    }

    pub async fn invalidate_corrector_thread(&self, id: i64) -> Result<()> {
        self.connection.call(move |db| {
            db.execute("UPDATE corrector_threads SET active = 0, state = 'stale', updated_at = unixepoch() WHERE id = ?1", [id])?;
            Ok(())
        }).await?;
        Ok(())
    }

    pub async fn begin_corrector_call(&self, id: i64, attempt_id: &str) -> Result<()> {
        let attempt_id = attempt_id.to_owned();
        self.connection
            .call(move |db| {
                db.execute(
                    "UPDATE corrector_threads SET state = 'in_flight', pending_attempt_id = ?2,
                pending_turn_id = NULL, updated_at = unixepoch() WHERE id = ?1",
                    rusqlite::params![id, attempt_id],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn mark_corrector_pending(&self, id: i64, attempt_id: &str) -> Result<()> {
        let attempt_id = attempt_id.to_owned();
        self.connection
            .call(move |db| {
                db.execute(
                    "UPDATE corrector_threads SET state = 'pending', pending_attempt_id = ?2,
                        pending_turn_id = NULL, updated_at = unixepoch() WHERE id = ?1",
                    rusqlite::params![id, attempt_id],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn finish_corrector_sync(&self, id: i64, turn_id: Option<&str>) -> Result<()> {
        let turn_id = turn_id.map(str::to_owned);
        self.connection
            .call(move |db| {
                db.execute(
                    "UPDATE corrector_threads SET state = 'clean', pending_attempt_id = NULL,
                        pending_turn_id = NULL,
                        last_synced_turn_id = COALESCE(?2, last_synced_turn_id),
                        updated_at = unixepoch() WHERE id = ?1",
                    rusqlite::params![id, turn_id],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    /// Advance synchronization and retain the current attempt atomically.
    pub async fn finish_corrector_call(
        &self,
        id: i64,
        attempt_id: &str,
        turn_id: Option<&str>,
    ) -> Result<()> {
        let attempt_id = attempt_id.to_owned();
        let turn_id = turn_id.map(str::to_owned);
        self.connection
            .call(move |db| {
                db.execute(
                    "UPDATE corrector_threads SET state = 'pending', pending_attempt_id = ?2,
                pending_turn_id = NULL, last_synced_turn_id = COALESCE(?3, last_synced_turn_id),
                updated_at = unixepoch() WHERE id = ?1",
                    rusqlite::params![id, attempt_id, turn_id],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn update_corrector_usage(
        &self,
        id: i64,
        usage: &crate::contracts::Usage,
        cold_seed: bool,
        clean_input_chars: u64,
    ) -> Result<()> {
        let input = usage.input_tokens;
        let cached = usage.cached_input_tokens;
        let cache_write = usage.cache_write_input_tokens;
        let fresh = input.saturating_sub(cached);
        self.connection
            .call(move |db| {
                db.execute(
                    "UPDATE corrector_threads SET
                   cold_seed_tokens = CASE WHEN ?5 THEN ?2 ELSE cold_seed_tokens END,
                   seed_input_chars = CASE WHEN ?5 THEN ?7 ELSE seed_input_chars END,
                   usage_calls = CASE WHEN ?5 THEN 1 ELSE usage_calls + 1 END,
                   ewma_growth_tokens = CASE WHEN ?5 THEN 0
                     WHEN ?2 <= last_input_tokens THEN ewma_growth_tokens
                     WHEN ewma_growth_tokens = 0 THEN ?2 - last_input_tokens
                     ELSE (ewma_growth_tokens * 3 + MIN(?2 - last_input_tokens, ewma_growth_tokens * 3)) / 4 END,
                   last_input_tokens = ?2, last_cached_input_tokens = ?3,
                   last_cache_write_input_tokens = ?6,
                   ewma_new_tokens = CASE WHEN ?5 THEN 0
                     WHEN ewma_new_tokens = 0 THEN ?4
                     ELSE (ewma_new_tokens * 3 + ?4) / 4 END,
                   updated_at = unixepoch() WHERE id = ?1",
                    rusqlite::params![id, input, cached, fresh, cold_seed, cache_write, clean_input_chars],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }
}

fn corrector_thread_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<CorrectorThread> {
    Ok(CorrectorThread {
        id: row.get(0)?,
        session_id: row.get(1)?,
        lane: row.get(2)?,
        thread_id: row.get(3)?,
        fingerprint: row.get(4)?,
        full_context: row.get(5)?,
        last_synced_turn_id: row.get(6)?,
        state: row.get(7)?,
        pending_attempt_id: row.get(8)?,
        pending_turn_id: row.get(9)?,
        cold_seed_tokens: row.get::<_, i64>(10)? as u64,
        last_input_tokens: row.get::<_, i64>(11)? as u64,
        last_cached_input_tokens: row.get::<_, i64>(12)? as u64,
        last_cache_write_input_tokens: row.get::<_, i64>(13)? as u64,
        ewma_new_tokens: row.get::<_, i64>(14)? as u64,
        usage_calls: row.get::<_, i64>(15)? as u64,
        seed_input_chars: row.get::<_, i64>(16)? as u64,
        ewma_growth_tokens: row.get::<_, i64>(17)? as u64,
    })
}
