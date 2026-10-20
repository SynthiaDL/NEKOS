//! Rebuild the component-selected committed Writer history.
use crate::{
    Result, components::review::client::WriterClient, domain::turns::ContextDraft,
    inference::types::ModelContent, repository::Repository, storage::Storage,
};
pub(crate) struct WriterContext<'a, W> {
    pub(crate) storage: &'a Storage,
    pub(crate) writer: &'a W,
}
impl<W: WriterClient> WriterContext<'_, W> {
    pub(crate) async fn writer_history(
        &self,
        context: &ContextDraft,
        after: usize,
    ) -> Result<Vec<ModelContent>> {
        let mut history = Vec::with_capacity(
            context
                .transcript
                .len()
                .saturating_sub(after)
                .saturating_mul(2),
        );
        let selected = &context.transcript[after..];
        let mut responses = Repository::new(self.storage)
            .writer_responses(
                selected.iter().map(|entry| entry.turn.id.clone()).collect(),
                self.writer.model_name(),
            )
            .await?;
        for entry in &context.transcript[after..] {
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
        Ok(history)
    }
}
