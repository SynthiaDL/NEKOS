//! Model projections exclude sampling pools and legacy progress fields by construction.
use super::{ActivityCoupling, Direction, DramaState, Evidence, SelectedFacet, Status};
use crate::components::planning::drama::events::ComedyOpening;
use crate::components::planning::drama::events::Opening;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DramaWriterContracts {
    pub base_without_directions: String,
    pub base_with_directions: String,
    pub stays_in: String,
    pub new_single_beat: String,
    pub new_multi_beat: String,
    pub old_single_beat: String,
    pub suspended_or_replaced: String,
}

impl DramaWriterContracts {
    pub(crate) fn validate(&self) -> crate::components::error::Result<()> {
        for (field, value) in [
            ("base_without_directions", &self.base_without_directions),
            ("base_with_directions", &self.base_with_directions),
            ("stays_in", &self.stays_in),
            ("new_single_beat", &self.new_single_beat),
            ("new_multi_beat", &self.new_multi_beat),
            ("old_single_beat", &self.old_single_beat),
            ("suspended_or_replaced", &self.suspended_or_replaced),
        ] {
            if value.trim().is_empty() {
                return Err(crate::components::error::Error::InvalidConfiguration(
                    format!("drama writer_contracts.{field} must not be empty"),
                ));
            }
        }
        Ok(())
    }
}

fn is_empty_slice<T>(slice: &[T]) -> bool {
    slice.is_empty()
}

#[derive(Serialize)]
pub struct SlimFacetBrief<'a> {
    pub id: &'a str,
    pub description: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boundary: Option<&'a str>,
}
impl<'a> From<&'a SelectedFacet> for SlimFacetBrief<'a> {
    fn from(facet: &'a SelectedFacet) -> Self {
        Self {
            id: &facet.id,
            description: &facet.description,
            boundary: facet.boundary.as_deref(),
        }
    }
}

#[derive(Serialize)]
pub struct SlimSelectionBrief<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    characterization: Option<&'a str>,
    actor: &'a str,
    facet: SlimFacetBrief<'a>,
    realization: &'a crate::components::planning::drama::realization::Realization,
    #[serde(skip_serializing_if = "Option::is_none")]
    stays_in: Option<&'a str>,
}

/// Slim direction projection for `background` and `characterizations` (omits archival `created_at`/`reason`/`evidence` and `facet.characters`/`impact`).
#[derive(Serialize)]
pub struct SlimDirectionBrief<'a> {
    id: &'a str,
    selections: Vec<SlimSelectionBrief<'a>>,
    created_turn: usize,
    status: &'a Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    opening: Option<&'a ComedyOpening>,
}

#[derive(Serialize)]
pub struct SelectionBrief<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    characterization: Option<&'a crate::components::planning::characterization::Chosen>,
    actor: &'a str,
    facet: SlimFacetBrief<'a>,
    realization: &'a crate::components::planning::drama::realization::Realization,
    #[serde(skip_serializing_if = "Option::is_none")]
    stays_in: Option<&'a str>,
}
#[derive(Serialize)]
pub struct DirectionCoreBrief<'a> {
    id: &'a str,
    selections: Vec<SelectionBrief<'a>>,
    created_turn: usize,
    status: &'a Status,
    #[serde(skip_serializing_if = "is_empty_slice")]
    evidence: &'a [Evidence],
}
#[derive(Serialize)]
pub struct DirectionBrief<'a> {
    #[serde(rename = "direction")]
    core: DirectionCoreBrief<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) opening: Option<&'a ComedyOpening>,
}
impl Direction {
    pub fn projection(&self) -> DirectionBrief<'_> {
        let e = &self.core;
        DirectionBrief {
            core: DirectionCoreBrief {
                id: &e.id,
                selections: e
                    .selections
                    .iter()
                    .map(|s| SelectionBrief {
                        characterization: s.characterization.as_ref(),
                        actor: &s.actor,
                        facet: SlimFacetBrief::from(&s.facet),
                        realization: &s.realization,
                        stays_in: s.stays_in.as_deref(),
                    })
                    .collect(),
                created_turn: e.created_turn,
                status: &e.status,
                evidence: &e.evidence,
            },
            opening: self.pending_opening(),
        }
    }

    pub fn slim_projection(&self) -> SlimDirectionBrief<'_> {
        let e = &self.core;
        SlimDirectionBrief {
            id: &e.id,
            selections: e
                .selections
                .iter()
                .map(|s| SlimSelectionBrief {
                    characterization: s
                        .characterization
                        .as_ref()
                        .map(|c| c.characterization.as_str()),
                    actor: &s.actor,
                    facet: SlimFacetBrief::from(&s.facet),
                    realization: &s.realization,
                    stays_in: s.stays_in.as_deref(),
                })
                .collect(),
            created_turn: e.created_turn,
            status: &e.status,
            opening: self.pending_opening(),
        }
    }
}

