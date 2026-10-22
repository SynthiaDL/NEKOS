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

pub async fn recognize_expression_frequency(
    client: &(impl StructuredClient + ?Sized),
    instructions: &str,
    question: &str,
    context: &LogicalContext,
) -> Result<ModelOutput<crate::components::expression_frequency::policy::Recognition>> {
    #[derive(Serialize, Deserialize, JsonSchema)]
    struct RecognitionWire {
        expression_frequency: crate::components::expression_frequency::policy::Recognition,
    }
    let question = format!(
        "{question}\nException: Runtime speech recognition data lists its own speech blocks, including ones outside the canonical turn ids above. Label every supplied item only for expression_frequency; do not use them to expand any other check."
    );
    let task = StructuredRequest {
        logical_context: Some(context.clone()),
        name: context
            .authority
            .as_ref()
            .map_or("expression_frequency_recognition", |a| &a.lane)
            .into(),
        instructions: instructions.into(),
        developer_instructions: question,
        input: context.input.clone(),
        schema: serde_json::to_value(schema_for!(RecognitionWire))?,
        options: CallOptions::default(),
    };
    let output = execute_typed::<RecognitionWire>(client, task).await?;
    Ok(output.into_completion().map(|v| v.expression_frequency))
}
