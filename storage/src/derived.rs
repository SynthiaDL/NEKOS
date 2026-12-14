//! Recomputable component results, separate from authoritative committed documents.
use super::{Storage, documents::decode_present_document};
use crate::Result;
use nekos_contracts::persistence::Document;
use std::collections::BTreeMap;
use tokio_rusqlite::{rusqlite, rusqlite::OptionalExtension};

/// Access to opaque derived documents in the caller's SQLite transaction.
pub struct DerivedDocuments<'a>(pub(crate) &'a rusqlite::Connection);

impl DerivedDocuments<'_> {
    pub fn get(&self, namespace: &str, key: &str) -> Result<Option<Document>> {
        let raw = self
            .0
            .prepare_cached(
                "SELECT kind, version, payload_json FROM derived_documents
             WHERE namespace = ?1 AND cache_key = ?2",
            )?
            .query_row([namespace, key], |r| {
                Ok((r.get::<_, String>(0)?, r.get(1)?, r.get::<_, String>(2)?))
            })
            .optional()?;
        raw.map(|(kind, version, raw)| decode_present_document(kind, version, &raw))
            .transpose()
    }

    pub fn get_many(&self, namespace: &str, keys: &[String]) -> Result<BTreeMap<String, Document>> {
        let mut docs = BTreeMap::new();
        if keys.is_empty() {
            return Ok(docs);
        }
        if keys.len() == 1 {
            if let Some(doc) = self.get(namespace, &keys[0])? {
                docs.insert(keys[0].clone(), doc);
            }
            return Ok(docs);
        }
        for chunk in keys.chunks(500) {
            let placeholders = std::iter::repeat_n("?", chunk.len())
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "SELECT cache_key, kind, version, payload_json
                 FROM derived_documents
                 WHERE namespace = ? AND cache_key IN ({placeholders})"
            );
            let mut statement = self.0.prepare(&sql)?;
            let values = std::iter::once(namespace).chain(chunk.iter().map(String::as_str));
            let rows = statement
                .query_map(rusqlite::params_from_iter(values), |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, u32>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (key, kind, version, raw) in rows {
                docs.insert(key, decode_present_document(kind, version, &raw)?);
            }
        }
        Ok(docs)
    }

    pub fn write(&self, namespace: &str, documents: &BTreeMap<String, Document>) -> Result<()> {
        for (key, document) in documents {
            if let Some(payload) = document.payload() {
                self.0.execute(
                    "INSERT INTO derived_documents(namespace,cache_key,kind,version,payload_json)
                     VALUES (?1,?2,?3,?4,?5)
                     ON CONFLICT(namespace,cache_key) DO UPDATE SET
                        kind=excluded.kind,version=excluded.version,payload_json=excluded.payload_json",
                    rusqlite::params![namespace,key,document.kind(),document.version(),serde_json::to_string(payload)?],
                )?;
            } else {
                self.0.execute(
                    "DELETE FROM derived_documents WHERE namespace=?1 AND cache_key=?2",
                    [namespace, key],
                )?;
            }
        }
        Ok(())
    }
}

impl Storage {
    pub async fn cached_documents(
        &self,
        namespace: &str,
        keys: &[String],
    ) -> Result<BTreeMap<String, Document>> {
        if keys.is_empty() {
            return Ok(BTreeMap::new());
        }
        let namespace = namespace.to_owned();
        let keys = keys.to_vec();
        self.connection
            .call_raw(move |db| DerivedDocuments(db).get_many(&namespace, &keys))
            .await?
    }

    pub async fn cache_documents(
        &self,
        namespace: &str,
        documents: &BTreeMap<String, Document>,
    ) -> Result<()> {
        let namespace = namespace.to_owned();
        let documents = documents.clone();
        self.connection
            .call_raw(move |db| {
                let tx = db.transaction()?;
                DerivedDocuments(&tx).write(&namespace, &documents)?;
                tx.commit()?;
                Ok(())
            })
            .await?
    }
}

#[cfg(test)]
#[path = "derived_tests.rs"]
mod tests;