#[derive(Serialize)]
pub struct FacetBrief<'a> {
    description: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    boundary: Option<&'a str>,
}
impl<'a> From<&'a SelectedFacet> for FacetBrief<'a> {
    fn from(facet: &'a SelectedFacet) -> Self {
        Self {
            description: &facet.description,
            boundary: facet.boundary.as_deref(),
        }
    }
}

#[derive(Serialize)]
pub struct PayoffOpeningBrief<'a> {
    beginning: &'a str,
    #[serde(skip_serializing_if = "is_empty_slice")]
    new_details: &'a [String],
    actors: &'a [String],
    unresolved: &'a str,
}
impl<'a> From<&'a Opening> for PayoffOpeningBrief<'a> {
    fn from(opening: &'a Opening) -> Self {
        Self {
            beginning: &opening.beginning,
            new_details: &opening.new_details,
            actors: &opening.actors,
            unresolved: &opening.unresolved,
        }
    }
}

#[derive(Serialize)]
pub struct ComedyOpeningBrief<'a> {
    mode: crate::components::planning::drama::events::ComedyBeatMode,
    buildup: &'a str,
    punch: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    aftershock: Option<&'a str>,
    #[serde(skip_serializing_if = "is_empty_slice")]
    new_details: &'a [String],
    actors: &'a [String],
    unresolved: &'a str,
}
impl<'a> From<&'a ComedyOpening> for ComedyOpeningBrief<'a> {
    fn from(o: &'a ComedyOpening) -> Self {
        Self {
            mode: o.mode,
            buildup: &o.buildup,
            punch: &o.punch,
            aftershock: o.aftershock.as_deref(),
            new_details: &o.new_details,
            actors: &o.actors,
            unresolved: &o.unresolved,
        }
    }
}
#[derive(Serialize)]
pub struct ComedyBeatBrief<'a> {
    kind: &'static str,
    mode: crate::components::planning::drama::events::ComedyBeatMode,
    buildup: &'a str,
    punch: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    aftershock: Option<&'a str>,
    #[serde(skip_serializing_if = "is_empty_slice")]
    new_details: &'a [String],
    actors: &'a [String],
    unresolved: &'a str,
}
#[derive(Serialize)]
pub struct ActorDirection<'a> {
    actor: &'a str,
    new: bool,
    facet: FacetBrief<'a>,
    realization: &'a crate::components::planning::drama::realization::Realization,
    #[serde(skip_serializing_if = "Option::is_none")]
    characterization: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stays_in: Option<&'a str>,
}
#[derive(Serialize)]
pub struct WriterBrief<'a> {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    directions_by_actor: Vec<ActorDirection<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    direction_openings: Vec<ComedyOpeningBrief<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    suspended_directions: Vec<Vec<&'a str>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    replaced_actors: Vec<&'a str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    optional_setups: Vec<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    payoff: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    payoff_opening: Option<PayoffOpeningBrief<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    comedy_beat: Option<ComedyBeatBrief<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    activity_coupling: Option<&'a ActivityCoupling>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    proposal_rejections: Vec<crate::components::planning::proposals::WriterFeedbackView<'a>>,
    contract: String,
}

impl WriterBrief<'_> {
    pub fn is_empty(&self) -> bool {
        self.directions_by_actor.is_empty()
            && self.direction_openings.is_empty()
            && self.suspended_directions.is_empty()
            && self.replaced_actors.is_empty()
            && self.optional_setups.is_empty()
            && self.payoff.is_none()
            && self.payoff_opening.is_none()
            && self.comedy_beat.is_none()
            && self.activity_coupling.is_none()
            && self.proposal_rejections.is_empty()
    }
}

