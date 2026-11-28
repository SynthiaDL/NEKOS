//! Model projections exclude sampling pools and legacy progress fields by construction.
use super::{ActivityCoupling, Direction, DramaState, Evidence, SelectedFacet, Serialize, Status};
use crate::components::planning::drama::events::ActualEvent;
use crate::components::planning::drama::events::ComedyOpening;
use crate::components::planning::drama::events::EventStatus;
use crate::components::planning::drama::events::Hook;
use crate::components::planning::drama::events::Opening;

#[derive(Serialize)]
pub struct SelectionBrief<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    characterization: Option<&'a crate::components::planning::characterization::Chosen>,
    actor: &'a str,
    facet: &'a SelectedFacet,
    realization: &'a crate::components::planning::drama::realization::Realization,
    #[serde(skip_serializing_if = "Option::is_none")]
    stays_in: Option<&'a str>,
}
#[derive(Serialize)]
pub struct DirectionCoreBrief<'a> {
    id: &'a str,
    selections: Vec<SelectionBrief<'a>>,
    created_turn: usize,
    created_at: &'a str,
    status: &'a Status,
    evidence: &'a [Evidence],
    reason: &'a str,
}
#[derive(Serialize)]
pub struct DirectionBrief<'a> {
    #[serde(rename = "direction")]
    core: DirectionCoreBrief<'a>,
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
                        facet: &s.facet,
                        realization: &s.realization,
                        stays_in: s.stays_in.as_deref(),
                    })
                    .collect(),
                created_turn: e.created_turn,
                created_at: &e.created_at,
                status: &e.status,
                evidence: &e.evidence,
                reason: &e.reason,
            },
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
pub struct WriterEventBrief<'a> {
    actors: &'a [String],
    cause: &'a str,
    matter: &'a str,
    changes: &'a [String],
    unresolved: &'a [String],
    player_dependency: Option<&'a str>,
    status: EventStatus,
}
impl<'a> From<&'a ActualEvent> for WriterEventBrief<'a> {
    fn from(event: &'a ActualEvent) -> Self {
        Self {
            actors: &event.actors,
            cause: &event.cause,
            matter: &event.matter,
            changes: &event.changes,
            unresolved: &event.unresolved,
            player_dependency: event.player_dependency.as_deref(),
            status: event.status,
        }
    }
}

/// Writer-facing hook premise without internal IDs, scheduler counters, future blueprints, or conditions.
#[derive(Serialize)]
pub struct HookDetailBrief<'a> {
    detail: &'a str,
}
impl<'a> From<&'a Hook> for HookDetailBrief<'a> {
    fn from(hook: &'a Hook) -> Self {
        Self {
            detail: &hook.proposal.detail,
        }
    }
}

#[derive(Serialize)]
pub struct PayoffOpeningBrief<'a> {
    beginning: &'a str,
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
    setup: &'a str,
    foil_or_ally: Option<&'a str>,
    key_line: &'a str,
    new_details: &'a [String],
    actors: &'a [String],
    unresolved: &'a str,
}
impl<'a> From<&'a ComedyOpening> for ComedyOpeningBrief<'a> {
    fn from(o: &'a ComedyOpening) -> Self {
        Self {
            mode: o.mode,
            setup: &o.setup,
            foil_or_ally: o.foil_or_ally.as_deref(),
            key_line: &o.key_line,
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
    setup: &'a str,
    foil_or_ally: Option<&'a str>,
    key_line: &'a str,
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
    characterization: Option<&'a str>,
    stays_in: Option<&'a str>,
    opening: Option<ComedyOpeningBrief<'a>>,
}
#[derive(Serialize)]
pub struct SuspendedDirection<'a> {
    actors: Vec<&'a str>,
    reason: &'static str,
}
#[derive(Serialize)]
pub struct ReplacedActor<'a> {
    actor: &'a str,
    reason: &'static str,
}
#[derive(Serialize)]
pub struct WriterBrief<'a> {
    directions_by_actor: Vec<ActorDirection<'a>>,
    actual_events: Vec<WriterEventBrief<'a>>,
    paused_events: Vec<WriterEventBrief<'a>>,
    suspended_directions: Vec<SuspendedDirection<'a>>,
    replaced_actors: Vec<ReplacedActor<'a>>,
    optional_setups: Vec<HookDetailBrief<'a>>,
    payoff: Option<HookDetailBrief<'a>>,
    payoff_opening: Option<PayoffOpeningBrief<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    comedy_beat: Option<ComedyBeatBrief<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    activity_coupling: Option<&'a ActivityCoupling>,
    proposal_rejections: Vec<crate::components::planning::proposals::WriterFeedbackView<'a>>,
    contract: &'static str,
}
impl DramaState {
    fn suspended(d: &Direction) -> bool {
        d.core.status == Status::Paused
    }
    pub fn writer_projection(&self, turn: usize) -> WriterBrief<'_> {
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

