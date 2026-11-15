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
/// Merge of independent planning results, accepted atomically.
pub struct WorldPlanningUpdate {
    pub background: crate::components::planning::background::BackgroundUpdate,
    pub drama: Option<InterventionAssessment>,
    pub appearances: Vec<AppearanceBatch>,
}

/// Facts and dramatic opportunities intentionally made available to Writing.
#[derive(Serialize)]
pub struct WritingView<'a> {
    pub current_time: &'a str,
    pub foreground: &'a [String],
    pub visible_changes: &'a [super::background::Perceptible],
    pub drama_directions: Option<super::drama::brief::WriterBrief<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relationship_characterization: Option<RelationshipView<'a>>,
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

/// Read-only provenance for repetition review. Directions remain creative requirements;
/// proposal references identify uncommitted implementations, never cancellation authority.
#[derive(Serialize)]
pub struct RepetitionView<'a> {
    pub writing: WritingView<'a>,
    pub proposals: &'a [super::proposals::Proposal],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_running_gag: Option<RunningGagRepetitionView<'a>>,
}
impl RepetitionView<'_> {
    pub fn references(&self) -> Vec<&str> {
        self.proposals
            .iter()
            .map(|p| p.reference.as_str())
            .collect()
    }
    pub fn pending_opening_references(&self) -> Vec<&str> {
        self.proposals
            .iter()
            .filter(|p| {
                matches!(
                    p.kind(),
                    super::proposals::ProposalKind::Opening
                        | super::proposals::ProposalKind::Payoff
                        | super::proposals::ProposalKind::ReactiveComedy
                        | super::proposals::ProposalKind::ComedyEscalation
                )
            })
            .map(|p| p.reference.as_str())
            .collect()
    }
}

/// One turn's relationship intent, without probability counters or recognition diagnostics.
#[derive(Serialize)]
pub struct RelationshipView<'a> {
    actor: &'a str,
    counterpart: &'a str,
    characterization: &'a str,
    contract: &'static str,
}

impl<'a> From<&'a super::relationship::Choice> for RelationshipView<'a> {
    fn from(choice: &'a super::relationship::Choice) -> Self {
        Self {
            actor: &choice.actor,
            counterpart: &choice.counterpart,
            characterization: &choice.characterization,
            contract: "本轮独立关系角色化是创作取向，不是已发生事实、额外事件或玩家承诺。只规定 actor 本次对 counterpart 的理解、感受和意愿，在当前可感知的具体由头上通过相容的行动、台词或旁白展现；不必额外发言或使用固定赞美句。不替换已有方向、不要求换人或转移活动，不预定 counterpart 回应、接受、配合或改变感情。先承接玩家，既有事实、明确意图与人设边界优先，不伪造触发或落实；本轮之后不自动沿用。",
        }
    }
}

/// Authoritative facts and provisional proposals intentionally made available to Review.
#[derive(Serialize)]
pub struct ReviewView<'a> {
    version: u32,
    through_time: &'a Option<String>,
    observed_through_turn_id: &'a Option<String>,
    background: &'a super::background::BackgroundState,
    drama: Option<super::drama::projection::StateView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    relationship_characterization: Option<RelationshipView<'a>>,
}

impl WorldInputs {
    pub fn writing_view<'a>(
        &'a self,
        snapshot: Option<&'a super::state::PlanningState>,
        turn: usize,
    ) -> WritingView<'a> {
        WritingView {
            current_time: &self.background.target_time,
            foreground: &self.background.foreground,
            visible_changes: &self.background.visible,
            drama_directions: snapshot
                .and_then(|s| s.drama.as_ref())
                .map(|s| s.writer_projection(turn)),
            relationship_characterization: snapshot
                .and_then(|s| s.relationships.selection_for_turn(turn))
                .map(RelationshipView::from),
        }
    }
}
impl super::state::PlanningState {
    pub fn review_view(&self, turn: usize) -> ReviewView<'_> {
        ReviewView {
            version: self.version,
            through_time: &self.through_time,
            observed_through_turn_id: &self.observed_through_turn_id,
            background: &self.background,
            drama: self.drama.as_ref().map(|s| s.review_model_view()),
            relationship_characterization: self
                .relationships
                .selection_for_turn(turn)
                .map(RelationshipView::from),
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
        });
        for view in [
            serde_json::to_value(inputs.writing_view(Some(&state), 4)).unwrap(),
            serde_json::to_value(state.review_view(4)).unwrap(),
        ] {
            let intent = &view["relationship_characterization"];
            assert_eq!(intent["actor"], "香草");
            assert_eq!(intent["counterpart"], "巧克力");
            assert_eq!(intent["characterization"], "香草觉得巧克力眼前的样子可爱。");
            assert!(intent.get("group_id").is_none());
            assert!(intent.get("candidate_id").is_none());
        }
        for turn in [3, 5] {
            assert!(
                serde_json::to_value(inputs.writing_view(Some(&state), turn))
                    .unwrap()
                    .get("relationship_characterization")
                    .is_none()
            );
            assert!(
                serde_json::to_value(state.review_view(turn))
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
        let proposals = vec![
            Proposal {
                reference: "opening:d1:turn-4".into(),
                content: ProposalContent::Opening {
                    direction_id: "d1".into(),
                    opening: crate::components::planning::drama::events::ComedyOpening {
                        setup: "起手".into(),
                        comic_mechanism: "机制".into(),
                        foil_or_ally: "接招".into(),
                        sample_line: "台词".into(),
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
                        future_direction: "另一个机会".into(),
                        earliest_time: None,
                        required_conditions: vec![],
                        invalidating_conditions: vec![],
                    },
                },
            },
        ];
        let inputs = WorldInputs::from_background(super::super::background::BackgroundUpdate {
            target_time: "2026-01-01T00:00:00Z".into(),
            foreground: vec!["香草".into()],
            updates: vec![],
            visible: vec![],
        });
        let view = RepetitionView {
            writing: inputs.writing_view(None, 4),
            proposals: &proposals,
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
        assert!(payload["writing"].get("appearances").is_none());
    }
}
