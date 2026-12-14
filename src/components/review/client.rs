//! Review request construction and wire decoding; provider transports remain business neutral.
use crate::{
    Result,
    components::review::types::{
        CheckedAuditResult, CheckedContinuityAuditResult, CheckedVerificationResult,
    },
};
use nekos_inference::{
    LogicalContext,
    types::{CallOptions, ModelOutput, StructuredClient, StructuredRequest},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub type ReviewOutput<T> = ModelOutput<T>;
/// Business task, independent of tracing lanes and provider selection.
#[derive(strum::VariantArray, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditTask {
    General,
    Continuity,
    Character,
}
/// Build the task's business contract independently of the inference provider.
pub fn audit_schema(task: AuditTask) -> Result<Value> {
    super::protocol::audit_schema(task)
}
/// Interpret an audit payload after the complete request schema has been checked.
/// Wire DTOs accept metadata and tool extensions that their request schema permits.
pub fn decode_audit(task: AuditTask, value: Value) -> Result<CheckedAuditResult> {
    super::protocol::decode_audit(task, value)
}
/// Interpret a verification payload through the shared audit wire boundary.
pub fn decode_verification(value: Value) -> Result<CheckedVerificationResult> {
    super::protocol::decode_verification(value)
}
/// Execute an explicit audit task using its provider-independent wire contract.
pub async fn audit_task(
    client: &(impl StructuredClient + ?Sized),
    task_kind: AuditTask,
    instructions: &str,
    context: &LogicalContext,
) -> Result<ReviewOutput<CheckedAuditResult>> {
    let lane = context
        .authority
        .as_ref()
        .map_or("audit:generic", |a| a.lane.as_str());
    let schema = audit_schema(task_kind)?;
    let task = StructuredRequest {
        logical_context: Some(context.clone()),
        name: lane.into(),
        instructions: instructions.into(),
        input: context.input.clone(),
        schema,
        options: CallOptions::default(),
    };
    let out = nekos_inference::types::execute_typed::<Value>(client, task)
        .await?
        .into_completion();
    out.try_map(|value| decode_audit(task_kind, value))
}
/// Execute a continuity audit task whose checked output guarantees `elapsed_minutes`.
pub(crate) async fn continuity_audit_task(
    client: &(impl StructuredClient + ?Sized),
    instructions: &str,
    context: &LogicalContext,
) -> Result<ReviewOutput<CheckedContinuityAuditResult>> {
    let lane = context
        .authority
        .as_ref()
        .map_or("audit:continuity", |a| a.lane.as_str());
    let schema = audit_schema(AuditTask::Continuity)?;
    let task = StructuredRequest {
        logical_context: Some(context.clone()),
        name: lane.into(),
        instructions: instructions.into(),
        input: context.input.clone(),
        schema,
        options: CallOptions::default(),
    };
    let out = nekos_inference::types::execute_typed::<Value>(client, task)
        .await?
        .into_completion();
    out.try_map(super::protocol::decode_continuity_audit)
}
/// Execute verification independently of audit configuration.
/// Shares `AuditWire` on the wire (`passed = !requires_revision`) so verification
/// can reuse the same output-schema prefix cache as `AuditWire` audits.
pub async fn verify_context(
    client: &(impl StructuredClient + ?Sized),
    instructions: &str,
    context: &LogicalContext,
) -> Result<ReviewOutput<CheckedVerificationResult>> {
    let schema = super::protocol::verification_schema()?;
    let task = StructuredRequest {
        logical_context: Some(context.clone()),
        name: "verification".into(),
        instructions: instructions.into(),
        input: context.input.clone(),
        schema,
        options: CallOptions::default(),
    };
    let out = nekos_inference::types::execute_typed::<Value>(client, task)
        .await?
        .into_completion();
    out.try_map(decode_verification)
}

#[cfg(test)]
#[path = "client_wire_contract_tests.rs"]
mod wire_contract_tests;

#[cfg(test)]
#[path = "client_task_contract_tests.rs"]
mod task_contract_tests;
