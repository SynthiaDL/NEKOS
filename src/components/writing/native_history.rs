//! Rebuild the component-selected committed Writer history.
use crate::Result;
use crate::components::context::StoryContext;
use nekos_inference::types::ModelContent;
use nekos_inference::types::StructuredClient;
use nekos_storage::Storage;
pub(crate) async fn load_committed_history<W: StructuredClient>(
    storage: &Storage,
    writer: &W,
    context: &StoryContext,
) -> Result<Vec<ModelContent>> {
    let selected = &context.transcript;
    let responses = super::persistence::writer_responses(
        storage,
        selected.iter().map(|entry| entry.turn.id.clone()).collect(),
        writer.model_name(),
    )
    .await?;
    Ok(committed_writer_history(selected, responses))
}

pub fn committed_user_message(user_input: &str, end_time: &str) -> ModelContent {
    ModelContent::user_text(format!(
        "## 已提交回合\n\n### 用户输入\n\n{user_input}\n\n### 回合结束时间\n\n{end_time}"
    ))
}

/// Strip attempt-scoped thought signatures from a writer response before persistence
/// or committed history replay.
pub(crate) fn committed_writer_response(response: ModelContent) -> ModelContent {
    response.without_thought_signatures()
}

fn push_committed_turn(
    history: &mut Vec<ModelContent>,
    user_input: &str,
    end_time: &str,
    narrative: &str,
    native_response: Option<ModelContent>,
) {
    history.push(committed_user_message(user_input, end_time));
    let response = native_response.map_or_else(
        || ModelContent::model_text(narrative),
        committed_writer_response,
    );
    // Thought signatures are scoped to draft/revision calls in the current attempt. Old
    // rows may still contain them, so strip defensively while rebuilding history/cache.
    history.push(response);
}

/// Append a newly committed turn onto an existing writer history prefix (such as the
/// pre-turn prefix captured from an unrevised draft) for physical lane reconciliation.
pub(crate) fn extend_committed_history(
    mut prefix: Vec<ModelContent>,
    user_input: &str,
    end_time: &str,
    writer_response: ModelContent,
) -> Vec<ModelContent> {
    prefix.reserve(2);
    prefix.push(committed_user_message(user_input, end_time));
    prefix.push(committed_writer_response(writer_response));
    prefix
}

/// Append a newly committed turn to cached committed writer history for `history_model`,
/// reusing the native `writer_response` only when produced by `history_model`.
pub(crate) fn append_committed_turn_for_model(
    history: &mut Vec<ModelContent>,
    history_model: &str,
    user_input: &str,
    end_time: &str,
    narrative: &str,
    writer_model: &str,
    writer_response: ModelContent,
) {
    push_committed_turn(
        history,
        user_input,
        end_time,
        narrative,
        (writer_model == history_model).then_some(writer_response),
    );
}

pub fn committed_writer_history(
    selected: &[crate::components::context::TranscriptTurn],
    mut responses: std::collections::BTreeMap<String, ModelContent>,
) -> Vec<ModelContent> {
    let mut history = Vec::with_capacity(selected.len() * 2);
    for entry in selected {
        push_committed_turn(
            &mut history,
            &entry.turn.user_input,
            &entry.turn.end_time,
            &entry.narrative,
            responses.remove(&entry.turn.id),
        );
    }
    history
}

#[cfg(test)]
#[path = "native_history_tests.rs"]
mod tests;
