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
pub trait VoiceClient: Send + Sync {
    fn runtime(&self) -> Option<&Runtime> {
        None
    }
    fn model_name(&self) -> &str;
    fn backend_name(&self) -> &'static str;
    fn recognize_voice<'a>(
        &'a self,
        instructions: &'a str,
        question: &'a str,
        context: &'a LogicalContext,
    ) -> RecognitionFuture<'a, crate::components::voice::policy::Assessment>;
}
pub struct VoiceAdapter {
    runtime: Runtime,
    call_options: CallOptions,
}
impl VoiceAdapter {
    pub fn new(client: crate::inference::InferenceClient, options: CallOptions) -> Self {
        Self {
            runtime: client.into_runtime(),
            call_options: options,
        }
    }
}
impl VoiceClient for VoiceAdapter {
    fn runtime(&self) -> Option<&Runtime> {
        Some(&self.runtime)
    }
    fn model_name(&self) -> &str {
        self.runtime.backend().model()
    }
    fn backend_name(&self) -> &'static str {
        self.runtime.backend().name()
    }
    fn recognize_voice<'a>(
        &'a self,
        instructions: &'a str,
        question: &'a str,
        context: &'a LogicalContext,
    ) -> RecognitionFuture<'a, crate::components::voice::policy::Assessment> {
        Box::pin(self.recognize_voice_output(instructions, question, context))
    }
}
impl VoiceAdapter {
    async fn recognize_voice_output(
        &self,
        instructions: &str,
        question: &str,
        context: &LogicalContext,
    ) -> Result<ModelOutput<crate::components::voice::policy::Assessment>> {
        #[derive(Serialize, Deserialize, JsonSchema)]
        struct VoiceWire {
            voice_style: crate::components::voice::policy::Assessment,
        }
        let task = StructuredRequest {
            logical_context: None,
            name: "voice_recognition".into(),
            instructions: instructions.into(),
            developer_instructions: question.into(),
            input: context.input.clone(),
            schema: serde_json::to_value(schema_for!(VoiceWire))?,
            options: self.call_options.clone(),
        };
        let output = self
            .runtime
            .execute_typed::<VoiceWire>(task, context)
            .await?;
        Ok(output.into_completion().map(|v| v.voice_style))
    }
}
