//! Component-owned recognition request and provider-neutral wire contract.
use crate::{
    Result,
    inference::{
        LogicalContext,
        types::{CallOptions, ModelOutput, StructuredClient, StructuredRequest, execute_typed},
    },
};
use schemars::{JsonSchema, schema_for};
use serde::{Deserialize, Serialize};

pub async fn recognize_voice(
    client: &(impl StructuredClient + ?Sized),
    instructions: &str,
    question: &str,
    context: &LogicalContext,
) -> Result<ModelOutput<crate::components::voice::policy::Assessment>> {
    #[derive(Serialize, Deserialize, JsonSchema)]
    struct VoiceWire {
        voice_style: crate::components::voice::policy::Assessment,
    }
    let task = StructuredRequest {
        logical_context: Some(context.clone()),
        name: "voice_recognition".into(),
        instructions: instructions.into(),
        developer_instructions: question.into(),
        input: context.input.clone(),
        schema: serde_json::to_value(schema_for!(VoiceWire))?,
        options: CallOptions::default(),
    };
    let output = execute_typed::<VoiceWire>(client, task).await?;
    Ok(output.into_completion().map(|v| v.voice_style))
}
