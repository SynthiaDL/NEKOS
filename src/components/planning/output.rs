use crate::components::planning::drama::AppearanceBatch;
use crate::components::planning::drama::InterventionAssessment;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
// Structured world-planning results and their model-facing projections.
/// Structured planning data, kept separate from prompt formatting throughout review.
#[derive(Debug, Clone)]
pub struct WorldInputs {
    background: crate::components::planning::background::BackgroundUpdate,
    timing: Option<TimingContract>,
}
#[derive(Debug, Clone)]
pub struct TimingContract {
    previous_time: String,
    narrative_start: String,
}
impl WorldInputs {
    pub fn from_background(
        background: crate::components::planning::background::BackgroundUpdate,
    ) -> Self {
        Self {
            background,
            timing: None,
        }
    }
    #[must_use]
    pub fn with_timing(mut self, previous_time: &str, narrative_start: &str) -> Self {
        self.timing = Some(TimingContract {
            previous_time: previous_time.to_owned(),
            narrative_start: narrative_start.to_owned(),
        });
        self
    }
    pub fn background(&self) -> &crate::components::planning::background::BackgroundUpdate {
        &self.background
    }
    pub fn timing(&self) -> Option<&TimingContract> {
        self.timing.as_ref()
    }
}
impl TimingContract {
    pub fn previous_time(&self) -> &str {
        &self.previous_time
    }
    pub fn narrative_start(&self) -> &str {
        &self.narrative_start
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
// Merge of independent planning results, accepted atomically.
pub struct WorldPlanningUpdate {
    pub background: crate::components::planning::background::BackgroundUpdate,
    pub drama: Option<InterventionAssessment>,
    pub appearances: Vec<AppearanceBatch>,
}

/// Writer-facing visible background change without internal `perception_basis` justification.
#[derive(Serialize)]
pub struct VisibleChangeBrief<'a> {
    pub actor: &'a str,
    pub observation: &'a str,
}

impl<'a> From<&'a super::background::Perceptible> for VisibleChangeBrief<'a> {
    fn from(change: &'a super::background::Perceptible) -> Self {
        Self {
            actor: &change.actor,
            observation: &change.observation,
        }
    }
}

fn is_empty_slice<T>(slice: &[T]) -> bool {
    slice.is_empty()
}

/// Writer-facing contract strings resolved from checked planning configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct WriterContracts {
    pub facet_comedy: Option<super::drama::events::FacetComedyWriterContracts>,
    pub reactive_comedy: Option<String>,
    pub running_gag: Option<super::drama::events::ComedyEscalationConfig>,
    pub drama: Option<super::drama::brief::DramaWriterContracts>,
    pub environment: Option<super::drama::events::EnvironmentConfig>,
    pub wish: Option<super::drama::events::WishWriterContracts>,
    pub relationship: Option<String>,
}

/// One turn's first-beat comedy opportunity for Writing, paired with its proximal contract.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ComedyOpportunityView<'a> {
    Reactive {
        interaction_targets: &'a [String],
        contract: &'a str,
    },
    Facet {
        actors: &'a [String],
        single_beat: bool,
        contract: &'a str,
    },
}

/// Facts and dramatic opportunities intentionally made available to Writing.
#[derive(Serialize)]
pub struct WritingView<'a> {
    pub foreground: &'a [String],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub visible_changes: Vec<VisibleChangeBrief<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drama_directions: Option<super::drama::brief::WriterBrief<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relationship_characterization: Option<RelationshipView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comedy_opportunity: Option<ComedyOpportunityView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub running_gag: Option<super::designer::RunningGagBrief<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment_opportunity: Option<EnvironmentOpportunity<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment_proposal: Option<EnvironmentView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wish_proposal: Option<WishView<'a>>,
}

/// One turn's character wish proposal for Writing, stripping internal `id`/`facet_id`.
#[derive(Serialize)]
pub struct WishView<'a> {
    pub owner: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preferred_partner: Option<&'a str>,
    pub surface_mode: super::drama::events::WishSurfaceMode,
    pub wish: &'a str,
    pub contract: &'a str,
}

impl<'a> WishView<'a> {
    pub fn from_wish(
        wish: &'a super::drama::events::CharacterWish,
        surface_mode: super::drama::events::WishSurfaceMode,
        contracts: &'a super::drama::events::WishWriterContracts,
    ) -> Self {
        let contract = match surface_mode {
            super::drama::events::WishSurfaceMode::ActNow => contracts.act_now.as_str(),
            super::drama::events::WishSurfaceMode::MentionAhead => {
                contracts.mention_ahead.as_str()
            }
        };
        Self {
            owner: &wish.owner,
            preferred_partner: wish.preferred_partner.as_deref(),
            surface_mode,
            wish: &wish.wish,
            contract,
        }
    }
}

