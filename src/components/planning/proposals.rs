//! Proposal review feedback is planning metadata, never a rollback of world facts.
use crate::components::error::Error;
use crate::components::error::Result;
use crate::components::planning::drama::DramaState;
use crate::components::planning::drama::events::HookStatus;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RejectionScope {
    CurrentProposal,
    FuturePlan { impact: String },
}
impl RejectionScope {
    pub fn is_future(&self) -> bool {
        matches!(self, Self::FuturePlan { .. })
    }
}
#[derive(Debug, Clone, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(try_from = "ProposalRejectionWire")]
#[schemars(with = "ProposalRejectionWire")]
pub struct ProposalRejection {
    pub proposal_ref: String,
    pub scope: RejectionScope,
    pub faulty_premise: String,
    pub basis: String,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "RejectionScope")]
enum ScopeWire {
    CurrentProposal,
    FuturePlan,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "ProposalRejection")]
struct ProposalRejectionWire {
    proposal_ref: String,
    scope: ScopeWire,
    faulty_premise: String,
    basis: String,
    future_impact: Option<String>,
}
impl TryFrom<ProposalRejectionWire> for ProposalRejection {
    type Error = String;
    fn try_from(w: ProposalRejectionWire) -> std::result::Result<Self, String> {
        let scope = match (w.scope, w.future_impact) {
            (ScopeWire::CurrentProposal, None) => RejectionScope::CurrentProposal,
            (ScopeWire::FuturePlan, Some(impact)) if !impact.trim().is_empty() => {
                RejectionScope::FuturePlan { impact }
            }
            _ => return Err("invalid proposal rejection scope/impact".into()),
        };
        Ok(Self {
            proposal_ref: w.proposal_ref,
            scope,
            faulty_premise: w.faulty_premise,
            basis: w.basis,
        })
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProposalKind {
    Opening,
    Setup,
    Payoff,
    ReactiveComedy,
    ComedyEscalation,
    Environment,
    Wish,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProposalContent {
    Opening {
        direction_id: String,
        opening: crate::components::planning::drama::events::ComedyOpening,
    },
    Setup {
        hook_id: String,
        candidate: crate::components::planning::drama::events::HookCandidate,
    },
    Payoff {
        hook_id: String,
        opening: crate::components::planning::drama::events::Opening,
    },
    ReactiveComedy {
        beat_id: String,
        opening: crate::components::planning::drama::events::ComedyOpening,
    },
    ComedyEscalation {
        gag_id: String,
        opening: crate::components::planning::drama::events::ComedyOpening,
    },
    Environment {
        id: String,
        proposal: crate::components::planning::drama::events::SelectedEnvironmentProposal,
    },
    Wish {
        wish_id: String,
        wish: crate::components::planning::drama::events::CharacterWish,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ProposalReferenceView<'a> {
    pub reference: &'a str,
    pub kind: ProposalKind,
    pub owner_id: &'a str,
}

impl<'a> From<&'a Proposal> for ProposalReferenceView<'a> {
    fn from(proposal: &'a Proposal) -> Self {
        proposal.reference_view()
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(try_from = "ProposalWire")]
pub struct Proposal {
    pub reference: String,
    pub content: ProposalContent,
}
impl Proposal {
    pub fn reference_view(&self) -> ProposalReferenceView<'_> {
        ProposalReferenceView {
            reference: &self.reference,
            kind: self.kind(),
            owner_id: self.owner_id(),
        }
    }
    pub fn kind(&self) -> ProposalKind {
        match self.content {
            ProposalContent::Opening { .. } => ProposalKind::Opening,
            ProposalContent::Setup { .. } => ProposalKind::Setup,
            ProposalContent::Payoff { .. } => ProposalKind::Payoff,
            ProposalContent::ReactiveComedy { .. } => ProposalKind::ReactiveComedy,
            ProposalContent::ComedyEscalation { .. } => ProposalKind::ComedyEscalation,
            ProposalContent::Environment { .. } => ProposalKind::Environment,
            ProposalContent::Wish { .. } => ProposalKind::Wish,
        }
    }
    pub fn owner_id(&self) -> &str {
        match &self.content {
            ProposalContent::Opening { direction_id, .. } => direction_id,
            ProposalContent::Setup { hook_id, .. } | ProposalContent::Payoff { hook_id, .. } => {
                hook_id
            }
            ProposalContent::ReactiveComedy { beat_id, .. } => beat_id,
            ProposalContent::ComedyEscalation { gag_id, .. } => gag_id,
            ProposalContent::Environment { id, .. } => id,
            ProposalContent::Wish { wish_id, .. } => wish_id,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProposalWire {
    reference: String,
    kind: ProposalKind,
    owner_id: String,
    content: ProposalContentWire,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum ProposalContentWire {
    ComedyOpening(crate::components::planning::drama::events::ComedyOpening),
    Opening(crate::components::planning::drama::events::Opening),
    Setup(crate::components::planning::drama::events::HookCandidate),
    Environment(crate::components::planning::drama::events::SelectedEnvironmentProposal),
    Wish(crate::components::planning::drama::events::CharacterWish),
}
impl TryFrom<ProposalWire> for Proposal {
    type Error = String;
    fn try_from(w: ProposalWire) -> std::result::Result<Self, Self::Error> {
        let content = match (w.kind, w.content) {
            (ProposalKind::Opening, ProposalContentWire::ComedyOpening(opening)) => {
                ProposalContent::Opening {
                    direction_id: w.owner_id,
                    opening,
                }
            }
            (ProposalKind::Setup, ProposalContentWire::Setup(candidate)) => {
                ProposalContent::Setup {
                    hook_id: w.owner_id,
                    candidate,
                }
            }
            (ProposalKind::Payoff, ProposalContentWire::Opening(opening)) => {
                ProposalContent::Payoff {
                    hook_id: w.owner_id,
                    opening,
                }
            }
            (ProposalKind::ReactiveComedy, ProposalContentWire::ComedyOpening(opening)) => {
                ProposalContent::ReactiveComedy {
                    beat_id: w.owner_id,
                    opening,
                }
            }
            (ProposalKind::ComedyEscalation, ProposalContentWire::ComedyOpening(opening)) => {
                ProposalContent::ComedyEscalation {
                    gag_id: w.owner_id,
                    opening,
                }
            }
            (ProposalKind::Environment, ProposalContentWire::Environment(proposal)) => {
                ProposalContent::Environment {
                    id: w.owner_id,
                    proposal,
                }
            }
            (ProposalKind::Wish, ProposalContentWire::Wish(wish)) => ProposalContent::Wish {
                wish_id: w.owner_id,
                wish,
            },
            _ => return Err("proposal kind does not match content".into()),
        };
        Ok(Self {
            reference: w.reference,
            content,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RejectionRecord {
    pub turn: usize,
    pub sources: Vec<String>,
    pub rejection: ProposalRejection,
    pub original: Proposal,
}
impl RejectionRecord {
    pub(super) fn merge_into(self, records: &mut Vec<Self>) {
        if let Some(old) = records
            .iter_mut()
            .find(|old| old.turn == self.turn && old.rejection == self.rejection)
        {
            for source in &self.sources {
                if !old.sources.contains(source) {
                    old.sources.push(source.clone());
                }
            }
        } else {
            records.push(self);
        }
    }
}

pub fn catalog(state: &DramaState, turn: usize) -> Vec<Proposal> {
    let mut out = Vec::new();
    for d in state.directions() {
        if let Some(opening) = d.pending_opening() {
            out.push(Proposal {
                reference: format!("opening:{}:turn-{turn}", d.core.id),
                content: ProposalContent::Opening {
                    direction_id: d.core.id.clone(),
                    opening: opening.clone(),
                },
            });
        }
    }
    for h in state.creative.proposed_setups_at(turn) {
        out.push(Proposal {
            reference: format!("setup:{}:turn-{turn}", h.id),
            content: ProposalContent::Setup {
                hook_id: h.id.clone(),
                candidate: h.proposal.clone(),
            },
        });
    }
    if let Some(payoff) = &state.creative.selected_payoff {
        out.push(Proposal {
            reference: format!("payoff:{}:turn-{turn}", payoff.hook_id),
            content: ProposalContent::Payoff {
                hook_id: payoff.hook_id.clone(),
                opening: payoff.opening.clone(),
            },
        });
    }
    if let Some(beat) = &state.creative.selected_comedy_beat {
        match &beat.kind {
            crate::components::planning::drama::events::StandaloneComedyKind::Reactive => {
                out.push(Proposal {
                    reference: format!("reactive_comedy:{}:turn-{turn}", beat.id),
                    content: ProposalContent::ReactiveComedy {
                        beat_id: beat.id.clone(),
                        opening: beat.opening.clone(),
                    },
                });
            }
            crate::components::planning::drama::events::StandaloneComedyKind::Escalation {
                gag_id,
            } => {
                out.push(Proposal {
                    reference: format!("comedy_escalation:{gag_id}:turn-{turn}"),
                    content: ProposalContent::ComedyEscalation {
                        gag_id: gag_id.clone(),
                        opening: beat.opening.clone(),
                    },
                });
            }
        }
    }
    if let Some(env) = &state.creative.selected_environment {
        out.push(Proposal {
            reference: format!("environment:{}:turn-{turn}", env.id),
            content: ProposalContent::Environment {
                id: env.id.clone(),
                proposal: env.clone(),
            },
        });
    }
    if let Some(sel) = &state.creative.selected_wish
        && let Some(wish) = state.creative.wishes.iter().find(|w| w.id == sel.wish_id)
    {
        out.push(Proposal {
            reference: format!("wish:{}:turn-{turn}", wish.id),
            content: ProposalContent::Wish {
                wish_id: wish.id.clone(),
                wish: wish.clone(),
            },
        });
    }
    out
}

/// Owned, immutable proposal catalog for one review attempt.
#[derive(Debug)]
pub struct ProposalCatalog {
    identity: super::identity::ProposalCatalogId,
    proposals: Vec<Proposal>,
}
impl ProposalCatalog {
    pub fn new(proposals: Vec<Proposal>) -> Self {
        Self {
            identity: super::identity::ProposalCatalogId::new(),
            proposals,
        }
    }
}
impl std::ops::Deref for ProposalCatalog {
    type Target = [Proposal];
    fn deref(&self) -> &[Proposal] {
        &self.proposals
    }
}
#[derive(Debug, Clone)]
pub struct Rejections<State = nekos_contracts::state::Unchecked> {
    values: Vec<ProposalRejection>,
    state: State,
}
#[derive(Debug, Clone)]
pub struct RejectionsChecked {
    catalog: super::identity::ProposalCatalogId,
    originals: Vec<Proposal>,
}
impl Rejections {
    pub fn new(values: Vec<ProposalRejection>) -> Self {
        Self {
            values,
            state: nekos_contracts::state::Unchecked,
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
                || matches!(&r.scope, RejectionScope::FuturePlan { impact } if impact.trim().is_empty())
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
                catalog: catalog.identity,
                originals,
            },
        })
    }
}
impl Rejections<RejectionsChecked> {
    pub fn belongs_to(&self, catalog: &ProposalCatalog) -> bool {
        self.state.catalog == catalog.identity
    }
    /// Aggregation consumes already resolved references; it does not repeat semantic checks.
    pub fn merge_into(&self, records: &mut Vec<RejectionRecord>, source: &str, turn: usize) {
        for (r, original) in self.values.iter().zip(&self.state.originals) {
            RejectionRecord {
                turn,
                sources: vec![source.into()],
                rejection: r.clone(),
                original: original.clone(),
            }
            .merge_into(records);
        }
    }
}

impl crate::components::planning::drama::events::CreativeState {
    pub fn hook_plan_blocked(&self, id: &str) -> bool {
        self.proposal_rejections.iter().any(|r| {
            r.original.owner_id() == id
                && r.original.kind() != ProposalKind::Opening
                && (r.rejection.scope.is_future()
                    || (r.original.kind() == ProposalKind::Setup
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

/// Writer-facing rejection feedback omits internal audit sources, proposal refs, and turn counters,
/// and is scoped to same-turn revisions or entities still active in the Writer projection.
#[derive(Debug, Clone, Serialize)]
pub struct WriterFeedbackView<'a> {
    scope: ScopeWire,
    faulty_premise: &'a str,
    basis: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    future_impact: Option<&'a str>,
}
pub fn writer_feedback_input<'a>(
    records: &'a [RejectionRecord],
    turn: usize,
    active_owners: &std::collections::BTreeSet<&str>,
) -> Vec<WriterFeedbackView<'a>> {
    records
        .iter()
        .filter(|r| r.turn == turn || active_owners.contains(r.original.owner_id()))
        .map(|r| {
            let (scope, future_impact) = match &r.rejection.scope {
                RejectionScope::CurrentProposal => (ScopeWire::CurrentProposal, None),
                RejectionScope::FuturePlan { impact } => {
                    (ScopeWire::FuturePlan, Some(impact.as_str()))
                }
            };
            WriterFeedbackView {
                scope,
                faulty_premise: &r.rejection.faulty_premise,
                basis: &r.rejection.basis,
                future_impact,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct HookView<'a> {
    id: &'a str,
    proposal: HookProposalView<'a>,
    status: HookStatus,
    evidence: &'a [crate::components::planning::drama::events::Citation],
    ready_since: Option<usize>,
    created_turn: usize,
    created_at: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    future_plan_disabled: Option<bool>,
}
#[derive(Debug, Clone, Serialize)]
struct HookProposalView<'a> {
    detail: &'a str,
    existing_evidence: &'a Option<crate::components::planning::drama::events::Citation>,
    trigger_window: Option<&'a str>,
    earliest_time: &'a Option<String>,
}
pub fn hook_projection(
    h: &crate::components::planning::drama::events::Hook,
    blocked: bool,
) -> HookView<'_> {
    HookView {
        id: &h.id,
        status: h.status,
        evidence: &h.evidence,
        ready_since: h.ready_since,
        created_turn: h.created_turn,
        created_at: &h.created_at,
        future_plan_disabled: blocked.then_some(true),
        proposal: HookProposalView {
            detail: &h.proposal.detail,
            existing_evidence: &h.proposal.existing_evidence,
            trigger_window: (!blocked).then_some(h.proposal.trigger_window.as_str()),
            earliest_time: &h.proposal.earliest_time,
        },
    }
}

fn is_empty_slice<T>(slice: &[T]) -> bool {
    slice.is_empty()
}

/// Review-facing rejection feedback omits internal audit `sources`, archived `original`, and `turn`.
#[derive(Debug, Clone, Serialize)]
pub struct ReviewFeedbackView<'a> {
    proposal_ref: &'a str,
    scope: ScopeWire,
    faulty_premise: &'a str,
    basis: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    future_impact: Option<&'a str>,
}

impl<'a> From<&'a RejectionRecord> for ReviewFeedbackView<'a> {
    fn from(r: &'a RejectionRecord) -> Self {
        let (scope, future_impact) = match &r.rejection.scope {
            RejectionScope::CurrentProposal => (ScopeWire::CurrentProposal, None),
            RejectionScope::FuturePlan { impact } => (ScopeWire::FuturePlan, Some(impact.as_str())),
        };
        Self {
            proposal_ref: &r.rejection.proposal_ref,
            scope,
            faulty_premise: &r.rejection.faulty_premise,
            basis: &r.rejection.basis,
            future_impact,
        }
    }
}

pub fn review_feedback_input(records: &[RejectionRecord]) -> Vec<ReviewFeedbackView<'_>> {
    records.iter().map(ReviewFeedbackView::from).collect()
}

pub fn scoped_review_feedback_input<'a>(
    records: &'a [RejectionRecord],
    turn: usize,
    active_owners: &std::collections::BTreeSet<&str>,
) -> Vec<ReviewFeedbackView<'a>> {
    records
        .iter()
        .filter(|r| r.turn == turn || active_owners.contains(r.original.owner_id()))
        .map(ReviewFeedbackView::from)
        .collect()
}

/// Planning-facing rejection feedback drops expired `current_proposal` rejections for dead/closed
/// entities and strips internal `sources`/`turn`, keeping same-turn, active-owner, and still-open
/// `future_plan` rejections.
pub fn scoped_planning_feedback_input<'a>(
    records: &'a [RejectionRecord],
    state: &'a DramaState,
    turn: usize,
) -> Vec<ReviewFeedbackView<'a>> {
    let mut live_owners = std::collections::BTreeSet::new();
    for d in state.directions() {
        live_owners.insert(d.core.id.as_str());
    }
    for h in &state.creative.hooks {
        if h.status.is_open() {
            live_owners.insert(h.id.as_str());
        }
    }
    if let Some(p) = &state.creative.selected_payoff {
        live_owners.insert(p.hook_id.as_str());
    }
    if let Some(b) = &state.creative.selected_comedy_beat {
        live_owners.insert(b.id.as_str());
        if let crate::components::planning::drama::events::StandaloneComedyKind::Escalation {
            gag_id,
        } = &b.kind
        {
            live_owners.insert(gag_id.as_str());
        }
    }
    if let Some(g) = &state.creative.running_gag
        && g.status == crate::components::planning::drama::events::RunningGagStatus::Active
    {
        live_owners.insert(g.id.as_str());
    }
    if let Some(env) = &state.creative.selected_environment {
        live_owners.insert(env.id.as_str());
    }
    for w in &state.creative.wishes {
        if matches!(
            w.status,
            crate::components::planning::drama::events::WishStatus::Dormant
                | crate::components::planning::drama::events::WishStatus::Surfaced
        ) {
            live_owners.insert(w.id.as_str());
        }
    }
    if let Some(sel) = &state.creative.selected_wish {
        live_owners.insert(sel.wish_id.as_str());
    }
    records
        .iter()
        .filter(|r| {
            r.turn == turn
                || live_owners.contains(r.original.owner_id())
                || (r.rejection.scope.is_future()
                    && matches!(
                        r.original.kind(),
                        ProposalKind::Environment | ProposalKind::ReactiveComedy
                    ))
        })
        .map(ReviewFeedbackView::from)
        .collect()
}

/// Slim Review-facing proposal content without Writer prose contracts or internal scheduler metadata.
#[derive(Serialize)]
struct ReviewComedyOpening<'a> {
    mode: crate::components::planning::drama::events::ComedyBeatMode,
    setup: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    foil_or_ally: Option<&'a str>,
    key_line: &'a str,
    #[serde(skip_serializing_if = "is_empty_slice")]
    new_details: &'a [String],
    actors: &'a [String],
    unresolved: &'a str,
}

#[derive(Serialize)]
struct ReviewPayoffOpening<'a> {
    beginning: &'a str,
    #[serde(skip_serializing_if = "is_empty_slice")]
    new_details: &'a [String],
    actors: &'a [String],
    unresolved: &'a str,
}

#[derive(Serialize)]
struct ReviewSetupCandidate<'a> {
    detail: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    existing_evidence: Option<&'a crate::components::planning::drama::events::Citation>,
    trigger_window: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    earliest_time: Option<&'a str>,
}

#[derive(Serialize)]
struct ReviewEnvironmentProposal<'a> {
    trigger_kind: crate::components::planning::drama::events::EnvironmentTriggerKind,
    condition: &'a str,
    #[serde(skip_serializing_if = "is_empty_slice")]
    sensory_details: &'a [String],
}

#[derive(Serialize)]
struct ReviewWishProposal<'a> {
    owner: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    preferred_partner: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    surface_mode: Option<crate::components::planning::drama::events::WishSurfaceMode>,
    wish: &'a str,
}

#[derive(Serialize)]
#[serde(untagged)]
enum ReviewProposalContent<'a> {
    ComedyOpening(ReviewComedyOpening<'a>),
    Payoff(ReviewPayoffOpening<'a>),
    Setup(ReviewSetupCandidate<'a>),
    Environment(ReviewEnvironmentProposal<'a>),
    Wish(ReviewWishProposal<'a>),
}

impl<'a> ReviewProposalContent<'a> {
    fn from_proposal(
        content: &'a ProposalContent,
        wish_surface_mode: Option<crate::components::planning::drama::events::WishSurfaceMode>,
    ) -> Self {
        match content {
            ProposalContent::Opening { opening, .. }
            | ProposalContent::ReactiveComedy { opening, .. }
            | ProposalContent::ComedyEscalation { opening, .. } => {
                Self::ComedyOpening(ReviewComedyOpening {
                    mode: opening.mode,
                    setup: &opening.setup,
                    foil_or_ally: opening.foil_or_ally.as_deref(),
                    key_line: &opening.key_line,
                    new_details: &opening.new_details,
                    actors: &opening.actors,
                    unresolved: &opening.unresolved,
                })
            }
            ProposalContent::Payoff { opening, .. } => Self::Payoff(ReviewPayoffOpening {
                beginning: &opening.beginning,
                new_details: &opening.new_details,
                actors: &opening.actors,
                unresolved: &opening.unresolved,
            }),
            ProposalContent::Setup { candidate, .. } => Self::Setup(ReviewSetupCandidate {
                detail: &candidate.detail,
                existing_evidence: candidate.existing_evidence.as_ref(),
                trigger_window: &candidate.trigger_window,
                earliest_time: candidate.earliest_time.as_deref(),
            }),
            ProposalContent::Environment { proposal, .. } => {
                Self::Environment(ReviewEnvironmentProposal {
                    trigger_kind: proposal.trigger_kind,
                    condition: &proposal.condition,
                    sensory_details: &proposal.sensory_details,
                })
            }
            ProposalContent::Wish { wish, .. } => Self::Wish(ReviewWishProposal {
                owner: &wish.owner,
                preferred_partner: wish.preferred_partner.as_deref(),
                surface_mode: wish_surface_mode,
                wish: &wish.wish,
            }),
        }
    }
}

/// Rejected proposals retain identity, but never become active creative instructions again.
#[derive(Serialize)]
pub struct ActiveProposalView<'a> {
    reference: &'a str,
    kind: ProposalKind,
    owner_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<ReviewProposalContent<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rejected: Option<bool>,
}
pub fn active_catalog<'a>(
    proposals: &'a [Proposal],
    records: &[RejectionRecord],
    wish_surface_mode: Option<crate::components::planning::drama::events::WishSurfaceMode>,
) -> Vec<ActiveProposalView<'a>> {
    proposals
        .iter()
        .map(|p| {
            let rejected = records
                .iter()
                .any(|r| r.rejection.proposal_ref == p.reference);
            ActiveProposalView {
                reference: &p.reference,
                kind: p.kind(),
                owner_id: p.owner_id(),
                content: (!rejected)
                    .then(|| ReviewProposalContent::from_proposal(&p.content, wish_surface_mode)),
                rejected: rejected.then_some(true),
            }
        })
        .collect()
}

/// Single-source-of-truth Review payload for rejectable proposals and scoped rejection feedback.
#[derive(Serialize)]
pub struct ProposalFeedbackView<'a> {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub proposal_catalog: Vec<ActiveProposalView<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub proposal_rejections: Vec<ReviewFeedbackView<'a>>,
}

impl ProposalFeedbackView<'_> {
    pub fn is_empty(&self) -> bool {
        self.proposal_catalog.is_empty() && self.proposal_rejections.is_empty()
    }
}

