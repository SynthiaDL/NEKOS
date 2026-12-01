//! Explicit model and sampling projections; archival and diagnostic data stay out.
use super::{ActivityCoupling, DramaState, Replacement, Status, brief::FacetBrief, events};
use crate::components::planning::proposals::FeedbackView;
use crate::components::planning::proposals::HookView;
use crate::components::planning::proposals::feedback_input;
use crate::components::planning::proposals::hook_projection;
use serde::Serialize;

fn is_empty_slice<T>(slice: &[T]) -> bool {
    slice.is_empty()
}

#[derive(Debug, Clone, Serialize)]
pub struct CreativeView<'a> {
    pub proposal_rejections: Vec<FeedbackView<'a>>,
    pub hooks: Vec<HookView<'a>>,
    #[serde(rename = "selected_payoff")]
    pub selected_payoff_hook_id: Option<&'a String>,
    pub payoff_opening: Option<&'a events::Opening>,
}
impl<'a> CreativeView<'a> {
    pub fn new(state: &'a DramaState, live_only: bool) -> Self {
        let c = &state.creative;
        Self {
            proposal_rejections: feedback_input(&c.proposal_rejections),
            hooks: c
                .hooks
                .iter()
                .filter(|h| !live_only || h.status.is_open())
                .map(|h| hook_projection(h, c.hook_plan_blocked(&h.id)))
                .collect(),
            selected_payoff_hook_id: c.selected_payoff.as_ref().map(|p| &p.hook_id),
            payoff_opening: c.selected_payoff.as_ref().map(|p| &p.opening),
        }
    }
}

/// Minimal premise & evidence for the single payoff hook selected this turn.
#[derive(Serialize)]
pub struct ReviewSelectedPayoffView<'a> {
    pub hook_id: &'a str,
    pub detail: &'a str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<usize>,
}

/// Slim direction selection for Review (strips facet.id/characters/impact and characterization.id).
#[derive(Serialize)]
pub struct ReviewSelectionView<'a> {
    pub actor: &'a str,
    pub facet: FacetBrief<'a>,
    pub realization: &'a super::realization::Realization,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub characterization: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stays_in: Option<&'a str>,
}

/// Slim direction for Review (omits archival `created_at`/`evidence`/`reason` and opening, which lives in `proposal_catalog`).
#[derive(Serialize)]
pub struct ReviewDirectionView<'a> {
    pub id: &'a str,
    pub selections: Vec<ReviewSelectionView<'a>>,
    pub created_turn: usize,
    pub status: &'a Status,
}

/// Review projection of drama state: excludes open hook pool, activity tables, and proposal duplicates.
#[derive(Serialize)]
pub struct StateView<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    activity_coupling: Option<&'a ActivityCoupling>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selected_payoff: Option<ReviewSelectedPayoffView<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    directions: Vec<ReviewDirectionView<'a>>,
    #[serde(skip_serializing_if = "is_empty_slice")]
    replaced: &'a [Replacement],
}

impl StateView<'_> {
    pub fn is_empty(&self) -> bool {
        self.activity_coupling.is_none()
            && self.selected_payoff.is_none()
            && self.directions.is_empty()
            && self.replaced.is_empty()
    }
}