fn current_wish_view<'a>(
    drama: Option<&'a super::drama::DramaState>,
    contracts: Option<&'a super::drama::events::WishWriterContracts>,
) -> crate::Result<Option<WishView<'a>>> {
    let Some(creative) = drama.map(|d| &d.creative) else {
        return Ok(None);
    };
    let Some(sel) = creative.selected_wish.as_ref() else {
        return Ok(None);
    };
    let Some(wish) = creative.wishes.iter().find(|w| w.id == sel.wish_id) else {
        return Ok(None);
    };
    let contracts = contracts.ok_or_else(|| {
        crate::components::error::Error::InvalidConfiguration(
            "missing wish writer_contracts for active wish proposal".into(),
        )
    })?;
    Ok(Some(WishView::from_wish(wish, sel.surface_mode, contracts)))
}

#[derive(Serialize)]
pub struct EnvironmentOpportunity<'a> {
    trigger_kind: super::drama::events::EnvironmentTriggerKind,
    creative_goal: &'a str,
    recent_conditions: Vec<&'a str>,
    contract: &'a str,
}

/// One turn's exogenous environment proposal for Writing, without internal tier/id metadata.
#[derive(Serialize)]
pub struct EnvironmentView<'a> {
    pub trigger_kind: super::drama::events::EnvironmentTriggerKind,
    pub condition: &'a str,
    #[serde(skip_serializing_if = "is_empty_slice")]
    pub sensory_details: &'a [String],
    pub contract: &'a str,
}

impl<'a> EnvironmentView<'a> {
    pub fn from_proposal(
        proposal: &'a super::drama::events::SelectedEnvironmentProposal,
        contract: &'a str,
    ) -> Self {
        Self {
            trigger_kind: proposal.trigger_kind,
            condition: &proposal.condition,
            sensory_details: &proposal.sensory_details,
            contract,
        }
    }
}

/// Read-only running gag progression context for repetition review.
#[derive(Serialize)]
pub struct RunningGagRepetitionView<'a> {
    pub id: &'a str,
    pub premise: &'a str,
    pub actors: &'a [String],
    pub next_beat: usize,
    pub closing_beat: bool,
    pub prior_beats: &'a [String],
}

/// Slim relationship intent without Writer's prose contract (for Review and Repetition).
#[derive(Serialize)]
pub struct ReviewRelationshipView<'a> {
    pub actor: &'a str,
    pub counterpart: &'a str,
    pub characterization: &'a str,
}

impl<'a> From<&'a super::relationship::Choice> for ReviewRelationshipView<'a> {
    fn from(choice: &'a super::relationship::Choice) -> Self {
        Self {
            actor: &choice.actor,
            counterpart: &choice.counterpart,
            characterization: &choice.characterization,
        }
    }
}

/// Slim environment proposal without Writer's prose contract (for Repetition).
#[derive(Serialize)]
pub struct RepetitionEnvironmentView<'a> {
    pub trigger_kind: super::drama::events::EnvironmentTriggerKind,
    pub condition: &'a str,
    #[serde(skip_serializing_if = "is_empty_slice")]
    pub sensory_details: &'a [String],
}

impl<'a> From<&'a super::drama::events::SelectedEnvironmentProposal>
    for RepetitionEnvironmentView<'a>
{
    fn from(proposal: &'a super::drama::events::SelectedEnvironmentProposal) -> Self {
        Self {
            trigger_kind: proposal.trigger_kind,
            condition: &proposal.condition,
            sensory_details: &proposal.sensory_details,
        }
    }
}

/// Slim wish proposal without Writer's prose contract (for Repetition).
#[derive(Serialize)]
pub struct RepetitionWishView<'a> {
    pub owner: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preferred_partner: Option<&'a str>,
    pub surface_mode: super::drama::events::WishSurfaceMode,
    pub wish: &'a str,
}

/// Protected creative boundaries for repetition review (strips Writer contracts and world chrome).
#[derive(Serialize)]
pub struct RepetitionWritingView<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drama_directions: Option<super::drama::brief::RepetitionBrief<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relationship_characterization: Option<ReviewRelationshipView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment_proposal: Option<RepetitionEnvironmentView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wish_proposal: Option<RepetitionWishView<'a>>,
}

impl RepetitionWritingView<'_> {
    pub fn is_empty(&self) -> bool {
        self.drama_directions.is_none()
            && self.relationship_characterization.is_none()
            && self.environment_proposal.is_none()
            && self.wish_proposal.is_none()
    }
}

