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

    /// Fetch only component-selected native responses in one connection task.
    pub(crate) async fn writer_responses(
        &self,
        turn_ids: Vec<String>,
        model: &str,
    ) -> Result<std::collections::BTreeMap<String, ModelContent>> {
        if turn_ids.is_empty() {
            return Ok(std::collections::BTreeMap::default());
        }
        let model = model.to_owned();
        let rows = self.connection.call(move |db| {
            let mut rows = Vec::new();
            // Stay below SQLite's variable limit even for very long histories.
            for chunk in turn_ids.chunks(500) {
                let placeholders = std::iter::repeat_n("?", chunk.len()).collect::<Vec<_>>().join(",");
                let sql = format!("SELECT turn_id, content_json FROM writer_responses WHERE model = ? AND turn_id IN ({placeholders})");
                let mut statement = db.prepare(&sql)?;
                let parameters = std::iter::once(&model).chain(chunk.iter());
                let selected = statement.query_map(rusqlite::params_from_iter(parameters), |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
                rows.extend(selected.collect::<std::result::Result<Vec<_>, _>>()?);
            }
            Ok(rows)
        }).await?;
        rows.into_iter()
            .map(|(id, raw)| Ok((id, serde_json::from_str(&raw)?)))
            .collect()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn batch_responses_filter_selected_turns_and_models_across_chunks() {
        let storage = Storage {
            connection: tokio_rusqlite::Connection::open_in_memory().await.unwrap(),
        };
        storage.connection.call(|db| -> rusqlite::Result<()> {
            db.execute_batch("CREATE TABLE writer_responses(turn_id TEXT PRIMARY KEY, model TEXT NOT NULL, content_json TEXT NOT NULL)")?;
            let tx = db.transaction()?;
            for index in 0..505 {
                let response = ModelContent::model_text(format!("response-{index}"));
                tx.execute("INSERT INTO writer_responses VALUES (?1, ?2, ?3)", rusqlite::params![
                    index.to_string(), if index == 0 { "other-model" } else { "selected-model" },
                    serde_json::to_string(&response).unwrap(),
                ])?;
            }
            // Unselected responses must never be read or decoded, even for the same model.
            tx.execute("INSERT INTO writer_responses VALUES ('other-branch', 'selected-model', 'invalid-json')", [])?;
            tx.commit()?;
            Ok(())
        }).await.unwrap();
        let mut selected: Vec<_> = (0..505).rev().map(|index| index.to_string()).collect();
        selected.push("missing-response".into());
        let responses = storage
            .writer_responses(selected, "selected-model")
            .await
            .unwrap();
        assert_eq!(responses.len(), 504);
        assert!(!responses.contains_key("0"));
        assert!(!responses.contains_key("other-branch"));
        assert!(!responses.contains_key("missing-response"));
        assert_eq!(responses["504"], ModelContent::model_text("response-504"));
        assert!(
            storage
                .writer_responses(vec![], "selected-model")
                .await
                .unwrap()
                .is_empty()
        );
    }
}
