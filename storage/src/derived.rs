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
        let namespace = namespace.to_owned();
        let keys = keys.to_vec();
        self.connection
            .call_raw(move |db| {
                let mut docs = BTreeMap::new();
                for key in keys {
                    if let Some(doc) = DerivedDocuments(db).get(&namespace, &key)? {
                        docs.insert(key, doc);
                    }
                }
                Ok(docs)
            })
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
