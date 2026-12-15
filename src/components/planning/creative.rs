//! Local handoff of selected creative opportunities to the writer.
use super::drama::events::{ComedyPermission, ContinuationMode, PendingEnvironmentReview};
use super::identity::PlanningBoundaryId;
use crate::Result;
use crate::components::error::Error as ComponentError;
use crate::components::planning::WorldPlanningSession;
use crate::components::planning::drama::{ConfigChecked, DramaConfig, DramaState};
use serde::Serialize;
use serde_json::json;

/// Independent opportunities for newly selected actor/facet identities.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct FacetComedyDraws {
    enabled: bool,
    probability: f64,
    facets: Vec<FacetComedyDraw>,
    pub(super) requested: bool,
}
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct FacetComedyDraw {
    actor: String,
    facet_id: String,
    eligible: bool,
    roll: Option<f64>,
    requested: bool,
}
impl FacetComedyDraws {
    pub(crate) fn prepare_eligible(
        config: &crate::components::planning::drama::events::FacetComedyConfig,
        seed: &str,
        candidates: &[(&str, &str, bool)],
    ) -> Self {
        let facets: Vec<_> = candidates
            .iter()
            .map(|&(actor, facet_id, eligible)| {
                let roll = (config.enabled && eligible).then(|| {
                    crate::components::planning::drama::roll_f64(
                        seed,
                        &format!("facet-comedy-v1\n{actor:?}\n{facet_id:?}"),
                    )
                });
                FacetComedyDraw {
                    actor: actor.to_owned(),
                    facet_id: facet_id.to_owned(),
                    eligible,
                    requested: roll.is_some_and(|value| value < config.probability),
                    roll,
                }
            })
            .collect();
        Self {
            enabled: config.enabled,
            probability: config.probability,
            requested: facets.iter().any(|f| f.requested),
            facets,
        }
    }
    pub(crate) fn includes_actor_facet(&self, actor: &str, facet_id: &str) -> bool {
        self.facets
            .iter()
            .any(|f| f.requested && f.actor == actor && f.facet_id == facet_id)
    }
    fn includes(&self, selection: &crate::components::planning::drama::Selection) -> bool {
        self.includes_actor_facet(&selection.actor, &selection.facet.id)
    }
}

#[cfg_attr(test, derive(Clone))]
pub(crate) struct CreativeUpdate {
    origin: PlanningBoundaryId,
    state: DramaState,
}
impl CreativeUpdate {
    pub(super) fn into_state(self, boundary: PlanningBoundaryId) -> Result<DramaState> {
        if self.origin != boundary {
            return Err(ComponentError::InvalidModelOutput(
                "creative result belongs to a different or expired preparation".into(),
            )
            .into());
        }
        Ok(self.state)
    }
}
fn assign_opportunity(
    decision: &super::drama::RoundDecision,
    config: &DramaConfig<ConfigChecked>,
    input: &str,
    turn: usize,
    state: &mut DramaState,
) -> Result<()> {
    match &decision.target {
        Some(super::drama::CreativeTarget::Payoff(id)) => {
            state.creative.selected_payoff = Some(super::drama::events::SelectedPayoff {
                hook_id: id.clone(),
            });
            state.creative.opening_trace = Some(json!({"phase":"payoff","hook_id":id}));
        }
        Some(super::drama::CreativeTarget::Comedy {
            direction_id,
            facet_comedy,
        }) => {
            let direction = state
                .directions
                .iter()
                .find(|d| &d.core.id == direction_id)
                .ok_or_else(|| {
                    ComponentError::InvalidModelOutput("decided allocation is missing".into())
                })?;
            state.creative.opening_trace =
                Some(json!({"phase":"facet_comedy","facet_comedy":facet_comedy}));
            if facet_comedy.requested {
                let selections = direction
                    .core
                    .selections
                    .iter()
                    .filter(|s| facet_comedy.includes(s));
                let single_beat = selections
                    .clone()
                    .all(|s| s.realization.scale == super::drama::realization::Scale::SingleBeat);
                let actors: Vec<_> = selections.map(|s| s.actor.clone()).collect();
                if actors.is_empty() {
                    return Err(ComponentError::InvalidModelOutput(
                        "facet comedy has no selected actor".into(),
                    )
                    .into());
                }
                state.creative.comedy_permission = Some(ComedyPermission::Facet {
                    actors,
                    single_beat,
                });
            }
        }
        Some(super::drama::CreativeTarget::ReactiveComedy {
            interaction_targets,
        }) => {
            state.creative.opening_trace = Some(json!({"phase":"reactive_comedy"}));
            state.creative.comedy_permission = Some(ComedyPermission::Reactive {
                interaction_targets: interaction_targets.clone(),
            });
        }
        Some(super::drama::CreativeTarget::ComedyEscalation { gag_id }) => {
            let gag = state
                .creative
                .running_gag
                .as_mut()
                .filter(|g| g.id == *gag_id)
                .ok_or_else(|| {
                    ComponentError::InvalidModelOutput("decided running_gag is missing".into())
                })?;
            let next_beat = gag.current_beat + 1;
            let mode = config
                .event_designer()
                .comedy_escalation
                .continuation_mode(next_beat, input);
            // This reserves a turn, not a performed beat. Only Events can advance it.
            gag.pending_beat_review = true;
            gag.pending_resolution = mode == ContinuationMode::ClosingOnly;
            state.creative.opening_trace = Some(json!({
                "phase": "comedy_escalation",
                "gag_id": gag_id,
                "next_beat": next_beat,
                "continuation_mode": mode,
            }));
        }
        Some(super::drama::CreativeTarget::Environment {
            trigger_kind,
            departure_tier,
        }) => {
            state.creative.opening_trace = Some(json!({
                "phase": "environment_opportunity",
                "trigger_kind": trigger_kind,
                "departure_tier": departure_tier,
            }));
            state.creative.pending_environment_review = Some(PendingEnvironmentReview {
                id: format!("env-turn-{turn}"),
                trigger_kind: *trigger_kind,
                departure_tier: *departure_tier,
                turn,
            });
        }
        Some(super::drama::CreativeTarget::WishSurface {
            wish_id,
            surface_mode,
        }) => {
            state.creative.opening_trace = Some(json!({
                "phase": "wish_surface",
                "wish_id": wish_id,
                "surface_mode": surface_mode,
            }));
        }
        None => {}
    }
    Ok(())
}

impl CreativeUpdate {
    pub(crate) fn prepare(planner: &WorldPlanningSession<'_>) -> Result<Option<Self>> {
        if planner.has_pending_ordinary_draw() {
            return Err(ComponentError::InvalidModelOutput(
                "world planning: pending ordinary draw must be resolved before creative design"
                    .into(),
            )
            .into());
        }
        let decision = planner.creative_decision();
        if !decision.allow_event_design {
            return Ok(None);
        }
        let config = planner.drama_config()?;
        let context = planner.context();
        let input = planner.input();
        let state = planner.state().drama.as_ref().ok_or_else(|| {
            ComponentError::InvalidModelOutput("creative decision requires a drama state".into())
        })?;
        let mut state = state.clone();
        assign_opportunity(
            decision,
            config,
            input,
            context.next_turn_number(),
            &mut state,
        )?;
        Ok(Some(Self {
            origin: planner.boundary_id(),
            state,
        }))
    }
}
#[cfg(test)]
#[path = "creative_tests.rs"]
mod tests;