/// Protected drama boundaries for repetition review (excludes Writer `contract` and archival suspension/replacement notices).
#[derive(Serialize)]
pub struct RepetitionBrief<'a> {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    directions_by_actor: Vec<ActorDirection<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    direction_openings: Vec<ComedyOpeningBrief<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    optional_setups: Vec<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    payoff: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    payoff_opening: Option<PayoffOpeningBrief<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    comedy_beat: Option<ComedyBeatBrief<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    activity_coupling: Option<&'a ActivityCoupling>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    proposal_rejections: Vec<crate::components::planning::proposals::WriterFeedbackView<'a>>,
}

impl RepetitionBrief<'_> {
    pub fn is_empty(&self) -> bool {
        self.directions_by_actor.is_empty()
            && self.direction_openings.is_empty()
            && self.optional_setups.is_empty()
            && self.payoff.is_none()
            && self.payoff_opening.is_none()
            && self.comedy_beat.is_none()
            && self.activity_coupling.is_none()
            && self.proposal_rejections.is_empty()
    }
}

impl DramaState {
    fn suspended(d: &Direction) -> bool {
        d.core.status == Status::Paused
    }
    fn writer_active_owners(&self, turn: usize) -> std::collections::BTreeSet<&str> {
        let mut active_owners = std::collections::BTreeSet::new();
        for d in self.directions().filter(|d| !Self::suspended(d)) {
            active_owners.insert(d.core.id.as_str());
        }
        for h in self.creative.proposed_setups_at(turn) {
            active_owners.insert(h.id.as_str());
        }
        if let Some(p) = &self.creative.selected_payoff {
            active_owners.insert(p.hook_id.as_str());
        }
        if let Some(b) = &self.creative.selected_comedy_beat {
            active_owners.insert(b.id.as_str());
            if let crate::components::planning::drama::events::StandaloneComedyKind::Escalation {
                gag_id,
            } = &b.kind
            {
                active_owners.insert(gag_id.as_str());
            }
        }
        if let Some(env) = &self.creative.selected_environment {
            active_owners.insert(env.id.as_str());
        }
        if let Some(wish) = &self.creative.selected_wish {
            active_owners.insert(wish.wish_id.as_str());
        }
        active_owners
    }
    fn projected_actor_directions(&self, turn: usize) -> Vec<ActorDirection<'_>> {
        self.directions()
            .filter(|d| !Self::suspended(d))
            .flat_map(|d| {
                d.core.selections.iter().map(move |s| {
                    let new = d.core.created_turn == turn;
                    ActorDirection {
                        actor: &s.actor,
                        new,
                        facet: FacetBrief::from(&s.facet),
                        realization: &s.realization,
                        characterization: s
                            .characterization
                            .as_ref()
                            .map(|c| c.characterization.as_str()),
                        stays_in: if new { s.stays_in.as_deref() } else { None },
                    }
                })
            })
            .collect()
    }
    fn projected_direction_openings(&self) -> Vec<ComedyOpeningBrief<'_>> {
        self.directions()
            .filter(|d| !Self::suspended(d))
            .filter_map(|d| d.pending_opening().map(ComedyOpeningBrief::from))
            .collect()
    }
    fn projected_comedy_beat(&self) -> Option<ComedyBeatBrief<'_>> {
        self.creative
            .selected_comedy_beat
            .as_ref()
            .map(|b| ComedyBeatBrief {
                kind: match b.kind {
                    crate::components::planning::drama::events::StandaloneComedyKind::Reactive => {
                        "reactive"
                    }
                    crate::components::planning::drama::events::StandaloneComedyKind::Escalation {
                        ..
                    } => "escalation",
                },
                mode: b.opening.mode,
                buildup: &b.opening.buildup,
                punch: &b.opening.punch,
                aftershock: b.opening.aftershock.as_deref(),
                new_details: &b.opening.new_details,
                actors: &b.opening.actors,
                unresolved: &b.opening.unresolved,
            })
    }
    fn raw_writer_brief(&self, turn: usize) -> RawWriterBrief<'_> {
        let active_owners = self.writer_active_owners(turn);
        let directions_by_actor = self.projected_actor_directions(turn);
        let direction_openings = self.projected_direction_openings();
        let suspended_directions: Vec<Vec<&str>> = self
            .directions()
            .filter(|d| Self::suspended(d))
            .map(|d| d.core.selections.iter().map(|s| s.actor.as_str()).collect())
            .collect();
        let replaced_actors: Vec<&str> = self.replaced.iter().map(|r| r.actor.as_str()).collect();
        let optional_setups: Vec<&str> = self
            .creative
            .proposed_setups_at(turn)
            .map(|h| h.proposal.detail.as_str())
            .collect();
        let payoff = self
            .creative
            .selected_payoff
            .as_ref()
            .and_then(|p| self.creative.hooks.iter().find(|h| h.id == p.hook_id))
            .map(|h| h.proposal.detail.as_str());
        let payoff_opening = self
            .creative
            .selected_payoff
            .as_ref()
            .map(|p| PayoffOpeningBrief::from(&p.opening));
        let comedy_beat = self.projected_comedy_beat();
        let activity_coupling = self.activity_coupling.as_ref().filter(|a| a.strong_coupling);
        let proposal_rejections = crate::components::planning::proposals::writer_feedback_input(
            &self.creative.proposal_rejections,
            turn,
            &active_owners,
        );
        RawWriterBrief {
            directions_by_actor,
            direction_openings,
            suspended_directions,
            replaced_actors,
            optional_setups,
            payoff,
            payoff_opening,
            comedy_beat,
            activity_coupling,
            proposal_rejections,
        }
    }
    pub fn has_writer_projection(&self, turn: usize) -> bool {
        !self.raw_writer_brief(turn).is_empty()
    }
    pub fn writer_projection(
        &self,
        turn: usize,
        contracts: &DramaWriterContracts,
    ) -> Option<WriterBrief<'_>> {
        let raw = self.raw_writer_brief(turn);
        (!raw.is_empty()).then(|| raw.into_brief(contracts))
    }
    pub(crate) fn writer_projection_optional(
        &self,
        turn: usize,
        contracts: Option<&DramaWriterContracts>,
    ) -> crate::components::error::Result<Option<WriterBrief<'_>>> {
        let raw = self.raw_writer_brief(turn);
        if raw.is_empty() {
            return Ok(None);
        }
        let contracts = contracts.ok_or_else(|| {
            crate::components::error::Error::InvalidConfiguration(
                "missing drama writer_contracts for active drama projection".into(),
            )
        })?;
        Ok(Some(raw.into_brief(contracts)))
    }
    pub fn repetition_projection(&self, turn: usize) -> Option<RepetitionBrief<'_>> {
        let active_owners = self.writer_active_owners(turn);
        let brief = RepetitionBrief {
            directions_by_actor: self.projected_actor_directions(turn),
            direction_openings: self.projected_direction_openings(),
            optional_setups: self
                .creative
                .proposed_setups_at(turn)
                .map(|h| h.proposal.detail.as_str())
                .collect(),
            payoff: self
                .creative
                .selected_payoff
                .as_ref()
                .and_then(|p| self.creative.hooks.iter().find(|h| h.id == p.hook_id))
                .map(|h| h.proposal.detail.as_str()),
            payoff_opening: self
                .creative
                .selected_payoff
                .as_ref()
                .map(|p| PayoffOpeningBrief::from(&p.opening)),
            comedy_beat: self.projected_comedy_beat(),
            activity_coupling: self.activity_coupling.as_ref().filter(|a| a.strong_coupling),
            proposal_rejections: crate::components::planning::proposals::writer_feedback_input(
                &self.creative.proposal_rejections,
                turn,
                &active_owners,
            ),
        };
        (!brief.is_empty()).then_some(brief)
    }
}

