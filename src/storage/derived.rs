//! Recomputable component results, separate from authoritative committed documents.
use super::{Storage, documents::decode_present_document};
use crate::contracts::persistence::Document;
use crate::storage::Result;
use std::collections::BTreeMap;
use tokio_rusqlite::{rusqlite, rusqlite::OptionalExtension};
impl Storage {
    pub async fn cached_documents(
        &self,
        namespace: &str,
        keys: &[String],
    ) -> Result<BTreeMap<String, Document>> {
        let namespace = namespace.to_owned();
        let keys = keys.to_vec();
        let rows = self
            .connection
            .call(move |db| {
                let mut s = db.prepare(
                    "SELECT kind, version, payload_json
                     FROM derived_documents
                     WHERE namespace = ?1 AND cache_key = ?2",
                )?;
                let mut rows = Vec::new();
                for key in keys {
                    if let Some(v) = s
                        .query_row(rusqlite::params![namespace, key], |r| {
                            Ok((
                                r.get::<_, String>(0)?,
                                r.get::<_, u32>(1)?,
                                r.get::<_, String>(2)?,
                            ))
                        })
                        .optional()?
                    {
                        rows.push((key, v));
                    }
                }
                Ok(rows)
            })
            .await?;
        rows.into_iter()
            .map(|(key, (kind, version, raw))| {
                Ok((key, decode_present_document(kind, version, &raw)?))
            })
            .collect()
    }
    pub async fn cache_documents(
        &self,
        namespace: &str,
        documents: &BTreeMap<String, Document>,
    ) -> Result<()> {
        let namespace = namespace.to_owned();
        let mut rows = Vec::new();
        for (key, document) in documents {
            let payload = document
                .payload()
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?;
            rows.push((
                key.clone(),
                document.kind().clone(),
                *document.version(),
                payload,
            ));
        }
        self.connection
            .call(move |db| {
                let tx = db.transaction()?;
                for (key, kind, version, raw) in rows {
                    if let Some(raw) = raw {
                        tx.execute(
                            "INSERT INTO derived_documents
                             (namespace, cache_key, kind, version, payload_json)
                             VALUES (?1, ?2, ?3, ?4, ?5)
                             ON CONFLICT(namespace, cache_key) DO UPDATE SET
                                 kind = excluded.kind,
                                 version = excluded.version,
                                 payload_json = excluded.payload_json",
                            rusqlite::params![namespace, key, kind, version, raw],
                        )?;
                    } else {
                        tx.execute(
                            "DELETE FROM derived_documents
                             WHERE namespace = ?1 AND cache_key = ?2",
                            rusqlite::params![namespace, key],
                        )?;
                    }
                }
                tx.commit()
            })
            .await?;
        Ok(())
    }
}
