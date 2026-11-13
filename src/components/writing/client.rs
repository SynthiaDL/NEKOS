//! Writing request construction and generation contracts.
use super::types::{WriterResult, WriterResultWithOptions};
use crate::Result;
use crate::components::writing::TurnDraft;
use crate::inference::LogicalContext;
use crate::inference::types::CallOptions;
use crate::inference::types::ModelContent;
use crate::inference::types::ModelOutput;
use crate::inference::types::StructuredClient;
use crate::inference::types::StructuredRequest;
use schemars::schema_for;
use serde_json::Value;
pub type WriterOutput<T> = ModelOutput<T, Option<ModelContent>>;
/// Explicit independent choices for a Writer call.
#[derive(Debug, Clone, Copy)]
pub struct WriterOptions {
    pub suggested_options_enabled: bool,
    pub thinking_enabled: bool,
}

/// Execute Writing's selected output contract and retain the native continuation receipt.
pub async fn write_context(
    client: &(impl StructuredClient + ?Sized),
    instructions: &str,
    context: &LogicalContext,
    options: WriterOptions,
) -> Result<WriterOutput<TurnDraft>> {
    let task = StructuredRequest {
        logical_context: Some(context.clone()),
        name: "writer_result".into(),
        instructions: instructions.into(),
        developer_instructions: String::new(),
        input: context.input.clone(),
        schema: if options.suggested_options_enabled {
            serde_json::to_value(schema_for!(WriterResultWithOptions))?
        } else {
            serde_json::to_value(schema_for!(WriterResult))?
        },
        options: CallOptions {
            thinking_enabled: client
                .effective_options(CallOptions::default())
                .thinking_enabled
                .or(Some(options.thinking_enabled)),
            ..Default::default()
        },
    };
    let decoded = crate::inference::types::execute_typed::<Value>(client, task).await?;
    let response = decoded.context;
    let value = decoded.value;
    let draft: TurnDraft = if options.suggested_options_enabled {
        serde_json::from_value::<WriterResultWithOptions>(value)?.into()
    } else {
        serde_json::from_value::<WriterResult>(value)?.into()
    };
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::Usage;
    use crate::inference::types::{CacheFuture, ConfiguredClient, ModelMetrics, NativeOutput};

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
            assert_eq!(request.options.thinking_enabled, Some(false));
            assert_eq!(request.options.max_output_tokens, Some(123));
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
    async fn configured_options_override_writer_thinking_and_preserve_native_receipts() {
        let client = ConfiguredClient::new(
            Probe,
            CallOptions {
                thinking_enabled: Some(false),
                max_output_tokens: Some(123),
                ..Default::default()
            },
        );
        let context = LogicalContext::snapshot("input".into(), None);
        let result = write_context(
            &client,
            "instructions",
            &context,
            WriterOptions {
                suggested_options_enabled: false,
                thinking_enabled: true,
            },
        )
        .await
        .unwrap();
        assert_eq!(result.value.narrative, "香草：你好。");
        assert_eq!(
            result.context.unwrap().parts[0]["thoughtSignature"],
            "receipt"
        );
    }
}
