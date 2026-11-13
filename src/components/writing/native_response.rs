//! Writer logical context and native response extraction.
use super::client::WriterOutput;
use crate::{
    Result,
    components::context::{HistorySelection, TurnContext, context_cache_prefix, logical_authority},
    inference::{ContextKind, LogicalContext, types::ModelContent},
};
pub(crate) fn extract_native_response<T: serde::Serialize>(
    mut output: WriterOutput<T>,
    preserve_revision_thought_signature: bool,
) -> Result<(WriterOutput<T>, ModelContent)> {
    let response = match output.context.take() {
        Some(response) => response,
        None => ModelContent::model_text(serde_json::to_string(&output.value)?),
    };
    let response = if preserve_revision_thought_signature {
        response
    } else {
        response.without_thought_signatures()
    };
    Ok((output, response))
}

pub(crate) fn writer_logical_context(
    scope: &TurnContext<'_>,
    history: &[ModelContent],
    input: &str,
) -> LogicalContext {
    LogicalContext {
        input_binding: crate::inference::InputBinding::Whole,
        authority: Some(logical_authority(
            scope.context,
            scope.attempt_id,
            scope.request_id,
            "writer",
            HistorySelection::Full,
        )),
        kind: ContextKind::History,
        fixed: vec![ModelContent::user_text(context_cache_prefix(scope.context))],
        history: history.to_vec(),
        input: input.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{contracts::Usage, inference::types::ModelMetrics};
    #[test]
    fn same_attempt_native_parts_follow_explicit_signature_policy() {
        let mut native = ModelContent::model_text("visible");
        native.parts.insert(
            0,
            serde_json::json!({"thought": true, "text": "reason", "thoughtSignature": "signed"}),
        );
        let output = WriterOutput {
            value: serde_json::json!({"narrative":"visible"}),
            usage: Usage::ZERO,
            metrics: ModelMetrics::default(),
            input: None,
            context: Some(native.clone()),
        };
        let (consumed, preserved) = extract_native_response(output, true).unwrap();
        assert_eq!(preserved, native);
        assert!(consumed.context.is_none());
        let replay = WriterOutput {
            context: Some(native.clone()),
            ..consumed
        };
        let (_, stripped) = extract_native_response(replay, false).unwrap();
        assert_eq!(stripped, native.without_thought_signatures());
    }
}
