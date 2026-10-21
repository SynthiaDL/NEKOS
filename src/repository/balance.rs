use crate::components::balance::policy::Label;
use crate::contracts::persistence::Document;
use crate::repository::Result;
use std::collections::BTreeMap;
impl super::Repository<'_> {
    pub async fn balance_labels(
        &self,
        version: &str,
        turn_ids: &[String],
    ) -> Result<BTreeMap<String, Vec<Label>>> {
        self.storage
            .cached_documents(&format!("nekos.balance/{version}"), turn_ids)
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
        self.storage
            .cache_documents(&format!("nekos.balance/{version}"), &documents)
            .await
            .map_err(Into::into)
    }
}
