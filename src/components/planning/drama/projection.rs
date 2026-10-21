//! Explicit model and sampling projections; archival and diagnostic data stay out.
use super::{
    ActivityCoupling, AppearanceBatch, Direction, DramaState, Metrics, PendingAllocation,
    Replacement, RetiredDirection, events,
};
use crate::components::planning::proposals::FeedbackView;
use crate::components::planning::proposals::HookView;
use crate::components::planning::proposals::feedback_input;
use crate::components::planning::proposals::hook_projection;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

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
                .filter(|h| {
                    !live_only
                        || !matches!(
                            h.status,
                            events::HookStatus::Recovered | events::HookStatus::Invalidated
                        )
                })
                .map(|h| hook_projection(h, c.hook_plan_blocked(&h.id)))
                .collect(),
            setup_attempted_event_ids: &c.setup_attempted_event_ids,
            selected_payoff_hook_id: c.selected_payoff.as_ref().map(|p| &p.hook_id),
            payoff_opening: c.selected_payoff.as_ref().map(|p| &p.opening),
        }
    }
}

#[derive(Serialize)]
pub struct StateView<'a> {
    activity_coupling: &'a Option<ActivityCoupling>,
    topology: &'a crate::components::planning::drama::topology::State,
    creative: CreativeView<'a>,
    pending_allocation: &'a Option<PendingAllocation>,
    appearances: &'a Vec<AppearanceBatch>,
    #[serde(rename = "appearances_through")]
    appearances_through_turn: &'a usize,
    missed_facets: &'a BTreeMap<String, BTreeMap<String, u64>>,
    pressure: &'a f64,
    cooldown_remaining: &'a usize,
    directions: &'a Vec<Direction>,
    decided_at: &'a Option<String>,
    replaced: &'a Vec<Replacement>,
    history: &'a Vec<Vec<String>>,
    facet_history: &'a BTreeMap<String, Vec<String>>,
    ended: &'a Vec<RetiredDirection>,
    window_turns: &'a Vec<usize>,
    metrics: &'a Option<Metrics>,
    protected_actors: &'a BTreeSet<String>,
}
impl DramaState {
    pub fn model_view(&self) -> StateView<'_> {
        StateView {
            activity_coupling: &self.activity_coupling,
            topology: &self.topology,
            creative: CreativeView::new(self, false),
            pending_allocation: &self.pending_allocation,
            appearances: &self.appearances,
            appearances_through_turn: &self.appearances_through_turn,
            missed_facets: &self.missed_facets,
            pressure: &self.pressure,
            cooldown_remaining: &self.cooldown_remaining,
            directions: &self.directions,
            decided_at: &self.decided_at,
            replaced: &self.replaced,
            history: &self.cast_history,
            facet_history: &self.facet_history,
            ended: &self.ended,
            window_turns: &self.window_turns,
            metrics: &self.metrics,
            protected_actors: &self.protected_actors,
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
