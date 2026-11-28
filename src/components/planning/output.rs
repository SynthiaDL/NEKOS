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

/// Facts and dramatic opportunities intentionally made available to Writing.
#[derive(Serialize)]
pub struct WritingView<'a> {
    pub current_time: &'a str,
    pub foreground: &'a [String],
    pub visible_changes: Vec<VisibleChangeBrief<'a>>,
    pub drama_directions: Option<super::drama::brief::WriterBrief<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relationship_characterization: Option<RelationshipView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment_proposal: Option<EnvironmentView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wish_proposal: Option<WishView<'a>>,
}

/// One turn's character wish proposal for Writing/Review, stripping internal `id`/`facet_id`.
#[derive(Serialize)]
pub struct WishView<'a> {
    pub owner: &'a str,
    pub preferred_partner: Option<&'a str>,
    pub surface_mode: super::drama::events::WishSurfaceMode,
    pub wish: &'a str,
    pub contract: &'static str,
}

impl<'a> WishView<'a> {
    fn from_wish(
        wish: &'a super::drama::events::CharacterWish,
        surface_mode: super::drama::events::WishSurfaceMode,
    ) -> Self {
        let contract = match surface_mode {
            super::drama::events::WishSurfaceMode::ActNow => {
                "这是角色当下萌生的一件想做的小事/小企划（由 owner 发起，preferred_partner 非空时倾向与之同行或互动）。wish 只是后台意图概要，不是台词稿或逐项清单：严禁换个人称逐字照搬原文，也不必把前置条件、楼层房间坐标、感官修饰或全部细项一次塞进同一句台词，请化为符合 owner 声线与口语密度的简短自然表达并融入本轮行动，细节留给后续互动展开。不得当作强制指令或突兀念白，不得捏造未发生过的前史或私有物件；若与当前事实、人设或玩家边界存在真实冲突，以事实与玩家边界为准，可顺势延后或放弃。"
            }
            super::drama::events::WishSurfaceMode::MentionAhead => {
                "这是角色心头浮起的一件之后找机会想做的事（本轮适合顺着话题随口提起、试探或预约，不必立刻当场执行）。wish 只是后台意图概要，不是台词稿或逐项清单：严禁换个人称逐字照搬原文，也不必把前置条件、楼层房间坐标、感官修饰或全部细项一次塞进同一句台词，请化为符合 owner 声线与口语密度的简短自然表达，细节留给后续互动展开，不必用“对了，……”硬起一句完整日程汇报。不得硬塞突兀剧情或捏造前史；若与当前事实、人设或玩家边界存在真实冲突，以事实与玩家边界为准。"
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

fn current_wish_view(drama: Option<&super::drama::DramaState>) -> Option<WishView<'_>> {
    let creative = &drama?.creative;
    let sel = creative.selected_wish.as_ref()?;
    let wish = creative.wishes.iter().find(|w| w.id == sel.wish_id)?;
    Some(WishView::from_wish(wish, sel.surface_mode))
}

/// One turn's exogenous environment proposal for Writing, without internal tier/id metadata.
#[derive(Serialize)]
pub struct EnvironmentView<'a> {
    pub trigger_kind: super::drama::events::EnvironmentTriggerKind,
    pub condition: &'a str,
    pub sensory_details: &'a [String],
    pub contract: &'static str,
}

impl<'a> From<&'a super::drama::events::SelectedEnvironmentProposal> for EnvironmentView<'a> {
    fn from(proposal: &'a super::drama::events::SelectedEnvironmentProposal) -> Self {
        Self {
            trigger_kind: proposal.trigger_kind,
            condition: &proposal.condition,
            sensory_details: &proposal.sensory_details,
            contract: "本轮环境提案是外部客观现场实况与可感细节，不是角色反应或既定剧情。结合 condition 并按需择取 sensory_details 中的一两处自然带出现场；由直接受触动或形成行动意愿者发起动作或主张，后续出声者须直接承接前人言行形成互动链，严禁拆给不同角色做平行观景点评，也不代主控角色拍板去留或新路线。",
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

/// Read-only provenance for repetition review. Directions remain creative requirements;
/// proposal references identify uncommitted implementations, never cancellation authority.
#[derive(Serialize)]
pub struct RepetitionView<'a> {
    pub writing: WritingView<'a>,
    pub proposals: Vec<super::proposals::ProposalReferenceView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_running_gag: Option<RunningGagRepetitionView<'a>>,
}
impl RepetitionView<'_> {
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

/// Observable committed event summary for advisory player options, free of internal direction IDs.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct OptionsEventView<'a> {
    pub id: &'a str,
    pub matter: &'a str,
    pub actors: &'a [String],
    pub status: super::drama::events::EventStatus,
    pub unresolved: &'a [String],
}

impl<'a> From<&'a super::drama::events::ActualEvent> for OptionsEventView<'a> {
    fn from(event: &'a super::drama::events::ActualEvent) -> Self {
        Self {
            id: &event.id,
            matter: &event.matter,
            actors: &event.actors,
            status: event.status,
            unresolved: &event.unresolved,
        }
    }
}

/// Read-only observable world projection for `Options` generation.
/// Strictly excludes off-screen private locations, uncommitted directions, openings,
/// running gags, hooks, payoffs, proposal rejections, and internal pressures/counters.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct OptionsWorldView<'a> {
    pub foreground: &'a [String],
    pub actual_events: Vec<OptionsEventView<'a>>,
    pub paused_events: Vec<OptionsEventView<'a>>,
}

