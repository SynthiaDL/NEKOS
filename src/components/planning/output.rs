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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriterContracts {
    pub drama: Option<super::drama::brief::DramaWriterContracts>,
    pub environment: Option<String>,
    pub wish: Option<super::drama::events::WishWriterContracts>,
    pub relationship: Option<String>,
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
                    super::proposals::ProposalKind::Opening
                        | super::proposals::ProposalKind::Payoff
                        | super::proposals::ProposalKind::ReactiveComedy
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
/// Strictly excludes off-screen private locations, event ledger summaries, uncommitted directions,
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
                let contract = contracts.environment.as_deref().ok_or_else(|| {
                    crate::components::error::Error::InvalidConfiguration(
                        "missing environment writer_contract for active environment proposal"
                            .into(),
                    )
                })?;
                Ok::<_, crate::Error>(EnvironmentView::from_proposal(proposal, contract))
            })
            .transpose()?;
        let wish_proposal = current_wish_view(drama, contracts.wish.as_ref())?;
        Ok(WritingView {
            foreground: &self.background.foreground,
            visible_changes: self
                .background
                .visible
                .iter()
                .map(VisibleChangeBrief::from)
                .collect(),
            drama_directions,
            relationship_characterization,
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
mod tests {
    use super::*;

    #[test]
    fn relationship_intent_is_visible_only_in_its_selected_turn_to_writer_and_review() {
        let mut state = super::super::state::PlanningState::default();
        state.relationships.choice = Some(super::super::relationship::Choice {
            turn: 4,
            group_id: "vanilla_chocola_fond".into(),
            actor: "香草".into(),
            counterpart: "巧克力".into(),
            candidate_id: "vanilla_chocola:fond_amusement".into(),
            characterization: "香草觉得巧克力眼前的样子可爱。".into(),
        });
        let inputs = WorldInputs::from_background(super::super::background::BackgroundUpdate {
            target_time: "2026-01-01T00:00:00Z".into(),
            foreground: vec!["香草".into(), "巧克力".into()],
            updates: vec![],
            visible: vec![],
            offscreen_exits: vec![],
        });
        let contracts = WriterContracts {
            drama: None,
            environment: None,
            wish: None,
            relationship: Some(
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/prompts/planning/relationship-writer-contract.md"
                ))
                .trim()
                .to_owned(),
            ),
        };
        for view in [
            serde_json::to_value(inputs.writing_view(Some(&state), 4, &contracts).unwrap())
                .unwrap(),
            serde_json::to_value(state.review_view(4, &inputs.background().visible)).unwrap(),
        ] {
            let intent = &view["relationship_characterization"];
            assert_eq!(intent["actor"], "香草");
            assert_eq!(intent["counterpart"], "巧克力");
            assert_eq!(intent["characterization"], "香草觉得巧克力眼前的样子可爱。");
            assert!(intent.get("group_id").is_none());
            assert!(intent.get("candidate_id").is_none());
        }
        let empty_contracts = WriterContracts {
            drama: None,
            environment: None,
            wish: None,
            relationship: None,
        };
        assert!(inputs.writing_view(Some(&state), 4, &empty_contracts).is_err());
        for turn in [3, 5] {
            assert!(
                serde_json::to_value(
                    inputs
                        .writing_view(Some(&state), turn, &empty_contracts)
                        .unwrap()
                )
                .unwrap()
                .get("relationship_characterization")
                .is_none()
            );
            assert!(
                serde_json::to_value(state.review_view(turn, &[]))
                    .unwrap()
                    .get("relationship_characterization")
                    .is_none()
            );
        }
        assert!(state.drama.unwrap().directions.is_empty());
    }
}

#[cfg(test)]
mod repetition_tests {
    use super::*;
    use crate::components::planning::{
        drama::events::{HookCandidate, Opening},
        proposals::{Proposal, ProposalContent},
    };

