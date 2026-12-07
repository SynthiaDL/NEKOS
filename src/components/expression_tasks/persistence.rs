//! Recomputable labels, isolated by recognition inputs and exact source text.
use super::policy::Label;
use crate::{
    Result,
    components::persistence::{Error as PersistenceError, Result as PersistenceResult},
};
use nekos_contracts::{persistence::Document, state::Unchecked};
use nekos_storage::Storage;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LabelWire {
    rule_id: String,
    actor: String,
    present: bool,
    evidence: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CacheEntryWire {
    source: String,
    labels: Vec<LabelWire>,
}

/// Marker proving an expression cache entry has passed storage boundary validation.
///
/// ```compile_fail
/// use nekos::components::expression_tasks::persistence::CacheEntryChecked;
/// let _ = CacheEntryChecked { _private: () };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheEntryChecked {
    _private: (),
}

/// Source-bound cached expression labels with typestate tracking boundary validation.
///
/// ```compile_fail
/// use nekos::components::expression_tasks::persistence::CheckedCacheEntry;
/// fn deserialize_checked(raw: &str) -> CheckedCacheEntry {
///     serde_json::from_str(raw).unwrap()
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheEntry<State = Unchecked> {
    source: String,
    labels: Vec<Label>,
    _state: State,
}

pub type CheckedCacheEntry = CacheEntry<CacheEntryChecked>;

impl Serialize for CacheEntry<CacheEntryChecked> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("CacheEntry", 2)?;
        state.serialize_field("source", &self.source)?;
        state.serialize_field("labels", &self.labels)?;
        state.end()
    }
}

impl CacheEntry {
    pub fn new(source: String, labels: Vec<Label>) -> Self {
        Self {
            source,
            labels,
            _state: Unchecked,
        }
    }

    pub fn check(self) -> PersistenceResult<CheckedCacheEntry> {
        if self.source.trim().is_empty() {
            return Err(PersistenceError::InvalidStoredDocument(
                "expression cache entry requires a non-empty source fingerprint".into(),
            ));
        }
        let mut seen = BTreeSet::new();
        for label in &self.labels {
            if !seen.insert((label.rule_id(), label.actor())) {
                return Err(PersistenceError::InvalidStoredDocument(format!(
                    "duplicate expression cache label for ({}, {})",
                    label.rule_id(),
                    label.actor()
                )));
            }
        }
        Ok(CacheEntry {
            source: self.source,
            labels: self.labels,
            _state: CacheEntryChecked { _private: () },
        })
    }
}

impl CacheEntry<CacheEntryChecked> {
    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn labels(&self) -> &[Label] {
        &self.labels
    }

    pub fn into_labels(self) -> Vec<Label> {
        self.labels
    }
}

fn decode_entry(document: &Document) -> PersistenceResult<CheckedCacheEntry> {
    let wire: CacheEntryWire = document.decode(1)?;
    let mut labels = Vec::with_capacity(wire.labels.len());
    for raw in wire.labels {
        let label = Label::checked(raw.rule_id, raw.actor, raw.present, raw.evidence)
            .map_err(|err| PersistenceError::InvalidStoredDocument(err.to_string()))?;
        labels.push(label);
    }
    CacheEntry::new(wire.source, labels).check()
}

pub async fn read(
    storage: &Storage,
    namespace: &str,
    turn: &str,
) -> Result<Option<CheckedCacheEntry>> {
    storage
        .cached_documents(namespace, &[turn.into()])
        .await?
        .remove(turn)
        .map(|d| decode_entry(&d).map_err(Into::into))
        .transpose()
}

pub async fn read_many(
    storage: &Storage,
    namespace: &str,
    turns: &[String],
) -> Result<BTreeMap<String, CheckedCacheEntry>> {
    if turns.is_empty() {
        return Ok(BTreeMap::new());
    }
    let raw = storage.cached_documents(namespace, turns).await?;
    let mut entries = BTreeMap::new();
    for (turn_id, document) in raw {
        entries.insert(turn_id, decode_entry(&document)?);
    }
    Ok(entries)
}

