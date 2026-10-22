//! Recomputable recognition labels belong to `ExpressionFrequency` and remain outside gameplay commits.
// Keep the persisted namespace stable so renaming the component retains existing labels.
use crate::components::expression_frequency::policy::Label;
use crate::components::persistence::Result;
use crate::contracts::persistence::Document;
use crate::storage::Storage;
use std::collections::BTreeMap;

pub async fn expression_frequency_labels(
    storage: &Storage,
    version: &str,
    turn_ids: &[String],
) -> Result<BTreeMap<String, Vec<Label>>> {
    storage
        .cached_documents(&format!("nekos.balance/{version}"), turn_ids)
        .await?
        .into_iter()
        .map(|(id, doc)| Ok((id, doc.decode(1)?)))
        .collect()
}

pub async fn save_expression_frequency_labels(
    storage: &Storage,
    version: &str,
    labels: &BTreeMap<String, Vec<Label>>,
) -> Result<()> {
    let documents = labels
        .iter()
        .map(|(id, labels)| Ok((id.clone(), Document::encode("nekos.balance", 1, labels)?)))
        .collect::<Result<BTreeMap<_, _>>>()?;
    storage
        .cache_documents(&format!("nekos.balance/{version}"), &documents)
        .await
        .map_err(Into::into)
}