    #[test]
    fn only_concrete_uncommitted_openings_grant_opening_edit_scope() {
        let opening = Opening {
            beginning: "香草伸手拨弄小旗".into(),
            new_details: vec![],
            actors: vec!["香草".into()],
            selection_actors: vec!["香草".into()],
            unresolved: "眼前互动".into(),
        };
        let proposals = [
            Proposal {
                reference: "opening:d1:turn-4".into(),
                content: ProposalContent::Opening {
                    direction_id: "d1".into(),
                    opening: crate::components::planning::drama::events::ComedyOpening {
                        mode: crate::components::planning::drama::events::ComedyBeatMode::Closing,
                        setup: "起手".into(),
                        foil_or_ally: Some("接招".into()),
                        key_line: "台词".into(),
                        new_details: vec![],
                        actors: vec!["香草".into()],
                        selection_actors: vec!["香草".into()],
                        unresolved: "眼前互动".into(),
                        gag_premise: None,
                    },
                },
            },
            Proposal {
                reference: "payoff:h1:turn-4".into(),
                content: ProposalContent::Payoff {
                    hook_id: "h1".into(),
                    opening,
                },
            },
            Proposal {
                reference: "setup:h2:turn-4".into(),
                content: ProposalContent::Setup {
                    hook_id: "h2".into(),
                    candidate: HookCandidate {
                        detail: "远处的海报".into(),
                        existing_evidence: None,
                        trigger_window: "另一个机会".into(),
                        earliest_time: None,
                    },
                },
            },
        ];
        let view = RepetitionView {
            writing: None,
            proposals: proposals.iter().map(Proposal::reference_view).collect(),
            active_running_gag: None,
        };
        assert_eq!(
            view.references(),
            vec!["opening:d1:turn-4", "payoff:h1:turn-4", "setup:h2:turn-4"]
        );
        assert_eq!(
            view.pending_opening_references(),
            vec!["opening:d1:turn-4", "payoff:h1:turn-4"]
        );
        let payload = serde_json::to_value(&view).unwrap();
        assert_eq!(payload["proposals"][0]["reference"], "opening:d1:turn-4");
        assert!(payload["proposals"][0].get("content").is_none());
        assert!(payload.get("writing").is_none());
    }
}

#[cfg(test)]
mod options_world_view_tests {
    use super::super::{
        background::BackgroundAction,
        drama::{
            Appearance, AppearanceBatch, Direction, DirectionCore, Facet, Selection, Status,
            events::{
                ComedyBeatMode, ComedyOpening, Hook,
                HookCandidate, HookStatus, Opening, RunningGag, RunningGagOrigin, RunningGagStatus,
                SelectedComedyBeat, SelectedPayoff, StandaloneComedyKind,
            },
            realization::{Realization, Relationship, Scale},
        },
        proposals::RejectionRecord,
        state::PlanningState,
    };

