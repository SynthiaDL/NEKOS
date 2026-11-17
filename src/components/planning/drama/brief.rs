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
pub struct ComedyOpeningBrief<'a> {
    mode: crate::components::planning::drama::events::ComedyBeatMode,
    setup: &'a str,
    foil_or_ally: Option<&'a str>,
    key_line: &'a str,
    new_details: &'a [String],
    actors: &'a [String],
    selection_actors: &'a [String],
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
            selection_actors: &o.selection_actors,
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
    direction_id: &'a str,
    new: bool,
    facet: &'a SelectedFacet,
    realization: &'a crate::components::planning::drama::realization::Realization,
    characterization: Option<&'a crate::components::planning::characterization::Chosen>,
    stays_in: Option<&'a str>,
    opening: Option<ComedyOpeningBrief<'a>>,
}
#[derive(Serialize)]
pub struct SuspendedDirection<'a> {
    direction_id: &'a str,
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
    actual_events: Vec<&'a ActualEvent>,
    paused_events: Vec<&'a ActualEvent>,
    suspended_directions: Vec<SuspendedDirection<'a>>,
    replaced_actors: Vec<ReplacedActor<'a>>,
    optional_setups: Vec<&'a Hook>,
    payoff: Option<&'a Hook>,
    payoff_opening: Option<&'a Opening>,
    #[serde(skip_serializing_if = "Option::is_none")]
    comedy_beat: Option<ComedyBeatBrief<'a>>,
    activity_coupling: Option<&'a ActivityCoupling>,
    proposal_rejections: Vec<crate::components::planning::proposals::FeedbackView<'a>>,
    contract: &'static str,
}
impl DramaState {
    fn suspended(d: &Direction) -> bool {
        d.core.status == Status::Paused
    }
    pub fn writer_projection(&self, turn: usize) -> WriterBrief<'_> {
        WriterBrief {
            directions_by_actor: self.directions().filter(|d| !Self::suspended(d)).flat_map(|d| {
                d.core.selections.iter().map(move |s| {
                    let new = d.core.created_turn == turn;
                    ActorDirection { actor: &s.actor, direction_id: &d.core.id, new,
                        facet: &s.facet, realization: &s.realization, characterization: s.characterization.as_ref(),
                        stays_in: if new { s.stays_in.as_deref() } else { None },
                        opening: d
                            .pending_opening()
                            .filter(|o| o.selection_actors.contains(&s.actor))
                            .map(ComedyOpeningBrief::from) }
                })
            }).collect(),
            actual_events: self.creative.events.iter().filter(|e| matches!(e.status, EventStatus::Active | EventStatus::Waiting)).collect(),
            paused_events: self.creative.events.iter().filter(|e| e.status == EventStatus::Paused).collect(),
            suspended_directions: self.directions().filter(|d| Self::suspended(d)).map(|d| SuspendedDirection { direction_id: &d.core.id, reason: "本轮旧创作强调暂停；事实和具体请求沿事件账本保留，不要求宣告恢复。" }).collect(),
            replaced_actors: self.replaced.iter().map(|r| ReplacedActor { actor: &r.actor, reason: "该角色旧的创作强调已由新方向取代；事实和具体请求沿事件账本保留，不要求交代去向或返回。" }).collect(),
            optional_setups: self.creative.proposed_setups_at(turn).collect(),
            payoff: self.creative.selected_payoff.as_ref().and_then(|p| self.creative.hooks.iter().find(|h| h.id == p.hook_id)),
            payoff_opening: self.creative.selected_payoff.as_ref().map(|p| &p.opening),
            comedy_beat: self.creative.selected_comedy_beat.as_ref().map(|b| ComedyBeatBrief {
                kind: match b.kind {
                    crate::components::planning::drama::events::StandaloneComedyKind::Reactive => "reactive",
                    crate::components::planning::drama::events::StandaloneComedyKind::Escalation { .. } => "escalation",
                },
                mode: b.opening.mode,
                setup: &b.opening.setup,
                foil_or_ally: b.opening.foil_or_ally.as_deref(),
                key_line: &b.opening.key_line,
                new_details: &b.opening.new_details,
                actors: &b.opening.actors,
                unresolved: &b.opening.unresolved,
            }),
            activity_coupling: self.activity_coupling.as_ref(), proposal_rejections: crate::components::planning::proposals::feedback_input(&self.creative.proposal_rejections),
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
                comic_mechanism: "callback".into(),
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
}
