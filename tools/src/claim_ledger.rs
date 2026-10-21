//! Explicit audit-schema experiment, kept outside the production review adapter.
use nekos::{
    Result,
    components::review::{
        client::{AuditFormat, CorrectorOutput},
        requests::AuditRequest,
        types::AuditResult,
    },
    inference::types::{CallOptions, StructuredClient, StructuredRequest},
};
use serde_json::Value;

/// Per-turn structure: the audit must commit to literal readings of explicit claims before
/// its verdict. Extra wire field; decoding still reads only the verdict and review.
const CLAIM_LEDGER_DESCRIPTION: &str = "在给出结论前先填写。逐条列出候选中与本专项相关、由旁白或动作描写确立，或被场景实际当作事实继续使用的明确陈述：数量与计数、先后顺序、位置与起点、完成或到期状态、谁提出与谁答应、谁知道什么。每条给出候选原文短句（quote）；basis 给出与它相关的依据原文：历史或已结算状态中的对应内容（附轮次），以及候选本身中与它涉及同一对象、数量、人物或时间的其他陈述，没有则写“无”；literal 按字面判断该陈述与所有这些依据的关系：consistent 表示字面一致；conflict 表示与历史或候选内其他陈述字面矛盾；no_basis 表示候选必需的前提在历史中没有依据。basis 只摘原文，不写“可理解为”“未声称”之类的解释。没有相关陈述时返回空数组。";

pub async fn audit(
    client: &(impl StructuredClient + ?Sized),
    format: AuditFormat,
    input: &AuditRequest,
) -> Result<CorrectorOutput<AuditResult>> {
    let mut schema = format.audit_schema(input.task)?;
    schema["properties"]["claims"] = serde_json::json!({
        "type": "array",
        "description": CLAIM_LEDGER_DESCRIPTION,
        "items": {"type": "object", "properties": {
            "quote": {"type": "string"},
            "basis": {"type": "string"},
            "literal": {"type": "string", "enum": ["consistent", "conflict", "no_basis"]}
        }, "required": ["quote", "basis", "literal"]}
    });
    schema["required"]
        .as_array_mut()
        .expect("audit required fields")
        .insert(0, "claims".into());
    let lane = input
        .context
        .authority
        .as_ref()
        .map_or("audit:generic", |a| a.lane.as_str());
    let request = StructuredRequest {
        logical_context: Some(input.context.clone()),
        name: lane.into(),
        instructions: input.instructions.clone(),
        developer_instructions: input.question.clone(),
        input: input.context.input.clone(),
        schema,
        options: CallOptions::default(),
    };
    let output = nekos::inference::types::execute_typed::<Value>(client, request)
        .await?
        .into_completion();
    tracing::info!(lane, claims = %output.value["claims"], "audit claim ledger");
    output.try_map(|value| format.decode_audit(value))
}
