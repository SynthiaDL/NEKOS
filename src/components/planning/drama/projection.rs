//! Explicit model and sampling projections; archival and diagnostic data stay out.
use super::{ActivityCoupling, Direction, DramaState, ExitKind, Replacement, events};
use crate::components::planning::proposals::FeedbackView;
use crate::components::planning::proposals::HookView;
use crate::components::planning::proposals::feedback_input;
use crate::components::planning::proposals::hook_projection;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct CreativeView<'a> {
    pub proposal_rejections: Vec<FeedbackView<'a>>,
    pub events: Vec<&'a events::ActualEvent>,
    pub hooks: Vec<HookView<'a>>,
    #[serde(rename = "setup_attempted")]
    pub setup_attempted_event_ids: &'a [String],
    #[serde(rename = "selected_payoff")]
    pub selected_payoff_hook_id: Option<&'a String>,
    pub payoff_opening: Option<&'a events::Opening>,
}
impl<'a> CreativeView<'a> {
    pub fn new(state: &'a DramaState, live_only: bool) -> Self {
        let c = &state.creative;
        Self {
            proposal_rejections: feedback_input(&c.proposal_rejections),
            events: c
                .events
                .iter()
                .filter(|e| !live_only || e.status.is_open())
                .collect(),
            hooks: c
                .hooks
                .iter()
                .filter(|h| !live_only || h.status.is_open())
                .map(|h| hook_projection(h, c.hook_plan_blocked(&h.id)))
                .collect(),
            setup_attempted_event_ids: &c.setup_attempted_event_ids,
            selected_payoff_hook_id: c.selected_payoff.as_ref().map(|p| &p.hook_id),
            payoff_opening: c.selected_payoff.as_ref().map(|p| &p.opening),
        }
    }
}

/// Review needs event facts and proposals, not setup-generation bookkeeping.
#[derive(Serialize)]
struct ReviewCreativeView<'a> {
    events: Vec<&'a events::ActualEvent>,
    hooks: Vec<HookView<'a>>,
    selected_payoff: Option<&'a String>,
    payoff_opening: Option<&'a events::Opening>,
}

/// A retired direction is only an identity reference, never an active instruction.
#[derive(Serialize)]
struct RetiredDirectionReference<'a> {
    id: &'a str,
    exit: &'a ExitKind,
    turn: usize,
    selections: Vec<RetiredSelectionReference<'a>>,
}

#[derive(Serialize)]
struct RetiredSelectionReference<'a> {
    actor: &'a str,
    facet_id: &'a str,
}

#[derive(Serialize)]
pub struct StateView<'a> {
    activity_coupling: &'a Option<ActivityCoupling>,
    activities: &'a crate::components::planning::drama::activity::State,
    creative: ReviewCreativeView<'a>,
    directions: &'a Vec<Direction>,
    replaced: &'a Vec<Replacement>,
    retired_direction_references: Vec<RetiredDirectionReference<'a>>,
}
impl DramaState {
    pub fn review_model_view(&self) -> StateView<'_> {
        let creative = CreativeView::new(self, true);
        let referenced: std::collections::BTreeSet<_> = creative
            .events
            .iter()
            .filter_map(|event| event.source_direction.as_deref())
            .collect();
        StateView {
            activity_coupling: &self.activity_coupling,
            activities: &self.activities,
            creative: ReviewCreativeView {
                events: creative.events,
                hooks: creative.hooks,
                selected_payoff: creative.selected_payoff_hook_id,
                payoff_opening: creative.payoff_opening,
            },
            directions: &self.directions,
            replaced: &self.replaced,
            retired_direction_references: self
                .ended
                .iter()
                .filter(|retired| referenced.contains(retired.direction.core.id.as_str()))
                .map(|retired| RetiredDirectionReference {
                    id: &retired.direction.core.id,
                    exit: &retired.exit,
                    turn: retired.turn,
                    selections: retired
                        .direction
                        .core
                        .selections
                        .iter()
                        .map(|selection| RetiredSelectionReference {
                            actor: &selection.actor,
                            facet_id: &selection.facet.id,
                        })
                        .collect(),
                })
                .collect(),
        }
    }
}