pub async fn save(
    storage: &Storage,
    namespace: &str,
    turn: &str,
    entry: &CheckedCacheEntry,
) -> Result<()> {
    storage
        .cache_documents(
            namespace,
            &[(
                turn.into(),
                Document::encode("nekos.expression-tasks", 1, entry)?,
            )]
            .into_iter()
            .collect(),
        )
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    async fn write_raw_cache(storage: &Storage, namespace: &str, turn: &str, payload: serde_json::Value) {
        storage
            .cache_documents(
                namespace,
                &[(
                    turn.into(),
                    Document::encode("nekos.expression-tasks", 1, &payload).unwrap(),
                )]
                .into_iter()
                .collect(),
            )
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn cache_readback_roundtrips_valid_entries_and_rejects_corrupted_rows() {
        let storage = Storage::open_in_memory().await.unwrap();
        let ns = "nekos.expression-tasks/v1/test";

        let valid = CacheEntry::new(
            "source-fp".into(),
            vec![
                Label::checked("rule-1".into(), "红豆".into(), true, "台词".into()).unwrap(),
                Label::checked("rule-1".into(), "香草".into(), false, String::new()).unwrap(),
            ],
        )
        .check()
        .unwrap();
        save(&storage, ns, "turn-ok", &valid).await.unwrap();
        let loaded = read(&storage, ns, "turn-ok").await.unwrap().unwrap();
        assert_eq!(loaded, valid);

        let corrupted_cases = [
            (
                "unknown-entry-field",
                json!({"source": "s", "labels": [], "extra": true}),
            ),
            (
                "unknown-label-field",
                json!({"source": "s", "labels": [{"rule_id": "r", "actor": "红豆", "present": false, "evidence": "", "extra": 1}]}),
            ),
            ("empty-source", json!({"source": "   ", "labels": []})),
            (
                "empty-rule-id",
                json!({"source": "s", "labels": [{"rule_id": " ", "actor": "红豆", "present": false, "evidence": ""}]}),
            ),
            (
                "empty-actor",
                json!({"source": "s", "labels": [{"rule_id": "r", "actor": "", "present": false, "evidence": ""}]}),
            ),
            (
                "present-without-evidence",
                json!({"source": "s", "labels": [{"rule_id": "r", "actor": "红豆", "present": true, "evidence": "  "}]}),
            ),
            (
                "absent-with-evidence",
                json!({"source": "s", "labels": [{"rule_id": "r", "actor": "红豆", "present": false, "evidence": "台词"}]}),
            ),
            (
                "duplicate-rule-actor",
                json!({"source": "s", "labels": [
                    {"rule_id": "r", "actor": "红豆", "present": true, "evidence": "台词"},
                    {"rule_id": "r", "actor": "红豆", "present": false, "evidence": ""}
                ]}),
            ),
        ];

        for (name, payload) in corrupted_cases {
            write_raw_cache(&storage, ns, name, payload).await;
            assert!(
                read(&storage, ns, name).await.is_err(),
                "corrupted cache case `{name}` must be rejected"
            );
        }

        let valid_2 = CacheEntry::new(
            "source-fp-2".into(),
            vec![Label::checked("rule-1".into(), "香草".into(), false, String::new()).unwrap()],
        )
        .check()
        .unwrap();
        save(&storage, ns, "turn-ok-2", &valid_2).await.unwrap();
        let batch = read_many(
            &storage,
            ns,
            &[
                "turn-ok".into(),
                "turn-missing".into(),
                "turn-ok-2".into(),
            ],
        )
        .await
        .unwrap();
        assert_eq!(batch.len(), 2);
        assert_eq!(batch["turn-ok"], valid);
        assert_eq!(batch["turn-ok-2"], valid_2);
        assert!(
            read_many(&storage, ns, &["turn-ok".into(), "empty-source".into()])
                .await
                .is_err()
        );
    }
}
