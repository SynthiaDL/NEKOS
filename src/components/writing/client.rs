//! Writing request construction, wire decoding, and output validation boundary.
use crate::Result;
use crate::components::writing::{CheckedTurnDraft, TurnDraft};
use nekos_inference::LogicalContext;
use nekos_inference::types::CallOptions;
use nekos_inference::types::ModelContent;
use nekos_inference::types::ModelOutput;
use nekos_inference::types::StructuredClient;
use nekos_inference::types::StructuredRequest;
use schemars::{JsonSchema, schema_for};
use serde::{Deserialize, Serialize};
pub type WriterOutput<T> = ModelOutput<T, Option<ModelContent>>;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct WriterResult {
    narrative: String,
}

impl From<WriterResult> for TurnDraft {
    fn from(value: WriterResult) -> Self {
        Self::new(0, normalize_writer_text(value.narrative))
    }
}

fn normalize_writer_text(value: String) -> String {
    let value = if value.contains("\\r\\n") {
        value.replace("\\r\\n", "\n")
    } else {
        value
    };
    if value.contains("\\n") {
        value.replace("\\n", "\n")
    } else {
        value
    }
}

fn raw_stage_output(output: &WriterOutput<TurnDraft>) -> Result<ModelOutput<serde_json::Value>> {
    Ok(ModelOutput {
        value: serde_json::to_value(&output.value)?,
        usage: output.usage.clone(),
        metrics: output.metrics.clone(),
        input: output.input.clone(),
        context: (),
    })
}

/// Construct the `StructuredRequest` for a Writer call, shared by live turns and draft prewarm.
pub(crate) fn writer_request(
    instructions: &str,
    context: &LogicalContext,
) -> Result<StructuredRequest> {
    Ok(StructuredRequest {
        logical_context: Some(context.clone()),
        name: "writer_result".into(),
        instructions: instructions.into(),
        input: context.input.clone(),
        schema: serde_json::to_value(schema_for!(WriterResult))?,
        options: CallOptions::default(),
    })
}

/// Execute Writing's selected output contract and retain the native continuation receipt.
pub async fn write_context(
    client: &(impl StructuredClient + ?Sized),
    instructions: &str,
    context: &LogicalContext,
) -> Result<WriterOutput<TurnDraft>> {
    let task = writer_request(instructions, context)?;
    let decoded = nekos_inference::types::execute_typed::<WriterResult>(client, task).await?;
    let response = decoded.context;
    let draft: TurnDraft = decoded.value.into();
    // Preserve actual usage and native message parts (including same-attempt signatures).
    // The schema was checked before interpreting the business result.
    Ok(ModelOutput {
        value: draft,
        usage: decoded.usage,
        metrics: decoded.metrics,
        input: decoded.input,
        context: response,
    })
}

