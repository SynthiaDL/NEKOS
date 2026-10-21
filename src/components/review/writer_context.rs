//! Rebuild the component-selected committed Writer history.
use crate::{
    Result, components::review::client::WriterClient, domain::turns::CommittedContext,
    inference::types::ModelContent, repository::Repository, storage::Storage,
};
pub(crate) struct WriterContext<'a, W> {
    pub(crate) storage: &'a Storage,
    pub(crate) writer: &'a W,
}
impl<W: WriterClient> WriterContext<'_, W> {
    pub(crate) async fn load_committed_history(
        &self,
        context: &CommittedContext,
        start_index: usize,
    ) -> Result<Vec<ModelContent>> {
        let selected = &context.transcript[start_index..];
        let responses = Repository::new(self.storage)
            .writer_responses(
                selected.iter().map(|entry| entry.turn.id.clone()).collect(),
                self.writer.model_name(),
            )
            .await?;
        Ok(committed_writer_history(selected, responses))
    }
}

pub fn committed_writer_history(
    selected: &[crate::domain::turns::TranscriptTurn],
    mut responses: std::collections::BTreeMap<String, ModelContent>,
) -> Vec<ModelContent> {
    let mut history = Vec::with_capacity(selected.len() * 2);
    for entry in selected {
        history.push(ModelContent::user_text(format!(
            "## 已提交回合\n\n### 用户输入\n\n{}\n\n### 回合结束时间\n\n{}",
            entry.turn.user_input, entry.turn.end_time
        )));
        let response = responses
            .remove(&entry.turn.id)
            .unwrap_or_else(|| ModelContent::model_text(entry.narrative.clone()));
        // Thought signatures are scoped to draft/revision calls in the current attempt. Old
        // rows may still contain them, so strip defensively while rebuilding history/cache.
        history.push(response.without_thought_signatures());
    }
    history
}
