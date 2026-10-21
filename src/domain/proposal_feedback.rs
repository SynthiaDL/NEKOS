//! Proposal review feedback is planning metadata, never a rollback of world facts.
use crate::domain::drama::{DramaState, events::HookStatus};
use crate::domain::{Error, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(
    strum::VariantArray, Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq,
)]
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
#[serde(untagged)]
pub enum ProposalContent {
    Opening(crate::domain::drama::events::Opening),
    Setup(crate::domain::drama::events::HookCandidate),
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Proposal {
    pub reference: String,
    pub kind: ProposalKind,
    pub owner_id: String,
    pub content: ProposalContent,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RejectionRecord {
    pub turn: usize,
    pub sources: Vec<String>,
    pub rejection: ProposalRejection,
    pub original: Proposal,
}

pub fn catalog(state: &DramaState, turn: usize) -> Vec<Proposal> {
    let mut out = Vec::new();
    for d in state.directions() {
        if let Some(opening) = d.projection().opening {
            out.push(Proposal {
                reference: format!("opening:{}:turn-{turn}", d.core.id),
                kind: ProposalKind::Opening,
                owner_id: d.core.id.clone(),
                content: ProposalContent::Opening(opening.clone()),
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
                content: ProposalContent::Setup(h.proposal.clone()),
            });
        }
    }
    if let Some(id) = &state.creative.selected_payoff_hook_id
        && let Some(opening) = &state.creative.payoff_opening
    {
        out.push(Proposal {
            reference: format!("payoff:{id}:turn-{turn}"),
            kind: ProposalKind::Payoff,
            owner_id: id.clone(),
            content: ProposalContent::Opening(opening.clone()),
        });
    }
    out
}

/// Immutable proposal identity for one review attempt.
#[derive(Debug, Clone)]
pub struct ProposalCatalog(std::sync::Arc<Vec<Proposal>>);
impl ProposalCatalog {
    pub fn new(proposals: Vec<Proposal>) -> Self {
        Self(std::sync::Arc::new(proposals))
    }
}
impl std::ops::Deref for ProposalCatalog {
    type Target = [Proposal];
    fn deref(&self) -> &[Proposal] {
        &self.0
    }
}
#[derive(Debug, Clone)]
pub struct Rejections<State = crate::contracts::state::Unchecked> {
    values: Vec<ProposalRejection>,
    state: State,
}
#[derive(Debug, Clone)]
pub struct RejectionsChecked {
    catalog: ProposalCatalog,
    originals: Vec<Proposal>,
}
impl Rejections {
    pub fn new(values: Vec<ProposalRejection>) -> Self {
        Self {
            values,
            state: crate::contracts::state::Unchecked,
        }
    }
    pub fn check(
        self,
        catalog: &ProposalCatalog,
        needs_revision: bool,
    ) -> Result<Rejections<RejectionsChecked>> {
        if !self.values.is_empty() && !needs_revision {
            return Err(Error::InvalidModelOutput(
                "proposal rejection requires a revision verdict".into(),
            ));
        }
        let mut originals = Vec::with_capacity(self.values.len());
        for r in &self.values {
            let original = catalog.iter().find(|p| p.reference == r.proposal_ref);
            if original.is_none()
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
            originals.push(original.expect("checked reference").clone());
        }
        Ok(Rejections {
            values: self.values,
            state: RejectionsChecked {
                catalog: catalog.clone(),
                originals,
            },
        })
    }
}
impl Rejections<RejectionsChecked> {
    pub fn belongs_to(&self, catalog: &ProposalCatalog) -> bool {
        std::sync::Arc::ptr_eq(&self.state.catalog.0, &catalog.0)
    }
    /// Aggregation consumes already resolved references; it does not repeat semantic checks.
    pub fn merge_into(&self, records: &mut Vec<RejectionRecord>, source: &str, turn: usize) {
        for (r, original) in self.values.iter().zip(&self.state.originals) {
            if let Some(old) = records
                .iter_mut()
                .find(|old| old.turn == turn && old.rejection == *r)
            {
                if !old.sources.iter().any(|s| s == source) {
                    old.sources.push(source.into());
                }
            } else {
                records.push(RejectionRecord {
                    turn,
                    sources: vec![source.into()],
                    rejection: r.clone(),
                    original: original.clone(),
                });
            }
        }
    }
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
pub fn apply(state: &mut DramaState, records: &[RejectionRecord]) {
    state.reject_proposals(records);
}

/// Model-facing feedback deliberately excludes archived rejected content.
#[derive(Debug, Clone, Serialize)]
pub struct FeedbackView<'a> {
    turn: usize,
    sources: &'a [String],
    rejection: &'a ProposalRejection,
}
pub fn feedback_input(records: &[RejectionRecord]) -> Vec<FeedbackView<'_>> {
    records
        .iter()
        .map(|r| FeedbackView {
            turn: r.turn,
            sources: &r.sources,
            rejection: &r.rejection,
        })
        .collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct HookView<'a> {
    id: &'a str,
    event_id: &'a str,
    proposal: HookProposalView<'a>,
    status: HookStatus,
    evidence: &'a [crate::domain::drama::events::Citation],
    ready_since: Option<usize>,
    created_turn: usize,
    reason: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    future_plan_disabled: Option<bool>,
}
#[derive(Debug, Clone, Serialize)]
struct HookProposalView<'a> {
    detail: &'a str,
    existing_evidence: &'a Option<crate::domain::drama::events::Citation>,
    future_direction: Option<&'a str>,
    earliest_time: &'a Option<String>,
    required_conditions: &'a [String],
    invalidating_conditions: &'a [String],
}
pub fn hook_projection(h: &crate::domain::drama::events::Hook, blocked: bool) -> HookView<'_> {
    HookView {
        id: &h.id,
        event_id: &h.event_id,
        status: h.status,
        evidence: &h.evidence,
        ready_since: h.ready_since,
        created_turn: h.created_turn,
        reason: &h.reason,
        future_plan_disabled: blocked.then_some(true),
        proposal: HookProposalView {
            detail: &h.proposal.detail,
            existing_evidence: &h.proposal.existing_evidence,
            future_direction: (!blocked).then_some(h.proposal.future_direction.as_str()),
            earliest_time: &h.proposal.earliest_time,
            required_conditions: if blocked {
                &[]
            } else {
                &h.proposal.required_conditions
            },
            invalidating_conditions: if blocked {
                &[]
            } else {
                &h.proposal.invalidating_conditions
            },
        },
    }
}

/// Rejected proposals retain identity, but never become active creative instructions again.
#[derive(Serialize)]
pub struct ActiveProposalView<'a> {
    reference: &'a str,
    kind: ProposalKind,
    owner_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<&'a ProposalContent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rejected: Option<bool>,
}
pub fn active_catalog<'a>(
    proposals: &'a [Proposal],
    records: &[RejectionRecord],
) -> Vec<ActiveProposalView<'a>> {
    proposals
        .iter()
        .map(|p| {
            let rejected = records
                .iter()
                .any(|r| r.rejection.proposal_ref == p.reference);
            ActiveProposalView {
                reference: &p.reference,
                kind: p.kind,
                owner_id: &p.owner_id,
                content: (!rejected).then_some(&p.content),
                rejected: rejected.then_some(true),
            }
        })
        .collect()
}