/// Read-only provenance for repetition review. Directions remain creative requirements;
/// proposal references identify uncommitted implementations, never cancellation authority.
#[derive(Serialize)]
pub struct RepetitionView<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub writing: Option<RepetitionWritingView<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub proposals: Vec<super::proposals::ProposalReferenceView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_running_gag: Option<RunningGagRepetitionView<'a>>,
}
impl RepetitionView<'_> {
    pub fn is_empty(&self) -> bool {
        self.writing.is_none()
            && self.proposals.is_empty()
            && self.active_running_gag.is_none()
    }
    pub fn references(&self) -> Vec<&str> {
        self.proposals.iter().map(|p| p.reference).collect()
    }
    pub fn pending_opening_references(&self) -> Vec<&str> {
        self.proposals
            .iter()
            .filter(|p| {
                matches!(
                    p.kind,
                    super::proposals::ProposalKind::Payoff
                        | super::proposals::ProposalKind::ComedyEscalation
                        | super::proposals::ProposalKind::Environment
                        | super::proposals::ProposalKind::Wish
                )
            })
            .map(|p| p.reference)
            .collect()
    }
}

/// One turn's relationship intent, without probability counters or recognition diagnostics.
#[derive(Serialize)]
pub struct RelationshipView<'a> {
    actor: &'a str,
    counterpart: &'a str,
    characterization: &'a str,
    contract: &'a str,
}

impl<'a> RelationshipView<'a> {
    pub fn from_choice(choice: &'a super::relationship::Choice, contract: &'a str) -> Self {
        Self {
            actor: &choice.actor,
            counterpart: &choice.counterpart,
            characterization: &choice.characterization,
            contract,
        }
    }
}

/// Read-only observable world projection for `Options` generation.
/// Strictly excludes off-screen private locations, uncommitted directions,
/// openings, running gags, hooks, payoffs, proposal rejections, and internal pressures/counters.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct OptionsWorldView<'a> {
    pub foreground: &'a [String],
}

/// Authoritative facts and slim creative context intentionally made available to Review.
/// Rejectable current-turn proposals live exclusively in `proposal_catalog`.
#[derive(Serialize)]
pub struct ReviewView<'a> {
    background: super::background::BackgroundStateView<'a>,
    #[serde(skip_serializing_if = "is_empty_slice")]
    visible_changes: &'a [super::background::Perceptible],
    #[serde(skip_serializing_if = "Option::is_none")]
    drama: Option<super::drama::projection::StateView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    relationship_characterization: Option<ReviewRelationshipView<'a>>,
}

