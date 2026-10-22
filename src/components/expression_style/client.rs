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

pub async fn recognize_expression_style(
    client: &(impl StructuredClient + ?Sized),
    instructions: &str,
    question: &str,
    context: &LogicalContext,
) -> Result<ModelOutput<crate::components::expression_style::policy::Assessment>> {
    #[derive(Serialize, Deserialize, JsonSchema)]
    struct ExpressionStyleWire {
        expression_style: crate::components::expression_style::policy::Assessment,
    }
    let task = StructuredRequest {
        logical_context: Some(context.clone()),
        name: "expression_style_recognition_v2".into(),
        instructions: instructions.into(),
        developer_instructions: question.into(),
        input: context.input.clone(),
        schema: serde_json::to_value(schema_for!(ExpressionStyleWire))?,
        options: CallOptions::default(),
    };
    let output = execute_typed::<ExpressionStyleWire>(client, task).await?;
    Ok(output.into_completion().map(|v| v.expression_style))
}