/// Authoritative facts and provisional proposals intentionally made available to Review.
#[derive(Serialize)]
pub struct ReviewView<'a> {
    version: u32,
    through_time: &'a Option<String>,
    observed_through_turn_id: &'a Option<String>,
    background: &'a super::background::BackgroundState,
    visible_changes: &'a [super::background::Perceptible],
    drama: Option<super::drama::projection::StateView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    relationship_characterization: Option<RelationshipView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    environment_proposal: Option<EnvironmentView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    wish_proposal: Option<WishView<'a>>,
}

impl WorldInputs {
    pub fn writing_view<'a>(
        &'a self,
        snapshot: Option<&'a super::state::PlanningState>,
        turn: usize,
    ) -> WritingView<'a> {
        let drama = snapshot.and_then(|s| s.drama.as_ref());
        WritingView {
            current_time: &self.background.target_time,
            foreground: &self.background.foreground,
            visible_changes: self
                .background
                .visible
                .iter()
                .map(VisibleChangeBrief::from)
                .collect(),
            drama_directions: drama.map(|s| s.writer_projection(turn)),
            relationship_characterization: snapshot
                .and_then(|s| s.relationships.selection_for_turn(turn))
                .map(RelationshipView::from),
            environment_proposal: drama
                .and_then(|d| d.creative.selected_environment.as_ref())
                .map(EnvironmentView::from),
            wish_proposal: current_wish_view(drama),
        }
    }
}
impl super::state::PlanningState {
    pub fn review_view<'a>(
        &'a self,
        turn: usize,
        visible_changes: &'a [super::background::Perceptible],
    ) -> ReviewView<'a> {
        ReviewView {
            version: self.version,
            through_time: &self.through_time,
            observed_through_turn_id: &self.observed_through_turn_id,
            background: &self.background,
            visible_changes,
            drama: self.drama.as_ref().map(|s| s.review_model_view()),
            relationship_characterization: self
                .relationships
                .selection_for_turn(turn)
                .map(RelationshipView::from),
            environment_proposal: self
                .drama
                .as_ref()
                .and_then(|d| d.creative.selected_environment.as_ref())
                .map(EnvironmentView::from),
            wish_proposal: current_wish_view(self.drama.as_ref()),
        }
    }

    pub fn options_view(&self, recent_events: usize) -> OptionsWorldView<'_> {
        use super::drama::events::EventStatus;
        use crate::components::context::recent_slice;

        let (actual_events, paused_events) = if recent_events == 0 {
            (Vec::new(), Vec::new())
        } else if let Some(drama) = self.drama.as_ref() {
            let actual: Vec<_> = drama
                .creative
                .events
                .iter()
                .filter(|e| matches!(e.status, EventStatus::Active | EventStatus::Waiting))
                .map(OptionsEventView::from)
                .collect();
            let paused: Vec<_> = drama
                .creative
                .events
                .iter()
                .filter(|e| e.status == EventStatus::Paused)
                .map(OptionsEventView::from)
                .collect();
            (
                recent_slice(&actual, recent_events).to_vec(),
                recent_slice(&paused, recent_events).to_vec(),
            )
        } else {
            (Vec::new(), Vec::new())
        };
        OptionsWorldView {
            foreground: &self.background.foreground,
            actual_events,
            paused_events,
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
            serde_json::to_value(state.review_view(4, &inputs.background().visible)).unwrap(),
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
        assert!(payload["writing"].get("appearances").is_none());
    }
}