        WriterBrief {
            directions_by_actor: self
                .directions()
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
                            opening: d
                                .pending_opening()
                                .filter(|o| o.selection_actors.contains(&s.actor))
                                .map(ComedyOpeningBrief::from),
                        }
                    })
                })
                .collect(),
            actual_events: self
                .creative
                .events
                .iter()
                .filter(|e| matches!(e.status, EventStatus::Active | EventStatus::Waiting))
                .map(WriterEventBrief::from)
                .collect(),
            paused_events: self
                .creative
                .events
                .iter()
                .filter(|e| e.status == EventStatus::Paused)
                .map(WriterEventBrief::from)
                .collect(),
            suspended_directions: self
                .directions()
                .filter(|d| Self::suspended(d))
                .map(|d| SuspendedDirection {
                    actors: d.core.selections.iter().map(|s| s.actor.as_str()).collect(),
                    reason: "本轮旧创作强调暂停；事实和具体请求沿事件账本保留，不要求宣告恢复。",
                })
                .collect(),
            replaced_actors: self
                .replaced
                .iter()
                .map(|r| ReplacedActor {
                    actor: &r.actor,
                    reason: "该角色旧的创作强调已由新方向取代；事实和具体请求沿事件账本保留，不要求交代去向或返回。",
                })
                .collect(),
            optional_setups: self
                .creative
                .proposed_setups_at(turn)
                .map(HookDetailBrief::from)
                .collect(),
            payoff: self
                .creative
                .selected_payoff
                .as_ref()
                .and_then(|p| self.creative.hooks.iter().find(|h| h.id == p.hook_id))
                .map(HookDetailBrief::from),
            payoff_opening: self
                .creative
                .selected_payoff
                .as_ref()
                .map(|p| PayoffOpeningBrief::from(&p.opening)),
            comedy_beat: self
                .creative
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
                    setup: &b.opening.setup,
                    foil_or_ally: b.opening.foil_or_ally.as_deref(),
                    key_line: &b.opening.key_line,
                    new_details: &b.opening.new_details,
                    actors: &b.opening.actors,
                    unresolved: &b.opening.unresolved,
                }),
            activity_coupling: self.activity_coupling.as_ref().filter(|a| a.strong_coupling),
            proposal_rejections: crate::components::planning::proposals::writer_feedback_input(
                &self.creative.proposal_rejections,
                turn,
                &active_owners,
            ),
            contract: CONTRACT,
        }
    }
}