/// Execute Writing's selected output contract, record the raw stage output before semantic
/// validation, and return a checked draft with its native continuation receipt.
pub(super) async fn write_checked<F, Fut>(
    client: &(impl StructuredClient + ?Sized),
    instructions: &str,
    context: &LogicalContext,
    player_character: &str,
    record_stage: F,
) -> Result<WriterOutput<CheckedTurnDraft>>
where
    F: FnOnce(ModelOutput<serde_json::Value>) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let output = write_context(client, instructions, context).await?;
    record_stage(raw_stage_output(&output)?).await?;
    Ok(WriterOutput {
        value: output.value.check(player_character)?,
        usage: output.usage,
        metrics: output.metrics,
        input: output.input,
        context: output.context,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nekos_contracts::Usage;
    use nekos_inference::types::{CacheFuture, ConfiguredClient, ModelMetrics, NativeOutput};
    use serde_json::Value;

    struct Probe;
    impl StructuredClient for Probe {
        fn model_name(&self) -> &'static str {
            "probe"
        }
        fn backend_name(&self) -> &'static str {
            "probe"
        }
        fn complete(&self, _: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
            Box::pin(async { panic!("Writing must request native receipts") })
        }
        fn complete_native(
            &self,
            request: StructuredRequest,
        ) -> CacheFuture<'_, NativeOutput<Value>> {
            assert_eq!(request.options.reasoning_effort.as_deref(), Some("high"));
            assert_eq!(
                request.logical_context.as_ref().unwrap().input.text(),
                "input"
            );
            Box::pin(async {
                Ok(ModelOutput {
                    value: serde_json::json!({"narrative":"香草：你好。"}),
                    usage: Usage::ZERO,
                    metrics: ModelMetrics::default(),
                    input: None,
                    context: Some(ModelContent {
                        role: "model".into(),
                        parts: vec![
                            serde_json::json!({"text":"native","thoughtSignature":"receipt"}),
                        ],
                    }),
                })
            })
        }
    }
    #[tokio::test]
    async fn configured_options_apply_to_writer_calls_and_preserve_native_receipts() {
        let client = ConfiguredClient::new(
            Probe,
            CallOptions {
                reasoning_effort: Some("high".into()),
            },
        );
        let context = LogicalContext::snapshot("input".into(), None);
        let result = write_context(&client, "instructions", &context)
            .await
            .unwrap();
        assert_eq!(result.value.narrative, "香草：你好。");
        assert_eq!(
            result.context.unwrap().parts[0]["thoughtSignature"],
            "receipt"
        );
    }

    #[test]
    fn writer_schema_leaves_story_time_to_corrector() {
        let schema = serde_json::to_value(schemars::schema_for!(WriterResult)).unwrap();
        assert!(schema["properties"].get("elapsed_minutes").is_none());
        assert!(schema["properties"].get("options").is_none());
    }

    #[test]
    fn writer_keeps_owned_text_when_no_escaped_newlines_need_normalizing() {
        let narrative = String::from("香草：真实换行。\n巧克力：保留文字 \\r 与引号。");
        let narrative_buffer = narrative.as_ptr();
        let draft: TurnDraft = WriterResult { narrative }.into();
        assert_eq!(draft.narrative.as_ptr(), narrative_buffer);
    }

    #[test]
    fn writer_normalization_preserves_sequential_replacement_semantics() {
        for (text, expected) in [
            ("", ""),
            ("\\r\\n", "\n"),
            ("\\n", "\n"),
            ("\\r\\r\\n", "\\r\n"),
            ("\\\\r\\n", "\\\n"),
            ("\\r\n\\n", "\\r\n\n"),
            ("真实\n换行\r\n与\\n转义", "真实\n换行\r\n与\n转义"),
        ] {
            assert_eq!(normalize_writer_text(text.into()), expected);
        }
    }

    #[test]
    fn writer_decodes_double_escaped_line_breaks() {
        let draft: TurnDraft = WriterResult {
            narrative: "巧克力：第一句。\\n\\n香草：第二句。".into(),
        }
        .into();
        assert_eq!(draft.narrative, "巧克力：第一句。\n\n香草：第二句。");

        let draft: TurnDraft = WriterResult {
            narrative: "巧克力：第一句。\\r\\n香草：第二句。".into(),
        }
        .into();
        assert_eq!(draft.narrative, "巧克力：第一句。\n香草：第二句。");
    }

    struct FixedWriter {
        response: std::result::Result<Value, &'static str>,
    }
    impl StructuredClient for FixedWriter {
        fn model_name(&self) -> &'static str {
            "fixed"
        }
        fn backend_name(&self) -> &'static str {
            "fixed"
        }
        fn complete(&self, _: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
            Box::pin(async { unreachable!("Writing must request native receipts") })
        }
        fn complete_native(&self, _: StructuredRequest) -> CacheFuture<'_, NativeOutput<Value>> {
            let response = self.response.clone();
            Box::pin(async move {
                match response {
                    Ok(value) => Ok(ModelOutput {
                        value,
                        usage: Usage {
                            input_tokens: 42,
                            ..Usage::ZERO
                        },
                        metrics: ModelMetrics {
                            request_attempts: 1,
                            ..ModelMetrics::default()
                        },
                        input: Some("draft input".into()),
                        context: Some(ModelContent::model_text("native")),
                    }),
                    Err(msg) => Err(nekos_inference::Error::Incomplete(msg.into())),
                }
            })
        }
    }

    #[tokio::test]
    async fn write_checked_records_stage_before_rejecting_invalid_draft() {
        let client = FixedWriter {
            response: Ok(serde_json::json!({"narrative": "嘉祥：越界发言。"})),
        };
        let context = LogicalContext::snapshot("input".into(), None);
        let mut recorded = None;
        let err = write_checked(
            &client,
            "instructions",
            &context,
            "嘉祥",
            |raw| async {
                recorded = Some(raw);
                Ok(())
            },
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("嘉祥："));
        let raw = recorded.expect("stage must be recorded before validation failure");
        assert_eq!(raw.value["narrative"], "嘉祥：越界发言。");
        assert_eq!(raw.value["elapsed_minutes"], 0);
        assert_eq!(raw.usage.input_tokens, 42);
        assert_eq!(raw.input.as_deref(), Some("input"));
    }

    #[tokio::test]
    async fn write_checked_skips_stage_recording_when_client_fails() {
        let client = FixedWriter {
            response: Err("transport failed"),
        };
        let context = LogicalContext::snapshot("input".into(), None);
        let mut called = false;
        let err = write_checked(
            &client,
            "instructions",
            &context,
            "嘉祥",
            |_raw| async {
                called = true;
                Ok(())
            },
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("transport failed"));
        assert!(!called);
    }
}
