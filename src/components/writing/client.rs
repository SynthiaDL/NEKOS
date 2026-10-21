//! Writer adapter and generation contracts.
use super::types::{WriterResult, WriterResultWithOptions};
use crate::Result;
use crate::components::writing::TurnDraft;
use crate::inference::LogicalContext;
use crate::inference::Runtime;
use crate::inference::types::CallOptions;
use crate::inference::types::ModelContent;
use crate::inference::types::ModelOutput;
use crate::inference::types::StructuredRequest;
use schemars::schema_for;
use serde_json::Value;
use std::future::Future;
pub type WriterOutput<T> = ModelOutput<T, Option<ModelContent>>;
/// Explicit independent choices for a Writer call.
#[derive(Debug, Clone, Copy)]
pub struct WriterOptions {
    pub suggested_options_enabled: bool,
    pub thinking_enabled: bool,
}

pub trait WriterClient: Send + Sync {
    fn runtime(&self) -> Option<&crate::inference::Runtime> {
        None
    }
    fn write_context(
        &self,
        instructions: &str,
        context: &crate::inference::LogicalContext,
        options: WriterOptions,
    ) -> impl Future<Output = Result<WriterOutput<TurnDraft>>> + Send;

    fn model_name(&self) -> &str;
    fn backend_name(&self) -> &'static str {
        "gemini"
    }
}

struct ModelExecutor {
    runtime: Runtime,
    call_options: CallOptions,
}

pub struct WriterAdapter {
    core: ModelExecutor,
}
impl WriterAdapter {
    pub fn new(client: crate::inference::InferenceClient) -> Self {
        Self {
            core: ModelExecutor {
                runtime: client.into_runtime(),
                call_options: CallOptions::default(),
            },
        }
    }
    #[must_use]
    pub fn with_call_options(mut self, options: CallOptions) -> Self {
        self.core.call_options = options;
        self
    }
}
macro_rules! writer_adapter {
    ($t:ty) => {
        impl WriterClient for $t {
            fn model_name(&self) -> &str {
                self.core.runtime.backend().model()
            }
            fn backend_name(&self) -> &'static str {
                self.core.runtime.backend().name()
            }
            fn runtime(&self) -> Option<&Runtime> {
                Some(&self.core.runtime)
            }
            async fn write_context(
                &self,
                instructions: &str,
                context: &LogicalContext,
                options: WriterOptions,
            ) -> Result<WriterOutput<TurnDraft>> {
                self.writer(
                    instructions,
                    context,
                    options.suggested_options_enabled,
                    options.thinking_enabled,
                )
                .await
            }
        }
    };
}
writer_adapter!(WriterAdapter);
impl WriterAdapter {
    async fn writer(
        &self,
        instructions: &str,
        context: &LogicalContext,
        options: bool,
        thinking: bool,
    ) -> Result<WriterOutput<TurnDraft>> {
        let task = StructuredRequest {
            logical_context: None,
            name: "writer_result".into(),
            instructions: instructions.into(),
            developer_instructions: String::new(),
            input: context.input.clone(),
            schema: if options {
                serde_json::to_value(schema_for!(WriterResultWithOptions))?
            } else {
                serde_json::to_value(schema_for!(WriterResult))?
            },
            options: CallOptions {
                thinking_enabled: self.core.call_options.thinking_enabled.or(Some(thinking)),
                max_output_tokens: self.core.call_options.max_output_tokens,
                ..Default::default()
            },
        };
        let decoded = self
            .core
            .runtime
            .execute_typed::<Value>(task, context)
            .await?;
        let response = decoded.context;
        let value = decoded.value;
        let draft: TurnDraft = if options {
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
            context: response,
        })
    }
}
