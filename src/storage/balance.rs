//! Cached balance recognition of committed speech blocks, one row per turn and definitions.
use super::Storage;
use crate::Result;
use crate::balance::Label;
use std::collections::BTreeMap;
use tokio_rusqlite::rusqlite;

impl Storage {
    pub async fn balance_labels(
        &self,
        version: &str,
        turn_ids: &[String],
    ) -> Result<BTreeMap<String, Vec<Label>>> {
        let version = version.to_owned();
        let turn_ids = turn_ids.to_vec();
        let rows = self
            .connection
            .call(move |db| {
                let mut statement = db.prepare(
                    "SELECT labels_json FROM balance_labels WHERE turn_id = ?1 AND version = ?2",
                )?;
                let mut rows = Vec::new();
                for id in turn_ids {
                    let found: Option<String> = statement
                        .query_row(rusqlite::params![id, version], |row| row.get(0))
                        .map(Some)
                        .or_else(|e| match e {
                            rusqlite::Error::QueryReturnedNoRows => Ok(None),
                            e => Err(e),
                        })?;
                    if let Some(json) = found {
                        rows.push((id, json));
                    }
                }
                Ok(rows)
            })
            .await?;
        rows.into_iter()
            .map(|(id, json)| Ok((id, serde_json::from_str(&json)?)))
            .collect()
    }

    pub async fn save_balance_labels(
        &self,
        version: &str,
        labels: &BTreeMap<String, Vec<Label>>,
    ) -> Result<()> {
        let version = version.to_owned();
        let rows = labels
            .iter()
            .map(|(id, labels)| Ok((id.clone(), serde_json::to_string(labels)?)))
            .collect::<Result<Vec<_>>>()?;
        self.connection
            .call(move |db| {
                let tx = db.transaction()?;
                for (id, json) in rows {
                    tx.execute(
                        "INSERT OR REPLACE INTO balance_labels(turn_id, version, labels_json)
                         VALUES (?1, ?2, ?3)",
                        rusqlite::params![id, version, json],
                    )?;
                }
                tx.commit()
            })
            .await?;
        Ok(())
    }
}
