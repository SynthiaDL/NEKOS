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
#[path = "persistence_tests.rs"]
mod tests;
