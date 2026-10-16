//! Writer caches, native responses and accepted preparation storage.
use super::Storage;
use crate::Error;
use crate::Result;
use crate::llm::ModelContent;
use crate::runtime_types::WriterCache;
use tokio_rusqlite::rusqlite;
use tokio_rusqlite::rusqlite::OptionalExtension;

impl Storage {
    pub async fn latest_compatible_writer_cache(
        &self,
        root_session_id: &str,
        last_turn_id: Option<&str>,
        model: &str,
        fingerprint: &str,
    ) -> Result<Option<WriterCache>> {
        let values = (
            root_session_id.to_owned(),
            last_turn_id.map(str::to_owned),
            model.to_owned(),
            fingerprint.to_owned(),
        );
        Ok(self
            .connection
            .call(move |db| {
                db.query_row(
                    "WITH RECURSIVE
                 family(id) AS (
                     SELECT ?1
                     UNION
                     SELECT s.id FROM sessions s JOIN family f ON s.parent_session_id = f.id
                 ),
                 turn_chain(id, parent_turn_id, depth) AS (
                     SELECT id, parent_turn_id, 0 FROM turns WHERE id = ?2
                     UNION ALL
                     SELECT t.id, t.parent_turn_id, c.depth + 1
                     FROM turns t JOIN turn_chain c ON c.parent_turn_id = t.id
                 )
                 SELECT wc.session_id, wc.model, wc.fingerprint, wc.anchor_turn_id,
                        wc.cache_name, wc.expires_at, wc.cached_tokens
                 FROM writer_caches wc
                 LEFT JOIN turn_chain tc ON tc.id = wc.anchor_turn_id
                 WHERE wc.session_id IN (SELECT id FROM family)
                   AND wc.model = ?3
                   AND wc.fingerprint = ?4
                   AND (wc.anchor_turn_id IS NULL OR tc.id IS NOT NULL)
                 ORDER BY CASE WHEN wc.anchor_turn_id IS NULL THEN 1 ELSE 0 END,
                          tc.depth ASC,
                          wc.id DESC
                 LIMIT 1",
                    rusqlite::params![values.0, values.1, values.2, values.3],
                    |row| {
                        Ok(WriterCache {
                            session_id: row.get(0)?,
                            model: row.get(1)?,
                            fingerprint: row.get(2)?,
                            anchor_turn_id: row.get(3)?,
                            cache_name: row.get(4)?,
                            expires_at: row.get(5)?,
                            cached_tokens: row.get::<_, i64>(6)? as u64,
                        })
                    },
                )
                .optional()
            })
            .await?)
    }

    pub async fn save_writer_cache(&self, cache: WriterCache) -> Result<()> {
        self.connection.call(move |db| {
            db.execute(
                "INSERT INTO writer_caches
                 (session_id, model, fingerprint, anchor_turn_id, cache_name, expires_at, cached_tokens)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                rusqlite::params![
                    cache.session_id, cache.model, cache.fingerprint, cache.anchor_turn_id,
                    cache.cache_name, cache.expires_at, cache.cached_tokens as i64
                ],
            )?;
            Ok(())
        }).await?;
        Ok(())
    }

    pub async fn update_writer_cache(&self, cache: WriterCache) -> Result<()> {
        self.connection
            .call(move |db| {
                db.execute(
                    "UPDATE writer_caches
                 SET expires_at = ?2, cached_tokens = ?3
                 WHERE cache_name = ?1",
                    rusqlite::params![
                        cache.cache_name,
                        cache.expires_at,
                        cache.cached_tokens as i64
                    ],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn writer_response(
        &self,
        turn_id: &str,
        model: &str,
    ) -> Result<Option<ModelContent>> {
        let values = (turn_id.to_owned(), model.to_owned());
        let raw = self
            .connection
            .call(move |db| {
                db.query_row(
                    "SELECT content_json FROM writer_responses
                     WHERE turn_id = ?1 AND model = ?2",
                    rusqlite::params![values.0, values.1],
                    |row| row.get::<_, String>(0),
                )
                .optional()
            })
            .await?;
        raw.map(|content| serde_json::from_str(&content).map_err(Into::into))
            .transpose()
    }

    pub async fn planner_step(
        &self,
        run_key: &str,
        request: &str,
        candidate: Option<&crate::background::BackgroundOutput>,
    ) -> Result<Option<crate::background::BackgroundOutput>> {
        let value = candidate.map(serde_json::to_value).transpose()?;
        self.prepared_step(run_key, request, value.as_ref())
            .await?
            .map(serde_json::from_value)
            .transpose()
            .map_err(Into::into)
    }

    pub async fn prepared_step(
        &self,
        run_key: &str,
        request: &str,
        candidate: Option<&serde_json::Value>,
    ) -> Result<Option<serde_json::Value>> {
        let key = run_key.to_owned();
        let request_copy = request.to_owned();
        let output = candidate.map(serde_json::to_string).transpose()?;
        let row: Option<(String, String)> = self.connection.call(move |db| {
            if let Some(output) = output {
                db.execute("INSERT OR IGNORE INTO activity_planner_steps(run_key, step_index, request_json, output_json) VALUES (?1, ?2, ?3, ?4)",
                    rusqlite::params![key, 0_i64, request_copy, output])?;
            }
            db.query_row("SELECT request_json, output_json FROM activity_planner_steps WHERE run_key=?1 AND step_index=?2",
                rusqlite::params![key, 0_i64], |r| Ok((r.get(0)?, r.get(1)?))).optional()
        }).await?;
        row.map(|(saved_request, output)| {
            if saved_request != request {
                return Err(Error::InvalidModelOutput(
                    "planner replay request mismatch; refusing to redraw".into(),
                ));
            }
            Ok(serde_json::from_str(&output)?)
        })
        .transpose()
    }
}
