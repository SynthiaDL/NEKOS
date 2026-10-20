use crate::{Result, balance::Label, contracts::persistence::Document, storage::Storage};
use std::collections::BTreeMap;
impl Storage {
    pub async fn balance_labels(
        &self,
        version: &str,
        turn_ids: &[String],
    ) -> Result<BTreeMap<String, Vec<Label>>> {
        self.cached_documents(&format!("nekos.balance/{version}"), turn_ids)
            .await?
            .into_iter()
            .map(|(id, doc)| Ok((id, doc.decode(1)?)))
            .collect()
    }
    pub async fn save_balance_labels(
        &self,
        version: &str,
        labels: &BTreeMap<String, Vec<Label>>,
    ) -> Result<()> {
        let documents = labels
            .iter()
            .map(|(id, labels)| Ok((id.clone(), Document::encode("nekos.balance", 1, labels)?)))
            .collect::<Result<BTreeMap<_, _>>>()?;
        self.cache_documents(&format!("nekos.balance/{version}"), &documents)
            .await
    }
}
