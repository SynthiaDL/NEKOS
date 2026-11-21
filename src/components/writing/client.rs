//! Writing request construction and generation contracts.
use super::types::WriterResult;
use crate::Result;
use crate::components::writing::TurnDraft;
use nekos_inference::LogicalContext;
use nekos_inference::types::CallOptions;
use nekos_inference::types::ModelContent;
use nekos_inference::types::ModelOutput;
use nekos_inference::types::StructuredClient;
use nekos_inference::types::StructuredRequest;
use schemars::schema_for;
pub type WriterOutput<T> = ModelOutput<T, Option<ModelContent>>;
/// Explicit independent choices for a Writer call.
#[derive(Debug, Clone, Copy)]
pub struct WriterOptions {
    pub thinking_enabled: bool,
}

/// Construct the `StructuredRequest` for a Writer call, shared by live turns and draft prewarm.
pub(crate) fn writer_request(
    client: &(impl StructuredClient + ?Sized),
    instructions: &str,
    context: &LogicalContext,
    options: WriterOptions,
) -> Result<StructuredRequest> {
    Ok(StructuredRequest {
        logical_context: Some(context.clone()),
        name: "writer_result".into(),
        instructions: instructions.into(),
        input: context.input.clone(),
        schema: serde_json::to_value(schema_for!(WriterResult))?,
        options: CallOptions {
            thinking_enabled: client
                .effective_options(CallOptions::default())
                .thinking_enabled
                .or(Some(options.thinking_enabled)),
            ..Default::default()
        },
    })
}

/// Execute Writing's selected output contract and retain the native continuation receipt.
pub async fn write_context(
    client: &(impl StructuredClient + ?Sized),
    instructions: &str,
    context: &LogicalContext,
    options: WriterOptions,
) -> Result<WriterOutput<TurnDraft>> {
    let task = writer_request(client, instructions, context, options)?;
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
