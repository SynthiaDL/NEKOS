//! Proposal review feedback is planning metadata, never a rollback of world facts.
use crate::{Error, Result, drama::InterventionState, drama_events::HookStatus};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RejectionScope {
    CurrentProposal,
    FuturePlan,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProposalRejection {
    pub proposal_ref: String,
    pub scope: RejectionScope,
    pub faulty_premise: String,
    pub basis: String,
    pub future_impact: Option<String>,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProposalKind {
    Opening,
    Setup,
    Payoff,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Proposal {
    pub reference: String,
    pub kind: ProposalKind,
    pub owner_id: String,
    pub content: Value,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RejectionRecord {
    pub turn: usize,
    pub source: String,
    pub rejection: ProposalRejection,
    pub original: Proposal,
}

pub const INSTRUCTIONS: &str = "\n提案否决反馈：proposal_catalog 提供本轮可引用的 opening/setup/payoff；它们不是既定事实。仅在当前专项职责内，发现错误源于提案本身时填写 proposal_rejections，否则返回空数组。每条须引用 reference，说明 faulty_premise 和 basis；不得把 Writer 自行添加的错误、未使用提案、软性风格建议或戏剧效果欠佳归罪于提案。current_proposal 只拒绝本次演出；future_plan 仅在错误前提会持续破坏关联计划时使用，future_impact 必须解释持续影响。错误 payoff 不自动废弃有效伏笔。保留既定事实及相容内容，不要求回滚已提交历史。任何新否决都必须返回需要返修（requires_revision=true 或 passed=false）；终验仅可就原修复范围内尚未消除的问题或返修新引入的实质错误追加否决，不重新扩大审查范围。已列入 proposal_rejections 的错误前提不得再次作为事实或执行依据。";

pub fn catalog(state: &InterventionState, turn: usize) -> Vec<Proposal> {
    let mut out = Vec::new();
    for d in state.directions() {
        if let Some(opening) = d.brief().get("opening").filter(|v| !v.is_null()) {
            out.push(Proposal {
                reference: format!("opening:{}:turn-{turn}", d.episode.id),
                kind: ProposalKind::Opening,
                owner_id: d.episode.id.clone(),
                content: opening.clone(),
            });
        }
    }
    for h in &state.creative.hooks {
        if h.status == HookStatus::Proposed
            && h.created_turn == turn
            && !state.creative.hook_plan_blocked(&h.id)
        {
            out.push(Proposal {
                reference: format!("setup:{}:turn-{turn}", h.id),
                kind: ProposalKind::Setup,
                owner_id: h.id.clone(),
                content: json!(h.proposal),
            });
        }
    }
    if let Some(id) = &state.creative.selected_payoff
        && let Some(opening) = &state.creative.payoff_opening
    {
        out.push(Proposal {
            reference: format!("payoff:{id}:turn-{turn}"),
            kind: ProposalKind::Payoff,
            owner_id: id.clone(),
            content: json!(opening),
        });
    }
    out
}

pub fn validate(
    rejections: &[ProposalRejection],
    proposals: &[Proposal],
    needs_revision: bool,
) -> Result<()> {
    if !rejections.is_empty() && !needs_revision {
        return Err(Error::InvalidModelOutput(
            "proposal rejection requires a revision verdict".into(),
        ));
    }
    for r in rejections {
        if !proposals.iter().any(|p| p.reference == r.proposal_ref)
            || r.faulty_premise.trim().is_empty()
            || r.basis.trim().is_empty()
            || (r.scope == RejectionScope::FuturePlan
                && r.future_impact.as_ref().is_none_or(|s| s.trim().is_empty()))
            || (r.scope == RejectionScope::CurrentProposal && r.future_impact.is_some())
        {
            return Err(Error::InvalidModelOutput(
                "invalid proposal rejection reference, grounds or scope".into(),
            ));
        }
    }
    Ok(())
}

/// Aggregate by proposal, premise and scope; preserve distinct grounds and reviewers.
pub fn merge(
    records: &mut Vec<RejectionRecord>,
    proposals: &[Proposal],
    rejections: &[ProposalRejection],
    source: &str,
    turn: usize,
) -> Result<()> {
    validate(rejections, proposals, true)?;
    for r in rejections {
        if let Some(old) = records.iter_mut().find(|old| {
            old.turn == turn
                && old.rejection.proposal_ref == r.proposal_ref
                && old.rejection.scope == r.scope
                && old.rejection.faulty_premise == r.faulty_premise
        }) {
            if !old.rejection.basis.contains(&r.basis) {
                old.rejection.basis.push('\n');
                old.rejection.basis.push_str(&r.basis);
            }
            if let Some(impact) = &r.future_impact
                && let Some(old_impact) = &mut old.rejection.future_impact
                && !old_impact.contains(impact)
            {
                old_impact.push('\n');
                old_impact.push_str(impact);
            }
            if !old.source.split(',').any(|s| s == source) {
                old.source.push(',');
                old.source.push_str(source);
            }
        } else {
            records.push(RejectionRecord {
                turn,
                source: source.into(),
                rejection: r.clone(),
                original: proposals
                    .iter()
                    .find(|p| p.reference == r.proposal_ref)
                    .unwrap()
                    .clone(),
            });
        }
    }
    Ok(())
}

impl crate::drama_events::CreativeState {
    pub fn hook_plan_blocked(&self, id: &str) -> bool {
        self.proposal_rejections.iter().any(|r| {
            r.original.owner_id == id
                && r.original.kind != ProposalKind::Opening
                && (r.rejection.scope == RejectionScope::FuturePlan
                    || (r.original.kind == ProposalKind::Setup
                        && self
                            .hooks
                            .iter()
                            .any(|h| h.id == id && h.status == HookStatus::Proposed)))
        })
    }
}

/// Remove only creative instructions. Events, established setup details and evidence survive.
pub fn apply(state: &mut InterventionState, records: &[RejectionRecord]) {
    for r in records {
        if let Some(old) = state.creative.proposal_rejections.iter_mut().find(|old| {
            old.turn == r.turn
                && old.rejection.proposal_ref == r.rejection.proposal_ref
                && old.rejection.scope == r.rejection.scope
                && old.rejection.faulty_premise == r.rejection.faulty_premise
        }) {
            *old = r.clone();
        } else {
            state.creative.proposal_rejections.push(r.clone());
        }
        match r.original.kind {
            ProposalKind::Opening => {
                if r.rejection.scope == RejectionScope::FuturePlan {
                    state
                        .directions
                        .retain(|d| d.episode.id != r.original.owner_id);
                } else {
                    for d in &mut state.directions {
                        if d.episode.id == r.original.owner_id {
                            d.opening = None;
                        }
                    }
                }
            }
            ProposalKind::Setup | ProposalKind::Payoff => {
                if state.creative.selected_payoff.as_deref() == Some(&r.original.owner_id) {
                    state.creative.selected_payoff = None;
                    state.creative.payoff_opening = None;
                }
            }
        }
    }
}

/// Do not re-present archived rejected content as live instructions in model inputs.
pub fn sanitize_metadata(value: &mut Value) {
    match value {
        Value::Object(map) => {
            if map.contains_key("original") && map.contains_key("rejection") {
                map.remove("original");
            }
            for v in map.values_mut() {
                sanitize_metadata(v);
            }
        }
        Value::Array(items) => {
            for v in items {
                sanitize_metadata(v);
            }
        }
        _ => {}
    }
}

/// Model projection of archival feedback, without the rejected creative text.
pub fn feedback_input(records: &[RejectionRecord]) -> Value {
    let mut value = json!(records);
    sanitize_metadata(&mut value);
    value
}

/// Update the single-line JSON payloads while retaining timing contracts and prose.
pub fn render_inputs(
    writer: &str,
    authority: &str,
    snapshot: Option<&crate::world::WorldState>,
    proposals: &[Proposal],
    records: &[RejectionRecord],
    turn: usize,
) -> Result<(String, String)> {
    let brief = snapshot
        .and_then(|s| s.drama.as_ref())
        .map(|s| s.writer_brief(turn));
    let mut state = json!(snapshot);
    sanitize_metadata(&mut state);
    if let Some(hooks) = state
        .pointer_mut("/drama/creative/hooks")
        .and_then(Value::as_array_mut)
    {
        for hook in hooks {
            if snapshot.and_then(|s| s.drama.as_ref()).is_some_and(|s| {
                s.creative
                    .hook_plan_blocked(hook["id"].as_str().unwrap_or_default())
            }) {
                hook["proposal"]["future_direction"] = Value::Null;
                hook["proposal"]["required_conditions"] = json!([]);
                hook["proposal"]["invalidating_conditions"] = json!([]);
            }
        }
    }
    let rewrite = |input: &str, authoritative: bool| -> Result<String> {
        let mut lines = Vec::new();
        for line in input.split('\n') {
            if let Ok(mut value) = serde_json::from_str::<Value>(line) {
                if authoritative && value.get("background").is_some() {
                    value = state.clone();
                } else if value.get("drama_directions").is_some() {
                    value["drama_directions"] = json!(brief);
                }
                sanitize_metadata(&mut value);
                lines.push(serde_json::to_string(&value)?);
            } else {
                lines.push(line.to_owned());
            }
        }
        Ok(lines.join("\n"))
    };
    let mut active_catalog = json!(proposals);
    for proposal in active_catalog.as_array_mut().unwrap() {
        if records
            .iter()
            .any(|r| r.rejection.proposal_ref == proposal["reference"].as_str().unwrap_or_default())
        {
            proposal.as_object_mut().unwrap().remove("content");
            proposal["rejected"] = true.into();
        }
    }
    let metadata = format!(
        "\n\n## 创作提案审查引用与否决反馈\n{}\n被否决的是创作指令及错误前提，不撤销已发生事实。不得为兑现提案恢复错误前提；允许保留相容内容。",
        json!({"proposal_catalog":active_catalog,"proposal_rejections":feedback_input(records)})
    );
    Ok((
        rewrite(writer, false)? + &metadata,
        rewrite(authority, true)? + &metadata,
    ))
}

pub fn hook_projection(hook: &crate::drama_events::Hook, blocked: bool) -> Value {
    let mut value = json!(hook);
    if blocked {
        value["proposal"]["future_direction"] = Value::Null;
        value["proposal"]["required_conditions"] = json!([]);
        value["proposal"]["invalidating_conditions"] = json!([]);
        value["future_plan_disabled"] = true.into();
    }
    value
}
