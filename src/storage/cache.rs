//! Component-independent preparation storage.
use super::Storage;
use crate::storage::{Error, Result};

use tokio_rusqlite::{rusqlite, rusqlite::OptionalExtension};

impl Storage {
    pub async fn load_prepared_result(
        &self,
        run_key: &str,
        request: &str,
    ) -> Result<Option<serde_json::Value>> {
        self.prepared_result(run_key, request, None).await
    }
    /// Insert once and return the winner, including a concurrent executor's result.
    pub async fn insert_prepared_result_if_absent(
        &self,
        run_key: &str,
        request: &str,
        candidate: &serde_json::Value,
    ) -> Result<serde_json::Value> {
        self.prepared_result(run_key, request, Some(candidate))
            .await?
            .ok_or_else(|| {
                Error::PreparationConflict("preparation insert returned no winner".into())
            })
    }
    async fn prepared_result(
        &self,
        run_key: &str,
        request: &str,
        candidate: Option<&serde_json::Value>,
    ) -> Result<Option<serde_json::Value>> {
        let key = run_key.to_owned();
        let request_copy = request.to_owned();
        let output = candidate.map(serde_json::to_string).transpose()?;
        let row: Option<(String, String)> = self
            .connection
            .call(move |db| {
                if let Some(output) = output {
                    db.execute(
                        "INSERT OR IGNORE INTO prepared_results(run_key, request_json, output_json)
                         VALUES (?1, ?2, ?3)",
                        rusqlite::params![key, request_copy, output],
                    )?;
                }
                db.query_row(
                    "SELECT request_json, output_json FROM prepared_results WHERE run_key = ?1",
                    [&key],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
            })
            .await?;
        row.map(|(saved_request, output)| {
            if saved_request != request {
                return Err(Error::PreparationConflict(
                    "preparation replay request mismatch; refusing to replace a saved result"
                        .into(),
                ));
            }
            Ok(serde_json::from_str(&output)?)
        })
        .transpose()
    }
}
