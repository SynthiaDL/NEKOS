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
#[path = "client_tests.rs"]
mod tests;
