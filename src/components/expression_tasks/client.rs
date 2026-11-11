//! One protocol for configured task instances; the model only classifies.
use super::policy::Recognition;
use crate::{
    Result,
    inference::{
        LogicalContext,
        types::{CallOptions, ModelOutput, StructuredClient, StructuredRequest, execute_typed},
    },
};
pub async fn recognize(
    client: &dyn StructuredClient,
    instructions: &str,
    question: &str,
    context: LogicalContext,
) -> Result<ModelOutput<Recognition>> {
    let request = StructuredRequest {
        name: "expression_task_recognition_v1".into(),
        instructions: instructions.into(),
        developer_instructions: question.into(),
        input: context.input.clone(),
        logical_context: Some(context),
        schema: serde_json::to_value(schemars::schema_for!(Recognition))?,
        options: CallOptions::default(),
    };
    Ok(execute_typed::<Recognition>(client, request)
        .await?
        .into_completion())
}
