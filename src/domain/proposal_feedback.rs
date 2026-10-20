//! Proposal review feedback is planning metadata, never a rollback of world facts.
use crate::domain::drama::{InterventionState, events::HookStatus};
use crate::domain::{Error, Result};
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

pub fn catalog(state: &InterventionState, turn: usize) -> Vec<Proposal> {
    let mut out = Vec::new();
    for d in state.directions() {
        if let Some(opening) = d.projection().opening {
            out.push(Proposal {
                reference: format!("opening:{}:turn-{turn}", d.episode.id),
                kind: ProposalKind::Opening,
                owner_id: d.episode.id.clone(),
                content: json!(opening),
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

impl crate::domain::drama::events::CreativeState {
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
    state.reject_proposals(records);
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

pub fn hook_projection(hook: &crate::domain::drama::events::Hook, blocked: bool) -> Value {
    let mut value = json!(hook);
    if blocked {
        value["proposal"]["future_direction"] = Value::Null;
        value["proposal"]["required_conditions"] = json!([]);
        value["proposal"]["invalidating_conditions"] = json!([]);
        value["future_plan_disabled"] = true.into();
    }
    value
}
