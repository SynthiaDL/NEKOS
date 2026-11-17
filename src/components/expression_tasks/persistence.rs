//! Recomputable labels, isolated by recognition inputs and exact source text.
use super::policy::Label;
use crate::Result;
use nekos_contracts::persistence::Document;
use nekos_storage::Storage;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheEntry {
    pub source: String,
    pub labels: Vec<Label>,
}
pub async fn read(storage: &Storage, namespace: &str, turn: &str) -> Result<Option<CacheEntry>> {
    storage
        .cached_documents(namespace, &[turn.into()])
        .await?
        .remove(turn)
        .map(|d| d.decode(1).map_err(Into::into))
        .transpose()
}
pub async fn save(
    storage: &Storage,
    namespace: &str,
    turn: &str,
    entry: &CacheEntry,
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