#[cfg(test)]
mod options_world_view_tests {
    use super::super::{
        background::BackgroundAction,
        drama::{
            Appearance, AppearanceBatch, Direction, DirectionCore, Facet, Selection, Status,
            events::{
                ActualEvent, Citation, ComedyBeatMode, ComedyOpening, EventStatus, Hook,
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
            event_id: "evt-1".into(),
            proposal: HookCandidate {
                detail: "SECRET_HOOK_DETAIL".into(),
                existing_evidence: None,
                future_direction: "SECRET_FUTURE_DIRECTION".into(),
                earliest_time: None,
                required_conditions: vec![],
                invalidating_conditions: vec![],
            },
            status: HookStatus::Ready,
            evidence: vec![],
            ready_since: Some(2),
            payoff_backoff_until_turn: None,
            created_turn: 1,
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

        drama.creative.events.extend([
            ActualEvent {
                id: "evt-old".into(),
                source_direction: Some("SECRET_SRC_DIR_OLD".into()),
                actors: vec!["巧克力".into()],
                cause: "SECRET_EVENT_CAUSE".into(),
                matter: "清点早间存货".into(),
                changes: vec!["SECRET_EVENT_CHANGE".into()],
                unresolved: vec![],
                player_dependency: Some("SECRET_PLAYER_DEP".into()),
                status: EventStatus::Active,
                evidence: vec![Citation { turn: 1 }],
            },
            ActualEvent {
                id: "evt-new".into(),
                source_direction: Some("SECRET_SRC_DIR_NEW".into()),
                actors: vec!["香草".into()],
                cause: "SECRET_EVENT_CAUSE_2".into(),
                matter: "询问今天新蛋糕的试吃安排".into(),
                changes: vec![],
                unresolved: vec!["等嘉祥决定先试哪种蛋糕".into()],
                player_dependency: Some("SECRET_PLAYER_DEP_2".into()),
                status: EventStatus::Waiting,
                evidence: vec![Citation { turn: 2 }],
            },
            ActualEvent {
                id: "evt-paused-old".into(),
                source_direction: None,
                actors: vec!["巧克力".into()],
                cause: "cause".into(),
                matter: "旧的搁置打扫".into(),
                changes: vec![],
                unresolved: vec![],
                player_dependency: None,
                status: EventStatus::Paused,
                evidence: vec![Citation { turn: 1 }],
            },
            ActualEvent {
                id: "evt-paused-new".into(),
                source_direction: None,
                actors: vec!["香草".into()],
                cause: "cause".into(),
                matter: "收起订购表单".into(),
                changes: vec![],
                unresolved: vec!["待确认草莓粉库存".into()],
                player_dependency: None,
                status: EventStatus::Paused,
                evidence: vec![Citation { turn: 2 }],
            },
            ActualEvent {
                id: "evt-completed".into(),
                source_direction: None,
                actors: vec!["巧克力".into()],
                cause: "cause".into(),
                matter: "已完成事项".into(),
                changes: vec![],
                unresolved: vec![],
                player_dependency: None,
                status: EventStatus::Completed,
                evidence: vec![Citation { turn: 1 }],
            },
        ]);

        let view = state.options_view(1);
        let json_value = serde_json::to_value(&view).unwrap();
        let serialized = serde_json::to_string(&json_value).unwrap();

        assert_eq!(
            json_value["foreground"],
            serde_json::json!(["巧克力", "香草"])
        );
        assert_eq!(
            json_value["actual_events"],
            serde_json::json!([{
                "id": "evt-new",
                "matter": "询问今天新蛋糕的试吃安排",
                "actors": ["香草"],
                "status": "waiting",
                "unresolved": ["等嘉祥决定先试哪种蛋糕"]
            }])
        );
        assert_eq!(
            json_value["paused_events"],
            serde_json::json!([{
                "id": "evt-paused-new",
                "matter": "收起订购表单",
                "actors": ["香草"],
                "status": "paused",
                "unresolved": ["待确认草莓粉库存"]
            }])
        );

        for forbidden_key in [
            "actors",
            "location",
            "directions",
            "opening",
            "selected_comedy_beat",
            "running_gag",
            "hooks",
            "future_direction",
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
            // Note: `actors` exists inside each event object, so check top-level keys separately.
            if forbidden_key != "actors" {
                assert!(
                    !serialized.contains(&format!("\"{forbidden_key}\"")),
                    "forbidden key {forbidden_key} leaked into {serialized}"
                );
            }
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
            "SECRET_FUTURE_DIRECTION",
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
            "evt-paused-old",
            "evt-completed",
        ] {
            assert!(
                !serialized.contains(secret),
                "secret {secret} leaked into {serialized}"
            );
        }

        let zero_view = serde_json::to_value(state.options_view(0)).unwrap();
        assert_eq!(
            zero_view["foreground"],
            serde_json::json!(["巧克力", "香草"])
        );
        assert_eq!(zero_view["actual_events"], serde_json::json!([]));
        assert_eq!(zero_view["paused_events"], serde_json::json!([]));
    }
}