const CONTRACT: &str = "内部字段、标签、抽签与约束理由仅用于指导生成，不得进入旁白、台词或选项，也不作为剧情内的行动原因。先承接玩家。directions_by_actor 按人物列出当前创作强调，每人至多一项，new=true 为本轮新增。本轮新增强调至少让一个选中侧面产生可辨认的行动或互动，不只宣告意愿；有 stays_in 的人物留在指定场合中表现，不借新强调离开该场合开展别处的活动；它不锁定座位或姿势，场合内转身、靠近、起身或换位仍按实际空间、行动条件和玩家边界判断；不要求全员兑现或完成。single_beat 的行动和具体往返必须在本 beat 内收束，不得以该侧面开启新的跨 beat 待办、约定或事件。首次展开的 multi_beat 建立实际跨 beat 活动或有具体后续事项的事件；旧开端不重复履行。paused_events 只保留暂停事实与真实请求，不要求恢复；suspended_directions 与 replaced_actors 不承担本轮创作要求，不为保留旧活动新增返回安排或交代去向。不用机械轮数规定结束。旧方向里的 single_beat 侧面不再承担创作要求。未列出的人物可以参与。旧方向不必重演，退出创作要求不撤销事实、愿望和承诺；真实冲突时事实、人设和玩家边界优先，不伪造落实。";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::planning::drama::events::{
        ComedyBeatMode, ComedyOpening, RunningGag, RunningGagOrigin, RunningGagStatus,
        SelectedComedyBeat, StandaloneComedyKind,
    };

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
                setup: "escalate setup".into(),
                foil_or_ally: None,
                key_line: "line".into(),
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
        let value = serde_json::to_value(state.writer_projection(3)).unwrap();
        assert!(value["comedy_beat"].is_object());
        assert_eq!(value["comedy_beat"]["kind"], "escalation");
        assert_eq!(value["comedy_beat"]["mode"], "closing");
        assert_eq!(value["comedy_beat"]["key_line"], "line");
        assert_eq!(
            value["comedy_beat"]["foil_or_ally"],
            serde_json::Value::Null
        );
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
                    ActualEvent, Citation, EventStatus, Hook, HookCandidate, HookStatus, Opening,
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
                setup: "comedy setup".into(),
                foil_or_ally: None,
                key_line: "punchline".into(),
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
        state.creative.events.push(ActualEvent {
            id: "secret_event_id".into(),
            source_direction: Some("secret-source-dir".into()),
            actors: vec!["a".into()],
            cause: "EVENT_CAUSE".into(),
            matter: "EVENT_MATTER".into(),
            changes: vec!["EVENT_CHANGE".into()],
            unresolved: vec!["EVENT_UNRESOLVED".into()],
            player_dependency: None,
            status: EventStatus::Active,
            evidence: vec![Citation { turn: 2 }],
        });
        state.creative.hooks.push(Hook {
            id: "hook-setup-4".into(),
            event_id: "secret_event_id".into(),
            proposal: HookCandidate {
                detail: "SETUP_DETAIL".into(),
                existing_evidence: None,
                future_direction: "SECRET_SETUP_FUTURE".into(),
                earliest_time: Some("2026-09-03T13:00:00+09:00".into()),
                required_conditions: vec!["SECRET_SETUP_REQ".into()],
                invalidating_conditions: vec!["SECRET_SETUP_INV".into()],
            },
            status: HookStatus::Proposed,
            evidence: vec![],
            ready_since: None,
            payoff_backoff_until_turn: Some(9),
            created_turn: 4,
        });
        state.creative.hooks.push(Hook {
            id: "hook-payoff-2".into(),
            event_id: "secret_event_id".into(),
            proposal: HookCandidate {
                detail: "PAYOFF_DETAIL".into(),
                existing_evidence: Some(Citation { turn: 2 }),
                future_direction: "SECRET_PAYOFF_FUTURE".into(),
                earliest_time: None,
                required_conditions: vec!["SECRET_PAYOFF_REQ".into()],
                invalidating_conditions: vec!["SECRET_PAYOFF_INV".into()],
            },
            status: HookStatus::Ready,
            evidence: vec![Citation { turn: 2 }],
            ready_since: Some(3),
            payoff_backoff_until_turn: Some(4),
            created_turn: 2,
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

        let value = serde_json::to_value(state.writer_projection(4)).unwrap();
        let text = value.to_string();

        // Expected factual & creative guidance remains visible.
        assert_eq!(value["directions_by_actor"][0]["facet"]["description"], "FACET_DESC");
        assert_eq!(value["directions_by_actor"][0]["facet"]["boundary"], "FACET_BOUNDARY");
        assert_eq!(value["directions_by_actor"][0]["characterization"], "CHAR_TEXT");
        assert_eq!(value["suspended_directions"][0]["actors"], serde_json::json!(["b"]));
        assert_eq!(value["optional_setups"], serde_json::json!([{"detail": "SETUP_DETAIL"}]));
        assert_eq!(value["payoff"], serde_json::json!({"detail": "PAYOFF_DETAIL"}));
        assert_eq!(value["payoff_opening"]["beginning"], "PAYOFF_BEGINNING");
        assert_eq!(value["proposal_rejections"].as_array().unwrap().len(), 1);
        assert_eq!(value["proposal_rejections"][0]["faulty_premise"], "ACTIVE_HOOK_PREMISE");
        assert!(value.get("activity_coupling").is_none());

        // Backend metadata, IDs, conditions, weak coupling, and stale rejections stay stripped.
        for forbidden in [
            "secret_facet_slug",
            "secret:char:id",
            "secret-live-dir",
            "secret-paused-dir",
            "secret_event_id",
            "secret-source-dir",
            "SECRET_SETUP_FUTURE",
            "SECRET_SETUP_REQ",
            "SECRET_SETUP_INV",
            "SECRET_PAYOFF_FUTURE",
            "SECRET_PAYOFF_REQ",
            "SECRET_PAYOFF_INV",
            "WEAK_STEP_SHOULD_HIDE",
            "STALE_PREMISE",
            "SECRET_AUDIT_SOURCE",
            "payoff_backoff_until_turn",
            "ready_since",
            "invalidating_conditions",
            "required_conditions",
            "future_direction",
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
        let strong_value = serde_json::to_value(state.writer_projection(4)).unwrap();
        assert_eq!(strong_value["activity_coupling"]["strong_coupling"], true);
        assert_eq!(
            strong_value["activity_coupling"]["current_step"],
            "WEAK_STEP_SHOULD_HIDE"
        );
    }
}