impl WorldInputs {
    pub fn writing_view<'a>(
        &'a self,
        snapshot: Option<&'a super::state::PlanningState>,
        turn: usize,
        contracts: &'a WriterContracts,
    ) -> crate::Result<WritingView<'a>> {
        let drama = snapshot.and_then(|s| s.drama.as_ref());
        let drama_directions = drama
            .map(|s| s.writer_projection_optional(turn, contracts.drama.as_ref()))
            .transpose()?
            .flatten();
        let relationship_characterization = snapshot
            .and_then(|s| s.relationships.selection_for_turn(turn))
            .map(|choice| {
                let contract = contracts.relationship.as_deref().ok_or_else(|| {
                    crate::components::error::Error::InvalidConfiguration(
                        "missing relationship writer_contract for active relationship characterization"
                            .into(),
                    )
                })?;
                Ok::<_, crate::Error>(RelationshipView::from_choice(choice, contract))
            })
            .transpose()?;
        let environment_proposal = drama
            .and_then(|d| d.creative.selected_environment.as_ref())
            .map(|proposal| {
                let contract = contracts
                    .environment
                    .as_ref()
                    .and_then(|env| env.writer_contracts.as_ref())
                    .ok_or_else(|| {
                        crate::components::error::Error::InvalidConfiguration(
                            "missing environment writer_contract for active environment proposal"
                                .into(),
                        )
                    })?;
                Ok::<_, crate::Error>(EnvironmentView::from_proposal(proposal, &contract.common))
            })
            .transpose()?;
        let environment_opportunity = drama
            .map(|d| &d.creative)
            .filter(|c| c.selected_environment.is_none())
            .and_then(|c| {
                c.pending_environment_review
                    .as_ref()
                    .map(|pending| (c, pending))
            })
            .filter(|(_, pending)| pending.turn == turn)
            .map(|(creative, pending)| {
                use super::drama::events::EnvironmentTier;
                let config = contracts
                    .environment
                    .as_ref()
                    .filter(|c| c.enabled)
                    .ok_or_else(|| {
                        crate::components::error::Error::InvalidConfiguration(
                            "missing environment writer settings".into(),
                        )
                    })?;
                let rules = config.writer_contracts.as_ref().ok_or_else(|| {
                    crate::components::error::Error::InvalidConfiguration(
                        "missing environment writer contracts".into(),
                    )
                })?;
                let recent = &creative.recent_realized_environments;
                Ok::<_, crate::Error>(EnvironmentOpportunity {
                    trigger_kind: pending.trigger_kind,
                    creative_goal: match pending.departure_tier {
                        EnvironmentTier::Everyday => &rules.everyday,
                        EnvironmentTier::Offbeat => &rules.offbeat,
                    },
                    recent_conditions: crate::components::context::recent_slice(
                        recent,
                        config.dedup_window,
                    )
                    .iter()
                    .map(|item| item.condition.as_str())
                    .collect(),
                    contract: &rules.common,
                })
            })
            .transpose()?;
        let comedy_opportunity = drama
            .and_then(|d| d.creative.comedy_permission.as_ref())
            .map(|permission| match permission {
                super::drama::events::ComedyPermission::Reactive {
                    interaction_targets,
                } => {
                    let contract = contracts.reactive_comedy.as_deref().ok_or_else(|| {
                        crate::components::error::Error::InvalidConfiguration(
                            "missing reactive_comedy writer_contract for active comedy opportunity"
                                .into(),
                        )
                    })?;
                    Ok::<_, crate::Error>(ComedyOpportunityView::Reactive {
                        interaction_targets: interaction_targets.as_slice(),
                        contract,
                    })
                }
                super::drama::events::ComedyPermission::Facet {
                    actors,
                    single_beat,
                } => {
                    let rules = contracts.facet_comedy.as_ref().ok_or_else(|| {
                        crate::components::error::Error::InvalidConfiguration(
                            "missing facet_comedy writer_contracts for active comedy opportunity"
                                .into(),
                        )
                    })?;
                    let contract = if *single_beat {
                        rules.single_beat.as_str()
                    } else {
                        rules.multi_beat.as_str()
                    };
                    Ok::<_, crate::Error>(ComedyOpportunityView::Facet {
                        actors: actors.as_slice(),
                        single_beat: *single_beat,
                        contract,
                    })
                }
            })
            .transpose()?;
        let wish_proposal = current_wish_view(drama, contracts.wish.as_ref())?;
        let running_gag = drama
            .filter(|d| d.creative.selected_comedy_beat.is_none())
            .and_then(|d| d.creative.running_gag.as_ref())
            .filter(|g| {
                g.pending_beat_review && g.status == super::drama::events::RunningGagStatus::Active
            })
            .map(|g| {
                let config = contracts.running_gag.as_ref().ok_or_else(|| {
                    crate::components::error::Error::InvalidModelOutput(
                        "missing running gag writer policy".into(),
                    )
                })?;
                super::designer::running_gag_brief(
                    config,
                    &g.premise,
                    &g.actors,
                    &g.prior_beats,
                    g.pending_resolution,
                )
            })
            .transpose()?;
        Ok(WritingView {
            comedy_opportunity,
            running_gag,
            foreground: &self.background.foreground,
            visible_changes: self
                .background
                .visible
                .iter()
                .map(VisibleChangeBrief::from)
                .collect(),
            drama_directions,
            relationship_characterization,
            environment_opportunity,
            environment_proposal,
            wish_proposal,
        })
    }
}
impl super::state::PlanningState {
    pub fn review_view<'a>(
        &'a self,
        turn: usize,
        visible_changes: &'a [super::background::Perceptible],
    ) -> ReviewView<'a> {
        ReviewView {
            background: self.background.view(),
            visible_changes,
            drama: self
                .drama
                .as_ref()
                .map(|s| s.review_model_view())
                .filter(|d| !d.is_empty()),
            relationship_characterization: self
                .relationships
                .selection_for_turn(turn)
                .map(ReviewRelationshipView::from),
        }
    }

    pub fn repetition_writing_view(&self, turn: usize) -> Option<RepetitionWritingView<'_>> {
        let drama = self.drama.as_ref();
        let wish_proposal = drama.and_then(|d| {
            let sel = d.creative.selected_wish.as_ref()?;
            let wish = d.creative.wishes.iter().find(|w| w.id == sel.wish_id)?;
            Some(RepetitionWishView {
                owner: &wish.owner,
                preferred_partner: wish.preferred_partner.as_deref(),
                surface_mode: sel.surface_mode,
                wish: &wish.wish,
            })
        });
        let view = RepetitionWritingView {
            drama_directions: drama.and_then(|s| s.repetition_projection(turn)),
            relationship_characterization: self
                .relationships
                .selection_for_turn(turn)
                .map(ReviewRelationshipView::from),
            environment_proposal: drama
                .and_then(|d| d.creative.selected_environment.as_ref())
                .map(RepetitionEnvironmentView::from),
            wish_proposal,
        };
        (!view.is_empty()).then_some(view)
    }

    pub fn options_view(&self) -> OptionsWorldView<'_> {
        OptionsWorldView {
            foreground: &self.background.foreground,
        }
    }
}

#[cfg(test)]
#[path = "output_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "output_repetition_tests.rs"]
mod repetition_tests;

#[cfg(test)]
#[path = "output_options_world_view_tests.rs"]
mod options_world_view_tests;
