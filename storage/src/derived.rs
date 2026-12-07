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
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn cached_documents_batches_across_chunk_boundary_with_missing_and_isolated_namespaces() {
        let storage = Storage::open_in_memory().await.unwrap();
        let ns_a = "ns-a/v1";
        let ns_b = "ns-b/v1";

        let mut entries_a = BTreeMap::new();
        for index in 0..505usize {
            let doc = Document::encode("test.derived", 1, &json!({ "index": index })).unwrap();
            entries_a.insert(format!("k{index:04}"), doc);
        }
        storage.cache_documents(ns_a, &entries_a).await.unwrap();

        let entries_b = BTreeMap::from([(
            "k0001".into(),
            Document::encode("test.derived", 1, &json!({ "index": 9999 })).unwrap(),
        )]);
        storage.cache_documents(ns_b, &entries_b).await.unwrap();

        // Corrupt an unselected row in ns_a to verify batched IN lookup never touches unselected keys.
        storage
            .connection
            .call(move |db| {
                db.execute(
                    "UPDATE derived_documents SET payload_json = 'not-json'
                     WHERE namespace = ?1 AND cache_key = ?2",
                    [ns_a, "k0504"],
                )?;
                Ok::<(), rusqlite::Error>(())
            })
            .await
            .unwrap();

        assert!(storage.cached_documents(ns_a, &[]).await.unwrap().is_empty());

        let single = storage
            .cached_documents(ns_a, &["k0001".into()])
            .await
            .unwrap();
        assert_eq!(single.len(), 1);
        assert_eq!(
            single["k0001"].payload(),
            &Some(json!({ "index": 1 }))
        );

        let mut query_keys: Vec<String> = (0..503).rev().map(|i| format!("k{i:04}")).collect();
        query_keys.push("missing-1".into());
        query_keys.push("k0001".into()); // duplicate across chunk boundary
        query_keys.push("missing-2".into());

        let loaded = storage.cached_documents(ns_a, &query_keys).await.unwrap();
        assert_eq!(loaded.len(), 503);
        assert!(!loaded.contains_key("missing-1"));
        assert!(!loaded.contains_key("missing-2"));
        assert!(!loaded.contains_key("k0503"));
        assert!(!loaded.contains_key("k0504"));
        assert_eq!(loaded["k0000"].payload(), &Some(json!({ "index": 0 })));
        assert_eq!(loaded["k0502"].payload(), &Some(json!({ "index": 502 })));

        let loaded_b = storage
            .cached_documents(ns_b, &["k0000".into(), "k0001".into()])
            .await
            .unwrap();
        assert_eq!(loaded_b.len(), 1);
        assert_eq!(loaded_b["k0001"].payload(), &Some(json!({ "index": 9999 })));
    }
}
