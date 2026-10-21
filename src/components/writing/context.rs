//! Writer logical context and native response handling.
use super::client::WriterOutput;
use crate::{
    Result,
    components::context::{HistorySelection, TurnContext, context_cache_prefix, logical_authority},
    inference::{ContextKind, LogicalContext, types::ModelContent},
};
pub(crate) fn writer_response<T: serde::Serialize>(
    output: &mut WriterOutput<T>,
    preserve_revision_thought_signature: bool,
) -> Result<ModelContent> {
    let response = match output.context.take() {
        Some(response) => response,
        None => ModelContent::model_text(serde_json::to_string(&output.value)?),
    };
    Ok(if preserve_revision_thought_signature {
        response
    } else {
        response.without_thought_signatures()
    })
}

pub(crate) fn writer_context(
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
        let mut output = WriterOutput {
            value: serde_json::json!({"narrative":"visible"}),
            usage: Usage::ZERO,
            metrics: ModelMetrics::default(),
            context: Some(native.clone()),
        };
        assert_eq!(writer_response(&mut output, true).unwrap(), native);
        assert!(output.context.is_none());
        output.context = Some(native.clone());
        assert_eq!(
            writer_response(&mut output, false).unwrap(),
            native.without_thought_signatures()
        );
    }
}
