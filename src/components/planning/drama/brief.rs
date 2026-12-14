//! Model projections exclude sampling pools and legacy progress fields by construction.
use super::{ActivityCoupling, Direction, DramaState, Evidence, SelectedFacet, Status};
use crate::components::planning::drama::events::ComedyOpening;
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
pub struct PayoffBrief<'a> {
    premise: &'a str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    evidence_turns_ago: Vec<usize>,
}

#[derive(Serialize)]
pub struct ComedyOpeningBrief<'a> {
    mode: crate::components::planning::drama::events::ComedyBeatMode,
    buildup: &'a str,
    punch: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    aftershock: Option<&'a str>,
    actors: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    unresolved: Option<&'a str>,
}
impl<'a> From<&'a ComedyOpening> for ComedyOpeningBrief<'a> {
    fn from(o: &'a ComedyOpening) -> Self {
        Self {
            mode: o.mode,
            buildup: &o.buildup,
            punch: &o.punch,
            aftershock: o.aftershock.as_deref(),
            actors: &o.actors,
            unresolved: o.unresolved.as_deref(),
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
    actors: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    unresolved: Option<&'a str>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    payoff: Option<PayoffBrief<'a>>,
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
            && self.payoff.is_none()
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
    #[serde(skip_serializing_if = "Option::is_none")]
    payoff: Option<&'a str>,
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
            && self.payoff.is_none()
            && self.comedy_beat.is_none()
            && self.activity_coupling.is_none()
            && self.proposal_rejections.is_empty()
    }
}

impl DramaState {
    fn suspended(d: &Direction) -> bool {
        d.core.status == Status::Paused
    }
    fn writer_active_owners(&self) -> std::collections::BTreeSet<&str> {
        let mut active_owners = std::collections::BTreeSet::new();
        for d in self.directions().filter(|d| !Self::suspended(d)) {
            active_owners.insert(d.core.id.as_str());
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
    fn selected_payoff_hook(&self) -> Option<&super::events::Hook> {
        let sel = self.creative.selected_payoff.as_ref()?;
        self.creative.hooks.iter().find(|h| h.id == sel.hook_id)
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
                actors: &b.opening.actors,
                unresolved: b.opening.unresolved.as_deref(),
            })
    }
    fn raw_writer_brief(&self, turn: usize) -> RawWriterBrief<'_> {
        let active_owners = self.writer_active_owners();
        let directions_by_actor = self.projected_actor_directions(turn);
        let direction_openings = self.projected_direction_openings();
        let suspended_directions: Vec<Vec<&str>> = self
            .directions()
            .filter(|d| Self::suspended(d))
            .map(|d| d.core.selections.iter().map(|s| s.actor.as_str()).collect())
            .collect();
        let replaced_actors: Vec<&str> = self.replaced.iter().map(|r| r.actor.as_str()).collect();
        let payoff = self.selected_payoff_hook().map(|hook| PayoffBrief {
            premise: &hook.detail,
            // Native Writer history contains conversation pairs without absolute turn labels.
            evidence_turns_ago: hook
                .evidence
                .iter()
                .filter_map(|c| turn.checked_sub(c.turn))
                .filter(|distance| *distance > 0)
                .collect(),
        });
        let comedy_beat = self.projected_comedy_beat();
        let activity_coupling = self
            .activity_coupling
            .as_ref()
            .filter(|a| a.strong_coupling);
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
            payoff,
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
        let active_owners = self.writer_active_owners();
        let brief = RepetitionBrief {
            directions_by_actor: self.projected_actor_directions(turn),
            direction_openings: self.projected_direction_openings(),
            payoff: self.selected_payoff_hook().map(|hook| hook.detail.as_str()),
            comedy_beat: self.projected_comedy_beat(),
            activity_coupling: self
                .activity_coupling
                .as_ref()
                .filter(|a| a.strong_coupling),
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
    payoff: Option<PayoffBrief<'a>>,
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
            && self.payoff.is_none()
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
            payoff: self.payoff,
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
#[path = "brief_tests.rs"]
mod tests;