pub fn review_feedback_view<'a>(
    proposals: &'a [Proposal],
    records: &'a [RejectionRecord],
    state: Option<&'a super::state::PlanningState>,
    turn: usize,
) -> ProposalFeedbackView<'a> {
    let mut active_owners: std::collections::BTreeSet<&str> =
        proposals.iter().map(Proposal::owner_id).collect();
    let wish_surface_mode = state.and_then(|s| s.drama.as_ref()).and_then(|drama| {
        for d in drama.directions() {
            active_owners.insert(d.core.id.as_str());
        }
        drama
            .creative
            .selected_wish
            .as_ref()
            .map(|sel| sel.surface_mode)
    });
    ProposalFeedbackView {
        proposal_catalog: active_catalog(proposals, records, wish_surface_mode),
        proposal_rejections: scoped_review_feedback_input(records, turn, &active_owners),
    }
}

impl Serialize for ProposalRejection {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("ProposalRejectionWire", 5)?;
        state.serialize_field("proposal_ref", &self.proposal_ref)?;
        state.serialize_field(
            "scope",
            &if self.scope.is_future() {
                ScopeWire::FuturePlan
            } else {
                ScopeWire::CurrentProposal
            },
        )?;
        state.serialize_field("faulty_premise", &self.faulty_premise)?;
        state.serialize_field("basis", &self.basis)?;
        state.serialize_field(
            "future_impact",
            &match &self.scope {
                RejectionScope::CurrentProposal => None,
                RejectionScope::FuturePlan { impact } => Some(impact),
            },
        )?;
        state.end()
    }
}