impl DramaState {
    pub fn review_model_view(&self) -> StateView<'_> {
        let selected_payoff = self.creative.selected_payoff.as_ref().and_then(|sel| {
            self.creative
                .hooks
                .iter()
                .find(|h| h.id == sel.hook_id)
                .map(|h| ReviewSelectedPayoffView {
                    hook_id: &h.id,
                    detail: &h.proposal.detail,
                    evidence: h.evidence.iter().map(|c| c.turn).collect(),
                })
        });
        let directions = self
            .directions
            .iter()
            .map(|d| ReviewDirectionView {
                id: &d.core.id,
                selections: d
                    .core
                    .selections
                    .iter()
                    .map(|s| ReviewSelectionView {
                        actor: &s.actor,
                        facet: FacetBrief::from(&s.facet),
                        realization: &s.realization,
                        characterization: s
                            .characterization
                            .as_ref()
                            .map(|c| c.characterization.as_str()),
                        stays_in: s.stays_in.as_deref(),
                    })
                    .collect(),
                created_turn: d.core.created_turn,
                status: &d.core.status,
            })
            .collect();
        StateView {
            activity_coupling: self.activity_coupling.as_ref(),
            selected_payoff,
            directions,
            replaced: &self.replaced,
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
        Direction, DirectionCore, ExitKind, Facet, RetiredDirection, Selection, Status,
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
        state.creative.hooks.push(events::Hook {
            id: "hook-open".into(),
            proposal: events::HookCandidate {
                detail: "open detail".into(),
                existing_evidence: Some(events::Citation { turn: 1 }),
                trigger_window: "later".into(),
                earliest_time: None,
            },
            status: events::HookStatus::Established,
            evidence: vec![events::Citation { turn: 1 }],
            ready_since: None,
            payoff_backoff_until_turn: None,
            created_turn: 2,
            created_at: "2026-09-06T08:05:00+09:00".into(),
        });
        state.creative.hooks.push(events::Hook {
            id: "hook-closed".into(),
            proposal: events::HookCandidate {
                detail: "closed detail".into(),
                existing_evidence: Some(events::Citation { turn: 1 }),
                trigger_window: "done".into(),
                earliest_time: None,
            },
            status: events::HookStatus::Recovered,
            evidence: vec![events::Citation { turn: 1 }, events::Citation { turn: 2 }],
            ready_since: Some(2),
            payoff_backoff_until_turn: None,
            created_turn: 2,
            created_at: "2026-09-06T08:05:00+09:00".into(),
        });
        let archived = serde_json::to_value(&state).unwrap();
        let review = serde_json::to_value(state.review_model_view()).unwrap();
        assert!(review.get("activities").is_none());
        assert!(review.get("creative").is_none());
        assert!(review.get("selected_payoff").is_none());
        assert_eq!(review["directions"][0]["id"], "referenced");
        assert!(review["directions"][0].get("created_at").is_none());
        assert!(review["directions"][0].get("evidence").is_none());
        assert!(review["directions"][0].get("reason").is_none());
        assert!(review["directions"][0].get("opening").is_none());
        assert!(review["directions"][0]["selections"][0]["facet"].get("characters").is_none());
        assert!(review["directions"][0]["selections"][0]["facet"].get("impact").is_none());
        assert!(review.get("retired_direction_references").is_none());
        for field in [
            "ended",
            "appearances",
            "appearances_through",
            "pressure",
            "cooldown_remaining",
            "decided_at",
            "hooks",
            "activities",
        ] {
            assert!(review.get(field).is_none(), "{field}");
        }
        assert_eq!(serde_json::to_value(&state).unwrap(), archived);
        let planner = serde_json::to_value(CreativeView::new(&state, true)).unwrap();
        assert_eq!(planner["hooks"].as_array().unwrap().len(), 1);
        assert_eq!(planner["hooks"][0]["id"], "hook-open");
        assert_eq!(
            planner["hooks"][0]["created_at"],
            "2026-09-06T08:05:00+09:00"
        );
    }

    #[test]
    fn review_selected_payoff_flattens_evidence_while_persisted_state_keeps_citations() {
        let mut state = DramaState::default();
        state.creative.hooks.push(events::Hook {
            id: "hook-open".into(),
            proposal: events::HookCandidate {
                detail: "open detail".into(),
                existing_evidence: Some(events::Citation { turn: 1 }),
                trigger_window: "later".into(),
                earliest_time: None,
            },
            status: events::HookStatus::Ready,
            evidence: vec![events::Citation { turn: 1 }],
            ready_since: Some(2),
            payoff_backoff_until_turn: None,
            created_turn: 2,
            created_at: "2026-09-06T08:05:00+09:00".into(),
        });
        state.creative.selected_payoff = Some(events::SelectedPayoff {
            hook_id: "hook-open".into(),
            opening: events::Opening {
                beginning: "开端".into(),
                new_details: vec![],
                actors: vec!["巧克力".into()],
                selection_actors: vec!["巧克力".into()],
                unresolved: "待展开".into(),
            },
        });
        let review = serde_json::to_value(state.review_model_view()).unwrap();
        assert_eq!(review["selected_payoff"]["hook_id"], "hook-open");
        assert_eq!(review["selected_payoff"]["detail"], "open detail");
        assert_eq!(review["selected_payoff"]["evidence"], serde_json::json!([1]));
        let persisted = serde_json::to_value(&state).unwrap();
        assert_eq!(
            persisted["creative"]["hooks"][0]["evidence"],
            serde_json::json!([{"turn": 1}])
        );
        state.creative.hooks[0].evidence.clear();
        let review_empty = serde_json::to_value(state.review_model_view()).unwrap();
        assert!(review_empty["selected_payoff"].get("evidence").is_none());
    }
}