/// A draw is identified by the branch boundary and explicit input, not prompt/trace bytes.
pub fn sampling_seed(root: &str, boundary: Option<&str>, input: &str) -> crate::Result<String> {
    #[derive(Serialize)]
    struct Seed<'a> {
        protocol: &'static str,
        root: &'a str,
        boundary: Option<&'a str>,
        input: &'a str,
    }
    Ok(serde_json::to_string(&Seed {
        protocol: "drama-draw-v2",
        root,
        boundary,
        input,
    })?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::planning::drama::{
        DirectionCore, Facet, RetiredDirection, Selection, Status,
        realization::{Realization, Relationship, Scale},
    };

    #[test]
    fn review_keeps_facts_and_references_without_archival_scheduling_payload() {
        let facets: Vec<Facet> = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/prompts/drama-facets.json"
        )))
        .unwrap();
        let direction = Direction {
            core: DirectionCore {
                id: "referenced".into(),
                selections: vec![Selection {
                    actor: "巧克力".into(),
                    facet: (&facets[0]).into(),
                    characterization: None,
                    stays_in: None,
                    realization: Realization {
                        scale: Scale::SingleBeat,
                        relationship: Relationship::Solo,
                    },
                }],
                created_turn: 1,
                created_at: "2026-09-06T08:00:00+09:00".into(),
                status: Status::Completed,
                evidence: vec![],
                reason: "archival detail".into(),
            },
            opening: None,
        };
        let mut state = DramaState::default();
        state.directions.push(direction.clone());
        for id in ["referenced", "unreferenced"] {
            let mut direction = direction.clone();
            direction.core.id = id.into();
            state.ended.push(RetiredDirection {
                direction,
                exit: ExitKind::Completed,
                turn: 3,
                reason: "archival reason".into(),
            });
        }
        state.creative.events.push(events::ActualEvent {
            id: "event".into(),
            source_direction: Some("referenced".into()),
            actors: vec!["巧克力".into()],
            cause: "cause".into(),
            matter: "matter".into(),
            changes: vec!["persistent result".into()],
            unresolved: vec!["promise".into()],
            player_dependency: None,
            status: events::EventStatus::Active,
            evidence: vec![],
        });
        state.creative.events.push(events::ActualEvent {
            id: "closed-event".into(),
            source_direction: Some("unreferenced".into()),
            actors: vec!["香草".into()],
            cause: "old cause".into(),
            matter: "old matter".into(),
            changes: vec![],
            unresolved: vec![],
            player_dependency: None,
            status: events::EventStatus::Completed,
            evidence: vec![],
        });
        state
            .creative
            .setup_attempted_event_ids
            .push("event".into());
        let archived = serde_json::to_value(&state).unwrap();
        let review = serde_json::to_value(state.review_model_view()).unwrap();
        assert_eq!(
            review["creative"]["events"],
            serde_json::json!([archived["creative"]["events"][0].clone()])
        );
        assert_eq!(review["directions"], archived["directions"]);
        assert_eq!(
            review["retired_direction_references"],
            serde_json::json!([{
                "id": "referenced", "exit": "completed", "turn": 3,
                "selections": [{"actor": "巧克力", "facet_id": facets[0].id}]
            }])
        );
        for field in [
            "ended",
            "appearances",
            "appearances_through",
            "pressure",
            "cooldown_remaining",
            "decided_at",
        ] {
            assert!(review.get(field).is_none(), "{field}");
        }
        assert!(review["creative"].get("setup_attempted").is_none());
        assert!(review["creative"].get("proposal_rejections").is_none());
        assert_eq!(serde_json::to_value(&state).unwrap(), archived);
        let planner = serde_json::to_value(CreativeView::new(&state, true)).unwrap();
        assert_eq!(planner["setup_attempted"], serde_json::json!(["event"]));
    }
}
