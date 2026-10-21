//! Rebuild the component-selected committed Writer history.
use crate::Result;
use crate::components::context::CommittedContext;
use crate::components::writing::client::WriterClient;
use crate::inference::types::ModelContent;
use crate::repository::Repository;
use crate::storage::Storage;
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
    selected: &[crate::components::context::TranscriptTurn],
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::context::TranscriptTurn;
    use crate::contracts::persistence::ArchivedTurn;
    #[test]
    fn committed_replay_strips_attempt_signatures_and_falls_back_to_archived_narrative() {
        let entry = |id: &str| TranscriptTurn {
            turn: ArchivedTurn {
                id: id.into(),
                session_id: "session".into(),
                parent_turn_id: None,
                request_id: "request".into(),
                turn_sequence: 1,
                user_input: "player".into(),
                end_time: "time".into(),
            },
            narrative: format!("archived {id}"),
        };
        let mut native = ModelContent::model_text("native first");
        native.parts[0]["thoughtSignature"] = "attempt-only".into();
        let history = committed_writer_history(
            &[entry("first"), entry("second")],
            std::collections::BTreeMap::from([("first".into(), native)]),
        );
        assert_eq!(history.len(), 4);
        assert_eq!(history[1], ModelContent::model_text("native first"));
        assert_eq!(history[3], ModelContent::model_text("archived second"));
        assert!(
            history[0].parts[0]["text"]
                .as_str()
                .unwrap()
                .contains("player")
        );
    }
}
