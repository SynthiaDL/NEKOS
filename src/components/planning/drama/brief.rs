//! Model projections exclude sampling pools and legacy progress fields by construction.
use super::{ActivityCoupling, Direction, DramaState, Evidence, SelectedFacet, Serialize, Status};
use crate::components::planning::drama::events::ComedyOpening;
use crate::components::planning::drama::events::Opening;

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
    setup: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    foil_or_ally: Option<&'a str>,
    key_line: &'a str,
    #[serde(skip_serializing_if = "is_empty_slice")]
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
    #[serde(skip_serializing_if = "Option::is_none")]
    foil_or_ally: Option<&'a str>,
    key_line: &'a str,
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
    contract: &'static str,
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
                setup: &b.opening.setup,
                foil_or_ally: b.opening.foil_or_ally.as_deref(),
                key_line: &b.opening.key_line,
                new_details: &b.opening.new_details,
                actors: &b.opening.actors,
                unresolved: &b.opening.unresolved,
            })
    }
    pub fn writer_projection(&self, turn: usize) -> WriterBrief<'_> {
        let active_owners = self.writer_active_owners(turn);
        WriterBrief {
            directions_by_actor: self.projected_actor_directions(turn),
            direction_openings: self.projected_direction_openings(),
            suspended_directions: self
                .directions()
                .filter(|d| Self::suspended(d))
                .map(|d| d.core.selections.iter().map(|s| s.actor.as_str()).collect())
                .collect(),
            replaced_actors: self.replaced.iter().map(|r| r.actor.as_str()).collect(),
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
            contract: CONTRACT,
        }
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

const CONTRACT: &str = "内部字段、标签、抽签与约束理由仅用于指导生成，不得进入旁白、台词或选项，也不作为剧情内的行动原因。先承接玩家。directions_by_actor 按人物列出当前创作强调，每人至多一项，new=true 为本轮新增。本轮新增强调至少让一个选中侧面产生可辨认的行动或互动，不只宣告意愿；有 stays_in 的人物留在指定场合中表现，不借新强调离开该场合开展别处的活动；它不锁定座位或姿势，场合内转身、靠近、起身或换位仍按实际空间、行动条件和玩家边界判断；不要求全员兑现或完成。single_beat 的行动和具体往返必须在本 beat 内收束，不得以该侧面开启新的跨 beat 待办、约定或事件。首次展开的 multi_beat 建立实际跨 beat 活动或有具体后续事项的事件；旧开端不重复履行。suspended_directions 与 replaced_actors 不承担本轮创作要求，不为保留旧活动新增返回安排或交代去向。不用机械轮数规定结束。旧方向里的 single_beat 侧面不再承担创作要求。未列出的人物可以参与。旧方向不必重演，退出创作要求不撤销已提交正文中的事实、具体请求、愿望和承诺；真实冲突时事实、人设和玩家边界优先，不伪造落实。";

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
        assert!(value["comedy_beat"].get("foil_or_ally").is_none());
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
        state.creative.hooks.push(Hook {
            id: "hook-setup-4".into(),
            proposal: HookCandidate {
                detail: "SETUP_DETAIL".into(),
                existing_evidence: None,
                trigger_window: "SECRET_SETUP_TRIGGER".into(),
                earliest_time: Some("2026-09-03T13:00:00+09:00".into()),
            },
            status: HookStatus::Proposed,
            evidence: vec![],
            ready_since: None,
            payoff_backoff_until_turn: Some(9),
            created_turn: 4,
            created_at: "2026-09-03T11:55:00+09:00".into(),
        });
        state.creative.hooks.push(Hook {
            id: "hook-payoff-2".into(),
            proposal: HookCandidate {
                detail: "PAYOFF_DETAIL".into(),
                existing_evidence: Some(Citation { turn: 2 }),
                trigger_window: "SECRET_PAYOFF_TRIGGER".into(),
                earliest_time: None,
            },
            status: HookStatus::Ready,
            evidence: vec![Citation { turn: 2 }],
            ready_since: Some(3),
            payoff_backoff_until_turn: Some(4),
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

        let value = serde_json::to_value(state.writer_projection(4)).unwrap();
        let text = value.to_string();

        // Expected factual & creative guidance remains visible.
        assert_eq!(value["directions_by_actor"][0]["facet"]["description"], "FACET_DESC");
        assert_eq!(value["directions_by_actor"][0]["facet"]["boundary"], "FACET_BOUNDARY");
        assert_eq!(value["directions_by_actor"][0]["characterization"], "CHAR_TEXT");
        assert!(value["directions_by_actor"][0].get("opening").is_none());
        assert_eq!(value["direction_openings"][0]["setup"], "comedy setup");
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
        let strong_value = serde_json::to_value(state.writer_projection(4)).unwrap();
        assert_eq!(strong_value["activity_coupling"]["strong_coupling"], true);
        assert_eq!(
            strong_value["activity_coupling"]["current_step"],
            "WEAK_STEP_SHOULD_HIDE"
        );
    }
}
