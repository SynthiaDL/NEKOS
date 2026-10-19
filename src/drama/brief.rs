//! Model projections exclude sampling pools and legacy progress fields by construction.
use super::{
    ActivityCoupling, BTreeSet, Direction, Evidence, Facet, Impact, InterventionState, Serialize,
    Status,
};
use crate::drama_events::{ActualEvent, EventStatus, Hook, HookStatus, Opening};
use crate::drama_topology::Adjustment;

#[derive(Serialize)]
pub(crate) struct FacetBrief<'a> {
    id: &'a str,
    characters: &'a [String],
    description: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    boundary: Option<&'a str>,
    impact: Impact,
    planner_interruptible: bool,
}
impl<'a> From<&'a Facet> for FacetBrief<'a> {
    fn from(f: &'a Facet) -> Self {
        Self {
            id: &f.id,
            characters: &f.characters,
            description: &f.description,
            boundary: f.boundary.as_deref(),
            impact: f.impact,
            planner_interruptible: f.planner_interruptible,
        }
    }
}
#[derive(Serialize)]
pub(crate) struct SelectionBrief<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    characterization: Option<&'a crate::characterization::Chosen>,
    actor: &'a str,
    facet: FacetBrief<'a>,
    realization: &'a crate::drama_realization::Realization,
    #[serde(skip_serializing_if = "Option::is_none")]
    stays_in: Option<&'a str>,
}
#[derive(Serialize)]
pub(crate) struct EpisodeBrief<'a> {
    id: &'a str,
    selections: Vec<SelectionBrief<'a>>,
    created_turn: usize,
    created_at: &'a str,
    status: &'a Status,
    evidence: &'a [Evidence],
    reason: &'a str,
}
#[derive(Serialize)]
pub(crate) struct DirectionBrief<'a> {
    episode: EpisodeBrief<'a>,
    topology_allocation: bool,
    pub(crate) opening: Option<&'a Opening>,
}
impl Direction {
    pub(crate) fn projection(&self) -> DirectionBrief<'_> {
        let e = &self.episode;
        DirectionBrief {
            episode: EpisodeBrief {
                id: &e.id,
                selections: e
                    .selections
                    .iter()
                    .map(|s| SelectionBrief {
                        characterization: s.characterization.as_ref(),
                        actor: &s.actor,
                        facet: (&s.facet).into(),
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
            topology_allocation: self.topology_allocation,
            opening: (e.status == Status::Pending)
                .then_some(self.opening.as_ref())
                .flatten(),
        }
    }
    /// JSON compatibility facade; internal consumers use the typed projection.
    pub fn brief(&self) -> serde_json::Value {
        serde_json::json!(self.projection())
    }
}

#[derive(Serialize)]
pub(crate) struct ActorDirection<'a> {
    actor: &'a str,
    episode_id: &'a str,
    new: bool,
    facet: FacetBrief<'a>,
    realization: &'a crate::drama_realization::Realization,
    characterization: Option<&'a crate::characterization::Chosen>,
    stays_in: Option<&'a str>,
    opening: Option<&'a Opening>,
}
#[derive(Serialize)]
pub(crate) struct SuspendedDirection<'a> {
    episode_id: &'a str,
    reason: &'static str,
}
#[derive(Serialize)]
pub(crate) struct ReplacedActor<'a> {
    actor: &'a str,
    reason: &'static str,
}
#[derive(Serialize)]
pub(crate) struct WriterBrief<'a> {
    directions_by_actor: Vec<ActorDirection<'a>>,
    actual_events: Vec<&'a ActualEvent>,
    paused_events: Vec<&'a ActualEvent>,
    suspended_directions: Vec<SuspendedDirection<'a>>,
    replaced_actors: Vec<ReplacedActor<'a>>,
    optional_setups: Vec<&'a Hook>,
    payoff: Option<&'a Hook>,
    payoff_opening: Option<&'a Opening>,
    protected_actors: &'a BTreeSet<String>,
    topology_adjustments: &'a [Adjustment],
    omitted_actors: BTreeSet<String>,
    activity_coupling: Option<&'a ActivityCoupling>,
    proposal_rejections: serde_json::Value,
    contract: &'static str,
}
impl InterventionState {
    fn suspended(&self, d: &Direction, turn: usize) -> bool {
        d.episode.status == Status::Paused
            || (!Self::protected(d)
                && d.episode.created_turn < turn
                && self.topology.adjustments.iter().any(|a| {
                    matches!(
                        a.action,
                        Some(
                            crate::drama_topology::Action::Omit
                                | crate::drama_topology::Action::Rewire
                        )
                    ) && a.actor.as_ref().is_some_and(|actor| {
                        d.episode.selections.iter().any(|s| {
                            &s.actor == actor || s.realization.counterpart.as_ref() == Some(actor)
                        })
                    })
                }))
    }
    pub(crate) fn writer_projection(&self, turn: usize) -> WriterBrief<'_> {
        WriterBrief {
            directions_by_actor: self.directions().filter(|d| !self.suspended(d, turn)).flat_map(|d| {
                d.episode.selections.iter().map(move |s| {
                    let new = d.episode.created_turn == turn;
                    ActorDirection { actor: &s.actor, episode_id: &d.episode.id, new,
                        facet: (&s.facet).into(), realization: &s.realization, characterization: s.characterization.as_ref(),
                        stays_in: if new { s.stays_in.as_deref() } else { None },
                        opening: (d.episode.status == Status::Pending).then_some(d.opening.as_ref()).flatten() }
                })
            }).collect(),
            actual_events: self.creative.events.iter().filter(|e| matches!(e.status, EventStatus::Active | EventStatus::Waiting)).collect(),
            paused_events: self.creative.events.iter().filter(|e| e.status == EventStatus::Paused).collect(),
            suspended_directions: self.directions().filter(|d| self.suspended(d, turn)).map(|d| SuspendedDirection { episode_id: &d.episode.id, reason: "本轮旧创作强调暂停；事实和具体请求沿事件账本保留，不要求宣告恢复。" }).collect(),
            replaced_actors: self.replaced.iter().map(|r| ReplacedActor { actor: &r.actor, reason: "该角色旧的创作强调已由新方向取代；事实和具体请求沿事件账本保留，不要求交代去向或返回。" }).collect(),
            optional_setups: self.creative.hooks.iter().filter(|h| h.status == HookStatus::Proposed && h.created_turn == turn && !self.creative.hook_plan_blocked(&h.id)).collect(),
            payoff: self.creative.selected_payoff.as_ref().and_then(|id| self.creative.hooks.iter().find(|h| &h.id == id)),
            payoff_opening: self.creative.payoff_opening.as_ref(), protected_actors: &self.protected_actors,
            topology_adjustments: &self.topology.adjustments, omitted_actors: self.topology.omitted(),
            activity_coupling: self.activity_coupling.as_ref(), proposal_rejections: crate::proposal_feedback::feedback_input(&self.creative.proposal_rejections),
            contract: CONTRACT,
        }
    }
    /// JSON compatibility facade; internal consumers use the typed projection.
    pub fn writer_brief(&self, turn: usize) -> serde_json::Value {
        serde_json::json!(self.writer_projection(turn))
    }
}

const CONTRACT: &str = "先承接玩家。directions_by_actor 按人物列出当前创作强调，每人至多一项，new=true 为本轮新增。受保护人物可以自然回应，但新方向不得让她放弃当前驱动行动的意图。本轮新增强调至少让一个选中侧面产生可辨认的行动或互动，不只宣告意愿；有 stays_in 的人物所在场合尚未到可以离开的时候：她留在该场合里，就地表现这一强调，不起身离开、不前往别处；不要求全员兑现或完成。single_beat 的行动和具体往返必须在本 beat 内收束，不得以该侧面开启新的跨 beat 待办、约定或事件。首次展开的 multi_beat 建立实际跨 beat 活动或有具体后续事项的事件；旧开端不重复履行。paused_events 只保留暂停事实与真实请求，不要求恢复；suspended_directions 与 replaced_actors 不承担本轮创作要求，不为保留旧活动新增返回安排或交代去向。不用机械轮数规定结束。旧方向里的 single_beat 侧面不再承担创作要求。未列出的人物可以参与。旧方向不必重演，退出创作要求不撤销事实、愿望和承诺；真实冲突时事实、人设和玩家边界优先，不伪造落实。";