impl Serialize for Proposal {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("ProposalWire", 4)?;
        state.serialize_field("reference", &self.reference)?;
        state.serialize_field("kind", &self.kind())?;
        state.serialize_field("owner_id", &self.owner_id())?;
        state.serialize_field("content", &self.content)?;
        state.end()
    }
}

impl Serialize for ProposalContent {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Self::Opening { opening, .. }
            | Self::ReactiveComedy { opening, .. }
            | Self::ComedyEscalation { opening, .. } => opening.serialize(serializer),
            Self::Payoff { opening, .. } => opening.serialize(serializer),
            Self::Setup { candidate, .. } => candidate.serialize(serializer),
            Self::Environment { proposal, .. } => proposal.serialize(serializer),
            Self::Wish { wish, .. } => wish.serialize(serializer),
        }
    }
}

#[cfg(test)]
mod wire_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scope_wire_rejects_missing_and_irrelevant_impact() {
        let mut wire = json!({"proposal_ref":"p", "scope":"current_proposal", "faulty_premise":"premise", "basis":"evidence", "future_impact":null});
        let current: ProposalRejection = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(current).unwrap(), wire);
        wire["future_impact"] = json!("impact");
        assert!(serde_json::from_value::<ProposalRejection>(wire.clone()).is_err());
        wire["scope"] = json!("future_plan");
        let future: ProposalRejection = serde_json::from_value(wire.clone()).unwrap();
        assert!(future.scope.is_future());
        assert_eq!(serde_json::to_value(future).unwrap(), wire);
        wire["future_impact"] = json!(null);
        assert!(serde_json::from_value::<ProposalRejection>(wire).is_err());
    }

    #[test]
    fn proposal_wire_dispatches_content_by_kind() {
        let mut wire = json!({"reference":"p","kind":"opening","owner_id":"d","content":{"mode":"closing","setup":"begin","foil_or_ally":"foil","key_line":"line","new_details":[],"actors":["a"],"selection_actors":["a"],"unresolved":"next","gag_premise":null}});
        let opening: Proposal = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(opening.owner_id(), "d");
        assert_eq!(serde_json::to_value(opening).unwrap(), wire);
        wire["kind"] = json!("setup");
        assert!(serde_json::from_value::<Proposal>(wire).is_err());
    }
}