struct RawWriterBrief<'a> {
    directions_by_actor: Vec<ActorDirection<'a>>,
    direction_openings: Vec<ComedyOpeningBrief<'a>>,
    suspended_directions: Vec<Vec<&'a str>>,
    replaced_actors: Vec<&'a str>,
    optional_setups: Vec<&'a str>,
    payoff: Option<&'a str>,
    payoff_opening: Option<PayoffOpeningBrief<'a>>,
    comedy_beat: Option<ComedyBeatBrief<'a>>,
    activity_coupling: Option<&'a ActivityCoupling>,
    proposal_rejections: Vec<crate::components::planning::proposals::WriterFeedbackView<'a>>,
}

impl<'a> RawWriterBrief<'a> {
    fn is_empty(&self) -> bool {
        self.directions_by_actor.is_empty()
            && self.direction_openings.is_empty()
            && self.suspended_directions.is_empty()
            && self.replaced_actors.is_empty()
            && self.optional_setups.is_empty()
            && self.payoff.is_none()
            && self.payoff_opening.is_none()
            && self.comedy_beat.is_none()
            && self.activity_coupling.is_none()
            && self.proposal_rejections.is_empty()
    }

    fn into_brief(self, contracts: &DramaWriterContracts) -> WriterBrief<'a> {
        let contract = build_conditional_writer_contract(
            &self.directions_by_actor,
            !self.suspended_directions.is_empty() || !self.replaced_actors.is_empty(),
            contracts,
        );
        WriterBrief {
            directions_by_actor: self.directions_by_actor,
            direction_openings: self.direction_openings,
            suspended_directions: self.suspended_directions,
            replaced_actors: self.replaced_actors,
            optional_setups: self.optional_setups,
            payoff: self.payoff,
            payoff_opening: self.payoff_opening,
            comedy_beat: self.comedy_beat,
            activity_coupling: self.activity_coupling,
            proposal_rejections: self.proposal_rejections,
            contract,
        }
    }
}

