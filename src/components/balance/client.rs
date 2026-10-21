//! Independent recognition client and provider-neutral wire contract.
use crate::{
    Result,
    inference::{
        LogicalContext, Runtime,
        types::{CallOptions, ModelOutput, StructuredRequest},
    },
};
use schemars::{JsonSchema, schema_for};
use serde::{Deserialize, Serialize};
use std::future::Future;
pub type RecognitionFuture<'a, T> =
    std::pin::Pin<Box<dyn Future<Output = Result<ModelOutput<T>>> + Send + 'a>>;
pub trait BalanceClient: Send + Sync {
    fn runtime(&self) -> Option<&Runtime> {
        None
    }
    fn model_name(&self) -> &str;
    fn backend_name(&self) -> &'static str;
    fn recognize_balance<'a>(
        &'a self,
        instructions: &'a str,
        question: &'a str,
        context: &'a LogicalContext,
    ) -> RecognitionFuture<'a, crate::components::balance::policy::Recognition>;
}
pub struct BalanceAdapter {
    runtime: Runtime,
    call_options: CallOptions,
}
impl BalanceAdapter {
    pub fn new(client: crate::inference::InferenceClient, options: CallOptions) -> Self {
        Self {
            runtime: client.into_runtime(),
            call_options: options,
        }
    }
}
impl BalanceClient for BalanceAdapter {
    fn runtime(&self) -> Option<&Runtime> {
        Some(&self.runtime)
    }
    fn model_name(&self) -> &str {
        self.runtime.backend().model()
    }
    fn backend_name(&self) -> &'static str {
        self.runtime.backend().name()
    }
    fn recognize_balance<'a>(
        &'a self,
        instructions: &'a str,
        question: &'a str,
        context: &'a LogicalContext,
    ) -> RecognitionFuture<'a, crate::components::balance::policy::Recognition> {
        Box::pin(self.recognize_balance_output(instructions, question, context))
    }
}
impl BalanceAdapter {
    async fn recognize_balance_output(
        &self,
        instructions: &str,
        question: &str,
        context: &LogicalContext,
    ) -> Result<ModelOutput<crate::components::balance::policy::Recognition>> {
        #[derive(Serialize, Deserialize, JsonSchema)]
        struct RecognitionWire {
            balance: crate::components::balance::policy::Recognition,
        }
        let question = format!(
            "{question}\nException: Runtime speech recognition data lists its own speech blocks, including ones outside the canonical turn ids above. Label every supplied item only for balance; do not use them to expand any other check."
        );
        let task = StructuredRequest {
            logical_context: None,
            name: context
                .authority
                .as_ref()
                .map_or("balance_recognition", |a| &a.lane)
                .into(),
            instructions: instructions.into(),
            developer_instructions: question,
            input: context.input.clone(),
            schema: serde_json::to_value(schema_for!(RecognitionWire))?,
            options: self.call_options.clone(),
        };
        let output = self
            .runtime
            .execute_typed::<RecognitionWire>(task, context)
            .await?;
        Ok(output.into_completion().map(|v| v.balance))
    }
}