    #[test]
    fn options_world_view_excludes_offscreen_locations_directions_hooks_payoffs_and_counters() {
        let facets: Vec<Facet> = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/prompts/drama-facets.json"
        )))
        .unwrap();

        let mut state = PlanningState::default();
        state.background.foreground = vec!["巧克力".into(), "香草".into()];
        state.background.actors.insert(
            "红豆".into(),
            BackgroundAction {
                actor: "红豆".into(),
                location: "SECRET_PRIVATE_ROOM".into(),
                action: "SECRET_OFFSCREEN_ACTION".into(),
            },
        );

        let drama = state.drama.as_mut().unwrap();
        drama.pressure = 99.5;
        drama.cooldown_remaining = 4;
        drama.appearances_through_turn = 7;
        drama.appearances.push(AppearanceBatch {
            turn: 7,
            facets: vec![Appearance {
                actor: "巧克力".into(),
                facet_id: facets[0].id.clone(),
            }],
        });

        drama.directions.push(Direction {
            core: DirectionCore {
                id: "SECRET_DIR_ID".into(),
                selections: vec![Selection {
                    actor: "巧克力".into(),
                    facet: (&facets[0]).into(),
                    characterization: Some(crate::components::planning::characterization::Chosen {
                        id: "SECRET_CHAR_ID".into(),
                        characterization: "SECRET_CHARACTERIZATION".into(),
                    }),
                    stays_in: Some("厨房".into()),
                    realization: Realization {
                        scale: Scale::SingleBeat,
                        relationship: Relationship::Solo,
                    },
                }],
                created_turn: 3,
                created_at: "2026-09-06T08:00:00+09:00".into(),
                status: Status::Pending,
                evidence: vec![],
                reason: "SECRET_DIRECTION_REASON".into(),
            },
            opening: Some(ComedyOpening {
                mode: ComedyBeatMode::Volley,
                setup: "SECRET_OPENING_SETUP".into(),
                foil_or_ally: Some("香草".into()),
                key_line: "SECRET_KEY_LINE".into(),
                new_details: vec!["SECRET_NEW_DETAIL".into()],
                actors: vec!["巧克力".into()],
                selection_actors: vec!["巧克力".into()],
                unresolved: "SECRET_OPENING_UNRESOLVED".into(),
                gag_premise: Some("SECRET_GAG_PREMISE".into()),
            }),
        });

        drama.creative.hooks.push(Hook {
            id: "SECRET_HOOK_ID".into(),
            proposal: HookCandidate {
                detail: "SECRET_HOOK_DETAIL".into(),
                existing_evidence: None,
                trigger_window: "SECRET_TRIGGER_WINDOW".into(),
                earliest_time: None,
            },
            status: HookStatus::Ready,
            evidence: vec![],
            ready_since: Some(2),
            payoff_backoff_until_turn: None,
            created_turn: 1,
            created_at: "2026-09-03T08:00:00+09:00".into(),
        });

        drama.creative.selected_payoff = Some(SelectedPayoff {
            hook_id: "SECRET_HOOK_ID".into(),
            opening: Opening {
                beginning: "SECRET_PAYOFF_BEGINNING".into(),
                new_details: vec![],
                actors: vec!["香草".into()],
                selection_actors: vec!["香草".into()],
                unresolved: "SECRET_PAYOFF_UNRESOLVED".into(),
            },
        });

        drama.creative.selected_comedy_beat = Some(SelectedComedyBeat {
            id: "SECRET_BEAT_ID".into(),
            kind: StandaloneComedyKind::Reactive,
            opening: ComedyOpening {
                mode: ComedyBeatMode::Closing,
                setup: "SECRET_BEAT_SETUP".into(),
                foil_or_ally: Some("巧克力".into()),
                key_line: "SECRET_BEAT_LINE".into(),
                new_details: vec![],
                actors: vec!["香草".into()],
                selection_actors: vec![],
                unresolved: "SECRET_BEAT_UNRESOLVED".into(),
                gag_premise: None,
            },
        });

        drama.creative.running_gag = Some(RunningGag {
            id: "SECRET_GAG_ID".into(),
            origin: RunningGagOrigin::ReactiveComedy,
            premise: "SECRET_RUNNING_GAG".into(),
            actors: vec!["巧克力".into()],
            current_beat: 2,
            prior_beats: vec!["SECRET_PRIOR_BEAT".into()],
            pending_beat_review: false,
            pending_resolution: false,
            status: RunningGagStatus::Active,
            end_reason: None,
            source_turn: 1,
        });

        drama.creative.proposal_rejections.push(RejectionRecord {
            turn: 2,
            sources: vec!["audit:general".into()],
            rejection: crate::components::planning::proposals::ProposalRejection {
                proposal_ref: "SECRET_REJECTION_REF".into(),
                scope: crate::components::planning::proposals::RejectionScope::CurrentProposal,
                faulty_premise: "SECRET_FAULTY_PREMISE".into(),
                basis: "SECRET_REJECTION_BASIS".into(),
            },
            original: crate::components::planning::proposals::Proposal {
                reference: "SECRET_REJECTION_REF".into(),
                content: crate::components::planning::proposals::ProposalContent::Payoff {
                    hook_id: "SECRET_HOOK_ID".into(),
                    opening: Opening {
                        beginning: "SECRET_PAYOFF_BEGINNING".into(),
                        new_details: vec![],
                        actors: vec!["香草".into()],
                        selection_actors: vec!["香草".into()],
                        unresolved: "SECRET_PAYOFF_UNRESOLVED".into(),
                    },
                },
            },
        });

        let view = state.options_view();
        let json_value = serde_json::to_value(&view).unwrap();
        let serialized = serde_json::to_string(&json_value).unwrap();

        assert_eq!(
            json_value,
            serde_json::json!({
                "foreground": ["巧克力", "香草"],
            })
        );

        for forbidden_key in [
            "actors",
            "actual_events",
            "paused_events",
            "location",
            "directions",
            "opening",
            "selected_comedy_beat",
            "running_gag",
            "hooks",
            "trigger_window",
            "payoff",
            "selected_payoff",
            "proposal_rejections",
            "pressure",
            "cooldown_remaining",
            "appearances",
            "source_direction",
            "evidence",
            "cause",
            "changes",
            "player_dependency",
        ] {
            assert!(
                !serialized.contains(&format!("\"{forbidden_key}\"")),
                "forbidden key {forbidden_key} leaked into {serialized}"
            );
            assert!(
                json_value.get(forbidden_key).is_none(),
                "top-level key {forbidden_key} leaked"
            );
        }

        for secret in [
            "SECRET_PRIVATE_ROOM",
            "SECRET_OFFSCREEN_ACTION",
            "SECRET_DIR_ID",
            "SECRET_CHAR_ID",
            "SECRET_CHARACTERIZATION",
            "SECRET_DIRECTION_REASON",
            "SECRET_OPENING_SETUP",
            "SECRET_SAMPLE_LINE",
            "SECRET_GAG_PREMISE",
            "SECRET_HOOK_ID",
            "SECRET_HOOK_DETAIL",
            "SECRET_TRIGGER_WINDOW",
            "SECRET_PAYOFF_BEGINNING",
            "SECRET_BEAT_ID",
            "SECRET_BEAT_SETUP",
            "SECRET_GAG_ID",
            "SECRET_RUNNING_GAG",
            "SECRET_PRIOR_BEAT",
            "SECRET_REJECTION_REF",
            "SECRET_FAULTY_PREMISE",
            "SECRET_SRC_DIR_OLD",
            "SECRET_SRC_DIR_NEW",
            "SECRET_EVENT_CAUSE",
            "SECRET_EVENT_CHANGE",
            "SECRET_PLAYER_DEP",
            "evt-old",
            "evt-new",
            "evt-paused-old",
            "evt-paused-new",
            "evt-completed",
            "询问今天新蛋糕的试吃安排",
            "收起订购表单",
        ] {
            assert!(
                !serialized.contains(secret),
                "secret {secret} leaked into {serialized}"
            );
        }
    }
}