fn build_conditional_writer_contract(
    directions_by_actor: &[ActorDirection<'_>],
    has_suspended_or_replaced: bool,
    contracts: &DramaWriterContracts,
) -> String {
    use crate::components::planning::drama::realization::Scale;
    let mut contract = String::new();
    if directions_by_actor.is_empty() {
        contract.push_str(&contracts.base_without_directions);
    } else {
        contract.push_str(&contracts.base_with_directions);
        if directions_by_actor
            .iter()
            .any(|d| d.new && d.stays_in.is_some())
        {
            contract.push_str(&contracts.stays_in);
        }
        if directions_by_actor
            .iter()
            .any(|d| d.new && d.realization.scale == Scale::SingleBeat)
        {
            contract.push_str(&contracts.new_single_beat);
        }
        if directions_by_actor
            .iter()
            .any(|d| d.new && d.realization.scale == Scale::MultiBeat)
        {
            contract.push_str(&contracts.new_multi_beat);
        }
        if directions_by_actor
            .iter()
            .any(|d| !d.new && d.realization.scale == Scale::SingleBeat)
        {
            contract.push_str(&contracts.old_single_beat);
        }
    }
    if has_suspended_or_replaced {
        contract.push_str(&contracts.suspended_or_replaced);
    }
    contract
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::planning::drama::events::{
        ComedyBeatMode, ComedyOpening, RunningGag, RunningGagOrigin, RunningGagStatus,
        SelectedComedyBeat, StandaloneComedyKind,
    };

    fn drama_writer_contracts() -> DramaWriterContracts {
        static CONTRACTS: std::sync::OnceLock<DramaWriterContracts> = std::sync::OnceLock::new();
        CONTRACTS
            .get_or_init(|| {
                crate::components::planning::config::file::PlanningConfigFile::parse(include_str!(
                    concat!(env!("CARGO_MANIFEST_DIR"), "/planning.toml")
                ))
                .unwrap()
                .resolve(std::path::Path::new(env!("CARGO_MANIFEST_DIR")))
                .unwrap()
                .unwrap()
                .writer_contracts()
                .drama
                .expect("tracked planning.toml declares drama writer contracts")
            })
            .clone()
    }

    #[test]
    fn writer_projection_strips_gag_premise_and_internal_counters() {
        let mut state = DramaState::default();
        state.creative.selected_comedy_beat = Some(SelectedComedyBeat {
            id: "beat-1".into(),
            kind: StandaloneComedyKind::Escalation {
                gag_id: "gag-1".into(),
            },
            opening: ComedyOpening {
                mode: ComedyBeatMode::Closing,
                buildup: "escalate buildup".into(),
                punch: "punch".into(),
                aftershock: None,
                new_details: vec![],
                actors: vec!["a".into(), "b".into()],
                selection_actors: vec!["a".into(), "b".into()],
                unresolved: "done".into(),
                gag_premise: Some("secret premise".into()),
            },
        });
        state.creative.running_gag = Some(RunningGag {
            id: "gag-1".into(),
            origin: RunningGagOrigin::ReactiveComedy,
            premise: "secret premise".into(),
            actors: vec!["a".into(), "b".into()],
            current_beat: 2,
            prior_beats: vec!["b1".into(), "b2".into()],
            pending_beat_review: true,
            pending_resolution: true,
            status: RunningGagStatus::Active,
            end_reason: None,
            source_turn: 1,
        });
        let contracts = drama_writer_contracts();
        let value = serde_json::to_value(state.writer_projection(3, &contracts)).unwrap();
        assert!(value["comedy_beat"].is_object());
        assert_eq!(value["comedy_beat"]["kind"], "escalation");
        assert_eq!(value["comedy_beat"]["mode"], "closing");
        assert_eq!(value["comedy_beat"]["buildup"], "escalate buildup");
        assert_eq!(value["comedy_beat"]["punch"], "punch");
        assert!(value["comedy_beat"].get("aftershock").is_none());
        assert!(value["comedy_beat"].get("setup").is_none());
        assert!(value["comedy_beat"].get("foil_or_ally").is_none());
        assert!(value["comedy_beat"].get("key_line").is_none());
        assert!(value["comedy_beat"].get("new_details").is_none());
        assert!(value["comedy_beat"].get("closing_beat").is_none());
        assert!(value["comedy_beat"].get("comic_mechanism").is_none());
        assert!(value["comedy_beat"].get("sample_line").is_none());
        assert!(value["comedy_beat"].get("gag_premise").is_none());
        assert!(value["comedy_beat"].get("gag_id").is_none());
        assert!(value.get("running_gag").is_none());
        assert!(value.get("current_beat").is_none());
        assert!(value.get("prior_beats").is_none());
    }

    #[test]
    fn writer_projection_strips_backend_hook_event_facet_coupling_and_stale_rejection_metadata() {
        use crate::components::planning::{
            characterization::Chosen,
            drama::{
                Direction, DirectionCore, Impact, SelectedFacet, Selection,
                events::{
                    Citation, Hook, HookCandidate, HookStatus, Opening,
                    SelectedPayoff,
                },
                realization::{Realization, Relationship, Scale},
            },
            proposals::{
                Proposal, ProposalContent, ProposalRejection, RejectionRecord, RejectionScope,
            },
        };

        let mut state = DramaState {
            activity_coupling: Some(ActivityCoupling {
                current_step: "WEAK_STEP_SHOULD_HIDE".into(),
                strong_coupling: false,
            }),
            ..DramaState::default()
        };
        let facet = SelectedFacet {
            id: "secret_facet_slug".into(),
            characters: vec!["a".into(), "b".into(), "c".into()],
            description: "FACET_DESC".into(),
            boundary: Some("FACET_BOUNDARY".into()),
            impact: Impact::SingleOrMultiBeat,
        };
        state.directions.push(Direction {
            core: DirectionCore {
                id: "secret-live-dir".into(),
                selections: vec![Selection {
                    actor: "a".into(),
                    facet: facet.clone(),
                    characterization: Some(Chosen {
                        id: "secret:char:id".into(),
                        characterization: "CHAR_TEXT".into(),
                    }),
                    stays_in: Some("客厅".into()),
                    realization: Realization {
                        scale: Scale::SingleBeat,
                        relationship: Relationship::Solo,
                    },
                }],
                created_turn: 4,
                created_at: "2026-09-03T12:00:00+09:00".into(),
                status: Status::Pending,
                evidence: vec![],
                reason: "drawn".into(),
            },
            opening: Some(ComedyOpening {
                mode: ComedyBeatMode::Closing,
                buildup: "comedy buildup".into(),
                punch: "punchline".into(),
                aftershock: None,
                new_details: vec![],
                actors: vec!["a".into()],
                selection_actors: vec!["a".into()],
                unresolved: "done".into(),
                gag_premise: None,
            }),
        });
        state.directions.push(Direction {
            core: DirectionCore {
                id: "secret-paused-dir".into(),
                selections: vec![Selection {
                    actor: "b".into(),
                    facet,
                    characterization: None,
                    stays_in: None,
                    realization: Realization {
                        scale: Scale::SingleBeat,
                        relationship: Relationship::Solo,
                    },
                }],
                created_turn: 2,
                created_at: "2026-09-03T11:50:00+09:00".into(),
                status: Status::Paused,
                evidence: vec![],
                reason: "paused".into(),
            },
            opening: None,
        });
        state.creative.hooks.push(Hook {
            id: "hook-setup-4".into(),
            proposal: HookCandidate {
                detail: "SETUP_DETAIL".into(),
                existing_evidence: None,
                earliest_time: Some("2026-09-03T13:00:00+09:00".into()),
            },
            status: HookStatus::Proposed,
            evidence: vec![],
            ready_since: None,
            payoff_backoff_until_turn: Some(9),
            payoff_miss_count: 1,
            created_turn: 4,
            created_at: "2026-09-03T11:55:00+09:00".into(),
        });
        state.creative.hooks.push(Hook {
            id: "hook-payoff-2".into(),
            proposal: HookCandidate {
                detail: "PAYOFF_DETAIL".into(),
                existing_evidence: Some(Citation { turn: 2 }),
                earliest_time: None,
            },
            status: HookStatus::Ready,
            evidence: vec![Citation { turn: 2 }],
            ready_since: Some(3),
            payoff_backoff_until_turn: Some(4),
            payoff_miss_count: 1,
            created_turn: 2,
            created_at: "2026-09-03T11:50:00+09:00".into(),
        });
        state.creative.selected_payoff = Some(SelectedPayoff {
            hook_id: "hook-payoff-2".into(),
            opening: Opening {
                beginning: "PAYOFF_BEGINNING".into(),
                new_details: vec!["PAYOFF_NEW_DETAIL".into()],
                actors: vec!["a".into()],
                selection_actors: vec!["a".into()],
                unresolved: "PAYOFF_UNRESOLVED".into(),
            },
        });
        state.creative.proposal_rejections = vec![
            RejectionRecord {
                turn: 1,
                sources: vec!["audit:stale".into()],
                rejection: ProposalRejection {
                    proposal_ref: "payoff:dead-hook:turn-1".into(),
                    scope: RejectionScope::CurrentProposal,
                    faulty_premise: "STALE_PREMISE".into(),
                    basis: "STALE_BASIS".into(),
                },
                original: Proposal {
                    reference: "payoff:dead-hook:turn-1".into(),
                    content: ProposalContent::Payoff {
                        hook_id: "dead-hook".into(),
                        opening: Opening {
                            beginning: "old".into(),
                            new_details: vec![],
                            actors: vec!["a".into()],
                            selection_actors: vec!["a".into()],
                            unresolved: "old".into(),
                        },
                    },
                },
            },
            RejectionRecord {
                turn: 3,
                sources: vec!["SECRET_AUDIT_SOURCE".into()],
                rejection: ProposalRejection {
                    proposal_ref: "payoff:hook-payoff-2:turn-3".into(),
                    scope: RejectionScope::CurrentProposal,
                    faulty_premise: "ACTIVE_HOOK_PREMISE".into(),
                    basis: "ACTIVE_HOOK_BASIS".into(),
                },
                original: Proposal {
                    reference: "payoff:hook-payoff-2:turn-3".into(),
                    content: ProposalContent::Payoff {
                        hook_id: "hook-payoff-2".into(),
                        opening: Opening {
                            beginning: "old".into(),
                            new_details: vec![],
                            actors: vec!["a".into()],
                            selection_actors: vec!["a".into()],
                            unresolved: "old".into(),
                        },
                    },
                },
            },
        ];

        let contracts = drama_writer_contracts();
        let value = serde_json::to_value(state.writer_projection(4, &contracts)).unwrap();
        let text = value.to_string();

        // Expected factual & creative guidance remains visible.
        assert_eq!(value["directions_by_actor"][0]["facet"]["description"], "FACET_DESC");
        assert_eq!(value["directions_by_actor"][0]["facet"]["boundary"], "FACET_BOUNDARY");
        assert_eq!(value["directions_by_actor"][0]["characterization"], "CHAR_TEXT");
        assert!(value["directions_by_actor"][0].get("opening").is_none());
        assert_eq!(value["direction_openings"][0]["buildup"], "comedy buildup");
        assert_eq!(value["direction_openings"][0]["punch"], "punchline");
        assert_eq!(value["suspended_directions"], serde_json::json!([["b"]]));
        assert_eq!(value["optional_setups"], serde_json::json!(["SETUP_DETAIL"]));
        assert_eq!(value["payoff"], serde_json::json!("PAYOFF_DETAIL"));
        assert_eq!(value["payoff_opening"]["beginning"], "PAYOFF_BEGINNING");
        assert_eq!(value["proposal_rejections"].as_array().unwrap().len(), 1);
        assert_eq!(value["proposal_rejections"][0]["faulty_premise"], "ACTIVE_HOOK_PREMISE");
        assert!(value.get("activity_coupling").is_none());
        assert!(value.get("actual_events").is_none());
        assert!(value.get("paused_events").is_none());

        // Backend metadata, event ledger summaries, IDs, conditions, weak coupling, and stale rejections stay stripped.
        for forbidden in [
            "secret_facet_slug",
            "secret:char:id",
            "secret-live-dir",
            "secret-paused-dir",
            "secret_event_id",
            "secret-source-dir",
            "EVENT_CAUSE",
            "EVENT_MATTER",
            "EVENT_CHANGE",
            "EVENT_UNRESOLVED",
            "actual_events",
            "paused_events",
            "SECRET_SETUP_TRIGGER",
            "SECRET_PAYOFF_TRIGGER",
            "WEAK_STEP_SHOULD_HIDE",
            "STALE_PREMISE",
            "SECRET_AUDIT_SOURCE",
            "payoff_backoff_until_turn",
            "payoff_miss_count",
            "ready_since",
            "trigger_window",
            "selection_actors",
            "source_direction",
            "proposal_ref",
            "direction_id",
            "characters",
            "impact",
        ] {
            assert!(
                !text.contains(forbidden),
                "WriterBrief unexpectedly contains {forbidden}: {text}"
            );
        }

        // Strong coupling IS projected when active.
        state.activity_coupling.as_mut().unwrap().strong_coupling = true;
        let strong_value = serde_json::to_value(state.writer_projection(4, &contracts)).unwrap();
        assert_eq!(strong_value["activity_coupling"]["strong_coupling"], true);
        assert_eq!(
            strong_value["activity_coupling"]["current_step"],
            "WEAK_STEP_SHOULD_HIDE"
        );
    }

    #[test]
    fn writer_projection_omits_empty_state_and_assembles_conditional_contract_clauses() {
        use crate::components::planning::drama::{
            Direction, DirectionCore, Impact, SelectedFacet, Selection,
            realization::{Realization, Relationship, Scale},
        };
        let contracts = drama_writer_contracts();
        let empty = DramaState::default();
        assert!(empty.writer_projection(1, &contracts).is_none());

        let make_dir = |id: &str,
                        actor: &str,
                        created_turn: usize,
                        status: Status,
                        scale: Scale,
                        stays: Option<&str>| Direction {
            core: DirectionCore {
                id: id.into(),
                created_turn,
                created_at: "2026-09-05T10:00:00+09:00".into(),
                reason: "r".into(),
                status,
                evidence: vec![],
                selections: vec![Selection {
                    actor: actor.into(),
                    facet: SelectedFacet {
                        id: "f".into(),
                        characters: vec![actor.into()],
                        impact: Impact::SingleOrMultiBeat,
                        description: "desc".into(),
                        boundary: None,
                    },
                    realization: Realization {
                        scale,
                        relationship: Relationship::Solo,
                    },
                    characterization: None,
                    stays_in: stays.map(str::to_owned),
                }],
            },
            opening: None,
        };

        // New single_beat without stays_in or suspended/replaced: only matching clauses appear.
        let mut single_only = DramaState::default();
        single_only
            .directions
            .push(make_dir("d1", "a", 3, Status::Pending, Scale::SingleBeat, None));
        let single_json =
            serde_json::to_value(single_only.writer_projection(3, &contracts)).unwrap();
        let c1 = single_json["contract"].as_str().unwrap();
        assert!(c1.contains(&contracts.base_with_directions));
        assert!(c1.contains(&contracts.new_single_beat));
        assert!(!c1.contains(&contracts.stays_in));
        assert!(!c1.contains(&contracts.new_multi_beat));
        assert!(!c1.contains(&contracts.old_single_beat));
        assert!(!c1.contains(&contracts.suspended_or_replaced));

        // New multi_beat with stays_in + old single_beat + suspended direction: all matching clauses appear.
        let mut mixed = DramaState::default();
        mixed
            .directions
            .push(make_dir("d1", "a", 4, Status::Pending, Scale::MultiBeat, Some("客厅")));
        mixed
            .directions
            .push(make_dir("d2", "b", 2, Status::Pending, Scale::SingleBeat, None));
        mixed
            .directions
            .push(make_dir("d3", "c", 1, Status::Paused, Scale::SingleBeat, None));
        let mixed_json = serde_json::to_value(mixed.writer_projection(4, &contracts)).unwrap();
        let c2 = mixed_json["contract"].as_str().unwrap();
        assert!(c2.contains(&contracts.base_with_directions));
        assert!(c2.contains(&contracts.stays_in));
        assert!(c2.contains(&contracts.new_multi_beat));
        assert!(c2.contains(&contracts.old_single_beat));
        assert!(c2.contains(&contracts.suspended_or_replaced));
        assert!(!c2.contains(&contracts.new_single_beat));
    }
}
