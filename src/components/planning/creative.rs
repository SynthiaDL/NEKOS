//! Creative task construction, deterministic selection and tentative lifecycle changes.
use super::designer::OpeningMode;
use super::identity::{CreativePreparationId, OpeningRevisionId, PlanningBoundaryId};
use super::tasks::{PlanningRequest, PlanningTask};
use crate::Result;
use crate::components::context::StoryContext;
use crate::components::error::Error as ComponentError;
use crate::components::planning::WorldPlanningSession;
use crate::components::planning::drama::ConfigChecked;
use crate::components::planning::drama::DramaConfig;
use crate::components::planning::drama::DramaState;
use crate::components::planning::drama::events::ComedyOpening;
use crate::components::planning::drama::events::ComedyOpenings;
use crate::components::planning::drama::events::ComedyReview;
use crate::components::planning::drama::events::HookProposals;
use crate::components::planning::drama::events::Opening;
use crate::components::planning::drama::events::Openings;
use crate::components::prompt::render_player_character;
use nekos_inference::types::CallOptions;
use nekos_inference::types::StructuredRequest;
use nekos_inference::types::{SchemaChecked, SchemaValue};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// Independent opportunities for newly selected actor/facet identities.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct FacetComedyDraws {
    enabled: bool,
    probability: f64,
    facets: Vec<FacetComedyDraw>,
    requested: bool,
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

/// Only generation input. The installed direction retains every selected facet.
#[derive(Clone, Serialize)]
pub(crate) struct ComedyTask {
    direction_id: String,
    selections: Vec<crate::components::planning::drama::Selection>,
}
#[derive(Clone, Serialize)]
pub(crate) struct ReactiveComedyTask {
    pub required_actors: Vec<String>,
    pub pending_requests: Vec<crate::components::planning::drama::activity::PendingRequest>,
}
#[derive(Clone, Serialize)]
pub(crate) struct ComedyEscalationTask {
    gag_id: String,
    origin: crate::components::planning::drama::events::RunningGagOrigin,
    premise: String,
    actors: Vec<String>,
    current_beat: usize,
    next_beat: usize,
    prior_beats: Vec<String>,
    past_soft_horizon: bool,
    allowed_decisions: Vec<super::designer::EscalationDecision>,
}
#[derive(Clone, Serialize)]
pub(crate) struct EnvironmentDesignTask {
    trigger_kind: crate::components::planning::drama::events::EnvironmentTriggerKind,
    departure_tier: crate::components::planning::drama::events::EnvironmentTier,
    recent_realized_environments:
        Vec<crate::components::planning::drama::events::RealizedEnvironment>,
}

fn same_origin<T: PartialEq>(actual: &T, expected: &T) -> Result<()> {
    if actual != expected {
        return Err(ComponentError::InvalidModelOutput(
            "creative result belongs to a different or expired preparation".into(),
        )
        .into());
    }
    Ok(())
}

#[derive(Clone)]
pub(crate) enum OpeningPlan {
    Comedy {
        task: ComedyTask,
        constraints: super::designer::OpeningConstraints,
        comedy: FacetComedyDraws,
        allow_gag_premise: bool,
    },
    Payoff {
        hook: crate::components::planning::drama::events::Hook,
        foreground: Vec<String>,
    },
    ReactiveComedy {
        task: ReactiveComedyTask,
        foreground: Vec<String>,
    },
    ComedyEscalation {
        task: ComedyEscalationTask,
        foreground: Vec<String>,
    },
    EnvironmentDesign {
        task: EnvironmentDesignTask,
        foreground: Vec<String>,
    },
}
impl OpeningPlan {
    fn comedy(&self) -> Option<&FacetComedyDraws> {
        match self {
            Self::Comedy { comedy, .. } => Some(comedy),
            Self::Payoff { .. }
            | Self::ReactiveComedy { .. }
            | Self::ComedyEscalation { .. }
            | Self::EnvironmentDesign { .. } => None,
        }
    }
    fn mode(&self) -> OpeningMode {
        match self {
            Self::Comedy { .. } => OpeningMode::Comedy,
            Self::Payoff { .. } => OpeningMode::Payoff,
            Self::ReactiveComedy { .. } => OpeningMode::ReactiveComedy,
            Self::ComedyEscalation { .. } => OpeningMode::ComedyEscalation,
            Self::EnvironmentDesign { .. } => OpeningMode::EnvironmentDesign,
        }
    }
    fn foreground(&self) -> &[String] {
        match self {
            Self::Comedy { constraints, .. } => &constraints.foreground,
            Self::Payoff { foreground, .. }
            | Self::ReactiveComedy { foreground, .. }
            | Self::ComedyEscalation { foreground, .. }
            | Self::EnvironmentDesign { foreground, .. } => foreground,
        }
    }
}
impl Serialize for OpeningPlan {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Self::Comedy { task, .. } => task.serialize(serializer),
            Self::Payoff { hook, .. } => hook.serialize(serializer),
            Self::ReactiveComedy { task, .. } => task.serialize(serializer),
            Self::ComedyEscalation { task, .. } => task.serialize(serializer),
            Self::EnvironmentDesign { task, .. } => task.serialize(serializer),
        }
    }
}
#[derive(Clone, Copy)]
enum CreativeRequest<'a> {
    Setups(&'a [&'a crate::components::planning::drama::events::ActualEvent]),
    Generate(&'a OpeningPlan),
    Review(&'a SelectedOpening),
    Revise {
        selected: &'a SelectedOpening,
        diagnosis: &'a ComedyReview,
    },
}
impl<'a> CreativeRequest<'a> {
    fn facet_comedy(self) -> Option<&'a FacetComedyDraws> {
        match self {
            Self::Setups(_) => None,
            Self::Generate(plan) => plan.comedy(),
            Self::Review(selected) | Self::Revise { selected, .. } => selected.facet_comedy(),
        }
    }
}
#[derive(Serialize)]
struct CreativeInput<'a, T> {
    phase: &'static str,
    scene: &'a str,
    player_character: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    candidate_count: Option<usize>,
    foreground: &'a [String],
    visible_changes: &'a Option<Vec<crate::components::planning::background::Perceptible>>,
    proposal_rejections: Vec<crate::components::planning::proposals::FeedbackView<'a>>,
    committed_turns: Vec<super::planner::requests::CommittedTurn<'a>>,
    current_time: &'a Option<String>,
    current_input: &'a str,
    task: &'a T,
    #[serde(skip_serializing_if = "Option::is_none")]
    facet_comedy: Option<&'a FacetComedyDraws>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selected_opening: Option<&'a ComedyOpening>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diagnosis: Option<&'a ComedyReview>,
}
pub(crate) struct CreativePlanning<'a> {
    origin: PlanningBoundaryId,
    preparation: CreativePreparationId,
    setups_applied: bool,
    state: DramaState,
    config: &'a DramaConfig<ConfigChecked>,
    context: &'a StoryContext,
    seed: String,
    input: String,
    foreground: Vec<String>,
    visible_changes: Option<Vec<crate::components::planning::background::Perceptible>>,
    through_time: Option<String>,
    turn: usize,
    attempt: &'a str,
    request_id: &'a str,
    opening: Option<OpeningPlan>,
}
/// A successfully prepared hook transition; application does not repeat validation or draws.
pub(crate) struct PreparedSetups {
    origin: CreativePreparationId,
    state: crate::components::planning::drama::events::CreativeState,
}
#[derive(Clone)]
enum SelectedContent {
    Comedy {
        task: ComedyTask,
        constraints: super::designer::OpeningConstraints,
        comedy: FacetComedyDraws,
        allow_gag_premise: bool,
        opening: ComedyOpening,
    },
    ReactiveComedy {
        task: ReactiveComedyTask,
        foreground: Vec<String>,
        opening: ComedyOpening,
    },
    Payoff {
        hook: crate::components::planning::drama::events::Hook,
        foreground: Vec<String>,
        opening: Opening,
    },
    Escalation {
        task: ComedyEscalationTask,
        foreground: Vec<String>,
        opening: ComedyOpening,
        closing_beat: bool,
    },
    Environment {
        task: EnvironmentDesignTask,
        foreground: Vec<String>,
        candidate: crate::components::planning::drama::events::EnvironmentCandidate,
    },
}

struct CreativeStepSettings<'a> {
    candidate_count: Option<usize>,
    history_window: usize,
    timeout_seconds: u64,
    instructions: &'a str,
}

pub(crate) struct SelectedOpening {
    origin: CreativePreparationId,
    revision: OpeningRevisionId,
    content: SelectedContent,
}
impl SelectedOpening {
    fn comedy_opening(&self) -> Option<&ComedyOpening> {
        match &self.content {
            SelectedContent::Comedy { opening, .. }
            | SelectedContent::ReactiveComedy { opening, .. }
            | SelectedContent::Escalation { opening, .. } => Some(opening),
            SelectedContent::Payoff { .. } | SelectedContent::Environment { .. } => None,
        }
    }

    fn facet_comedy(&self) -> Option<&FacetComedyDraws> {
        match &self.content {
            SelectedContent::Comedy { comedy, .. } => Some(comedy),
            SelectedContent::ReactiveComedy { .. }
            | SelectedContent::Escalation { .. }
            | SelectedContent::Payoff { .. }
            | SelectedContent::Environment { .. } => None,
        }
    }

    fn foreground(&self) -> &[String] {
        match &self.content {
            SelectedContent::Comedy { constraints, .. } => &constraints.foreground,
            SelectedContent::ReactiveComedy { foreground, .. }
            | SelectedContent::Escalation { foreground, .. }
            | SelectedContent::Payoff { foreground, .. }
            | SelectedContent::Environment { foreground, .. } => foreground,
        }
    }

    fn task_payload(&self) -> Result<Value> {
        Ok(match &self.content {
            SelectedContent::Comedy { task, .. } => serde_json::to_value(task)?,
            SelectedContent::ReactiveComedy { task, .. } => serde_json::to_value(task)?,
            SelectedContent::Escalation { task, .. } => serde_json::to_value(task)?,
            SelectedContent::Payoff { hook, .. } => serde_json::to_value(hook)?,
            SelectedContent::Environment { task, .. } => serde_json::to_value(task)?,
        })
    }
}
pub(crate) struct RevisedOpening {
    origin: OpeningRevisionId,
    opening: ComedyOpening,
}
enum OpeningOutcome {
    Empty { mode: OpeningMode, owner_id: String },
    EscalationDrop { gag_id: String },
    Selected(Box<SelectedOpening>),
}
pub(crate) struct OpeningSelection {
    origin: CreativePreparationId,
    trace: Value,
    outcome: OpeningOutcome,
}
impl OpeningSelection {
    pub(crate) fn selected_mut(&mut self) -> Option<&mut SelectedOpening> {
        match &mut self.outcome {
            OpeningOutcome::Selected(selected) => Some(selected),
            OpeningOutcome::Empty { .. } | OpeningOutcome::EscalationDrop { .. } => None,
        }
    }
}
#[cfg_attr(test, derive(Clone))]
pub(crate) struct CreativeUpdate {
    origin: PlanningBoundaryId,
    state: DramaState,
}
impl CreativeUpdate {
    pub(super) fn into_state(self, boundary: PlanningBoundaryId) -> Result<DramaState> {
        same_origin(&self.origin, &boundary)?;
        Ok(self.state)
    }
}
fn prepare_opening_plan(
    decision: &super::drama::RoundDecision,
    config: &DramaConfig<ConfigChecked>,
    input: &str,
    foreground: Vec<String>,
    state: &mut DramaState,
) -> Result<Option<OpeningPlan>> {
    match &decision.target {
        Some(super::drama::CreativeTarget::Payoff(id)) => {
            let hook = state
                .creative
                .hooks
                .iter()
                .find(|h| &h.id == id)
                .ok_or_else(|| {
                    ComponentError::InvalidModelOutput("decided payoff is missing".into())
                })?;
            Ok(Some(OpeningPlan::Payoff {
                hook: hook.clone(),
                foreground,
            }))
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
            let comedy = facet_comedy.clone();
            let selections: Vec<_> = direction
                .core
                .selections
                .iter()
                .filter(|s| comedy.includes(s))
                .cloned()
                .collect();
            let allow_gag_premise =
                state.creative.running_gag.is_none()
                    && direction.core.selections.iter().any(|s| {
                        s.realization.scale == super::drama::realization::Scale::MultiBeat
                    });
            let required = selections.iter().map(|s| s.actor.clone()).collect();
            let counterparts = selections
                .iter()
                .filter_map(|s| s.required_counterpart().map(str::to_owned))
                .collect();
            state.creative.opening_trace = Some(json!({"phase":"comedy","facet_comedy":&comedy}));
            Ok(comedy.requested.then_some(OpeningPlan::Comedy {
                task: ComedyTask {
                    direction_id: direction_id.clone(),
                    selections,
                },
                comedy,
                allow_gag_premise,
                constraints: super::designer::OpeningConstraints {
                    foreground,
                    required,
                    counterparts,
                },
            }))
        }
        Some(super::drama::CreativeTarget::ReactiveComedy {
            required_actors,
            pending_requests,
        }) => {
            state.creative.opening_trace = Some(json!({"phase":"reactive_comedy"}));
            Ok(Some(OpeningPlan::ReactiveComedy {
                task: ReactiveComedyTask {
                    required_actors: required_actors.clone(),
                    pending_requests: pending_requests.clone(),
                },
                foreground,
            }))
        }
        Some(super::drama::CreativeTarget::ComedyEscalation { gag_id }) => {
            let gag = state
                .creative
                .running_gag
                .as_ref()
                .filter(|g| g.id == *gag_id)
                .ok_or_else(|| {
                    ComponentError::InvalidModelOutput("decided running_gag is missing".into())
                })?;
            let esc_cfg = &config.event_designer().comedy_escalation;
            let next_beat = gag.current_beat + 1;
            let (allowed_decisions, past_soft_horizon) =
                super::designer::allowed_escalation_decisions(
                    next_beat,
                    esc_cfg.soft_beats,
                    esc_cfg.hard_max_beats,
                    input,
                );
            state.creative.opening_trace = Some(json!({
                "phase": "comedy_escalation",
                "gag_id": gag_id,
                "next_beat": next_beat,
                "allowed_decisions": &allowed_decisions,
                "past_soft_horizon": past_soft_horizon,
            }));
            Ok(Some(OpeningPlan::ComedyEscalation {
                task: ComedyEscalationTask {
                    gag_id: gag.id.clone(),
                    origin: gag.origin,
                    premise: gag.premise.clone(),
                    actors: gag.actors.clone(),
                    current_beat: gag.current_beat,
                    next_beat,
                    prior_beats: gag.prior_beats.clone(),
                    past_soft_horizon,
                    allowed_decisions,
                },
                foreground,
            }))
        }
        Some(super::drama::CreativeTarget::Environment {
            trigger_kind,
            departure_tier,
        }) => {
            state.creative.opening_trace = Some(json!({
                "phase": "environment_design",
                "trigger_kind": trigger_kind,
                "departure_tier": departure_tier,
            }));
            Ok(Some(OpeningPlan::EnvironmentDesign {
                task: EnvironmentDesignTask {
                    trigger_kind: *trigger_kind,
                    departure_tier: *departure_tier,
                    recent_realized_environments: state
                        .creative
                        .recent_realized_environments
                        .clone(),
                },
                foreground,
            }))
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
            Ok(None)
        }
        None => Ok(None),
    }
}

impl<'a> CreativePlanning<'a> {
    pub(crate) fn new(
        planner: &'a WorldPlanningSession<'a>,
        root: &str,
        attempt: &'a str,
        request_id: &'a str,
    ) -> Result<Option<Self>> {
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
        let turn = context.next_turn_number();
        let mut foreground = planner.state().background.foreground.clone();
        foreground.push(context.session.player_character.clone());
        let seed = crate::components::planning::drama::projection::sampling_seed(
            config
                .intervention()
                .sampling_seed
                .as_deref()
                .unwrap_or(root),
            context.session.last_turn_id.as_deref(),
            input,
        )?;
        let settled_foreground = foreground.clone();
        let mut state = state.clone();
        let opening = prepare_opening_plan(decision, config, input, foreground, &mut state)?;
        Ok(Some(Self {
            origin: planner.boundary_id(),
            preparation: CreativePreparationId::new(),
            setups_applied: false,
            state,
            config,
            context,
            seed,
            input: input.to_owned(),
            foreground: settled_foreground,
            visible_changes: planner.visible_changes().map(<[_]>::to_vec),
            through_time: planner.state().through_time.clone(),
            turn,
            attempt,
            request_id,
            opening,
        }))
    }
    fn step_settings(&self, task: PlanningTask) -> CreativeStepSettings<'_> {
        let ed = self.config.event_designer();
        match task {
            PlanningTask::Comedy => CreativeStepSettings {
                candidate_count: Some(ed.comedy.candidate_count),
                history_window: ed.comedy.history_window,
                timeout_seconds: ed.comedy.timeout_seconds,
                instructions: &ed.comedy.instructions,
            },
            PlanningTask::Setups => CreativeStepSettings {
                candidate_count: Some(ed.setups.candidate_count),
                history_window: ed.setups.history_window,
                timeout_seconds: ed.setups.timeout_seconds,
                instructions: &ed.setups.instructions,
            },
            PlanningTask::Payoff => CreativeStepSettings {
                candidate_count: Some(ed.payoff.candidate_count),
                history_window: ed.payoff.history_window,
                timeout_seconds: ed.payoff.timeout_seconds,
                instructions: &ed.payoff.instructions,
            },
            PlanningTask::ComedyReview => CreativeStepSettings {
                candidate_count: None,
                history_window: ed.comedy_review.history_window,
                timeout_seconds: ed.comedy_review.timeout_seconds,
                instructions: &ed.comedy_review.instructions,
            },
            PlanningTask::ComedyRevision => CreativeStepSettings {
                candidate_count: Some(1),
                history_window: ed.comedy_revision.history_window,
                timeout_seconds: ed.comedy_revision.timeout_seconds,
                instructions: &ed.comedy_revision.instructions,
            },
            PlanningTask::ReactiveComedy => CreativeStepSettings {
                candidate_count: Some(ed.reactive_comedy.candidate_count),
                history_window: ed.reactive_comedy.history_window,
                timeout_seconds: ed.reactive_comedy.timeout_seconds,
                instructions: &ed.reactive_comedy.instructions,
            },
            PlanningTask::ComedyEscalation => CreativeStepSettings {
                candidate_count: None,
                history_window: ed.comedy_escalation.history_window,
                timeout_seconds: ed.comedy_escalation.timeout_seconds,
                instructions: &ed.comedy_escalation.instructions,
            },
            PlanningTask::EnvironmentDesign => CreativeStepSettings {
                candidate_count: Some(ed.environment.candidate_count),
                history_window: ed.environment.history_window,
                timeout_seconds: ed.environment.timeout_seconds,
                instructions: &ed.environment.instructions,
            },
            _ => unreachable!("creative task"),
        }
    }
    pub(crate) fn timeout_seconds(&self, task: PlanningTask) -> u64 {
        self.step_settings(task).timeout_seconds
    }
    fn output_schema(&self, kind: PlanningTask) -> Result<Value> {
        Ok(match kind {
            PlanningTask::Setups => HookProposals::schema(
                &self
                    .state
                    .creative
                    .closed_unattempted()
                    .iter()
                    .map(|e| e.id.as_str())
                    .collect::<Vec<_>>(),
                self.config.event_designer().setups.candidate_count,
            )?,
            PlanningTask::ComedyReview => {
                serde_json::to_value(schemars::schema_for!(ComedyReview))?
            }
            PlanningTask::Comedy => {
                let allow_gag = matches!(
                    self.opening,
                    Some(OpeningPlan::Comedy {
                        allow_gag_premise: true,
                        ..
                    })
                );
                let mut schema =
                    ComedyOpenings::schema(self.config.event_designer().comedy.candidate_count)?;
                if !allow_gag {
                    schema["$defs"]["ComedyOpening"]["properties"]["gag_premise"] =
                        json!({"type": "null"});
                }
                schema
            }
            PlanningTask::ReactiveComedy => ComedyOpenings::schema(
                self.config.event_designer().reactive_comedy.candidate_count,
            )?,
            PlanningTask::ComedyEscalation => {
                let allowed = match &self.opening {
                    Some(OpeningPlan::ComedyEscalation { task, .. }) => &task.allowed_decisions,
                    _ => {
                        return Err(ComponentError::InvalidModelOutput(
                            "missing escalation plan".into(),
                        )
                        .into());
                    }
                };
                super::designer::ComedyEscalationOutput::schema(allowed)?
            }
            PlanningTask::ComedyRevision => ComedyOpenings::schema(1)?,
            PlanningTask::EnvironmentDesign => {
                crate::components::planning::drama::events::EnvironmentCandidates::schema(
                    self.config.event_designer().environment.candidate_count,
                )?
            }
            PlanningTask::Payoff => {
                Openings::schema(self.config.event_designer().payoff.candidate_count)?
            }
            _ => unreachable!("creative task"),
        })
    }
    fn task(&self, request: CreativeRequest<'_>) -> Result<PlanningRequest> {
        let (kind, task_payload, foreground, selected_opening, diagnosis) = match request {
            CreativeRequest::Setups(events) => (
                PlanningTask::Setups,
                serde_json::to_value(events)?,
                self.foreground.as_slice(),
                None,
                None,
            ),
            CreativeRequest::Generate(plan) => (
                plan.mode().task(),
                serde_json::to_value(plan)?,
                plan.foreground(),
                None,
                None,
            ),
            CreativeRequest::Review(selected) => (
                PlanningTask::ComedyReview,
                selected.task_payload()?,
                selected.foreground(),
                selected.comedy_opening(),
                None,
            ),
            CreativeRequest::Revise {
                selected,
                diagnosis,
            } => (
                PlanningTask::ComedyRevision,
                selected.task_payload()?,
                selected.foreground(),
                selected.comedy_opening(),
                Some(diagnosis),
            ),
        };
        let CreativeStepSettings {
            candidate_count,
            history_window,
            instructions,
            ..
        } = self.step_settings(kind);
        let mut selected_turns: BTreeSet<u64> =
            crate::components::context::recent_slice(&self.context.transcript, history_window)
                .iter()
                .map(|t| t.turn.turn_sequence)
                .collect();
        if let CreativeRequest::Generate(OpeningPlan::Payoff { hook, .. }) = request {
            for citation in hook
                .evidence
                .iter()
                .chain(hook.proposal.existing_evidence.iter())
            {
                if let Ok(turn) = u64::try_from(citation.turn) {
                    selected_turns.insert(turn);
                }
            }
        }
        let selected: Vec<_> = self
            .context
            .transcript
            .iter()
            .filter(|t| selected_turns.contains(&t.turn.turn_sequence))
            .collect();
        let payload = CreativeInput {
            scene: &self.context.scene_context,
            current_time: &self.through_time,
            foreground,
            visible_changes: &self.visible_changes,
            player_character: &self.context.session.player_character,
            current_input: &self.input,
            committed_turns: selected.iter().map(|t| (*t).into()).collect(),
            proposal_rejections: crate::components::planning::proposals::feedback_input(
                &self.state.creative.proposal_rejections,
            ),
            candidate_count,
            phase: match kind {
                PlanningTask::Setups => "setups",
                PlanningTask::Payoff => "payoff",
                PlanningTask::ComedyRevision => "revision",
                PlanningTask::ReactiveComedy => "reactive_comedy",
                PlanningTask::ComedyEscalation => "comedy_escalation",
                PlanningTask::EnvironmentDesign => "environment_design",
                _ => "comedy",
            },
            task: &task_payload,
            facet_comedy: request.facet_comedy(),
            selected_opening,
            diagnosis,
        };
        let schema = self.output_schema(kind)?;
        let mut task = PlanningRequest {
            task: kind,
            committed_turns: selected.iter().map(|t| t.turn.turn_sequence).collect(),
            request: StructuredRequest {
                logical_context: None,
                name: kind.label().into(),
                instructions: render_player_character(
                    instructions,
                    &self.context.session.player_character,
                ),
                options: CallOptions::default(),
                input: serde_json::to_string(&payload)?.into(),
                schema,
            },
        };
        task.bind(self.context, self.attempt, self.request_id)?;
        Ok(task)
    }
    pub(crate) fn setup_task(&self) -> Result<Option<PlanningRequest>> {
        let closed = self.state.creative.closed_unattempted();
        if closed.is_empty() {
            return Ok(None);
        }
        self.task(CreativeRequest::Setups(&closed)).map(Some)
    }
    pub(crate) fn prepare_setups(&self, raw: SchemaValue<SchemaChecked>) -> Result<PreparedSetups> {
        let value: HookProposals = raw.decode()?;
        let mut next = self.state.creative.clone();
        next.accept_hooks(
            &value,
            &self.context.committed_evidence()?,
            self.config.event_designer().setups.candidate_count,
            &self.seed,
            self.turn,
        )?;
        Ok(PreparedSetups {
            origin: self.preparation,
            state: next,
        })
    }
    pub(crate) fn accept_setups(&mut self, prepared: PreparedSetups) -> Result<()> {
        same_origin(&prepared.origin, &self.preparation)?;
        if self.setups_applied {
            return Err(ComponentError::InvalidModelOutput("setups already applied".into()).into());
        }
        self.state.creative = prepared.state;
        self.setups_applied = true;
        Ok(())
    }
    pub(crate) fn choose(&self, raw: SchemaValue<SchemaChecked>) -> Result<OpeningSelection> {
        let plan = self
            .opening
            .as_ref()
            .ok_or_else(|| ComponentError::InvalidModelOutput("no opening was decided".into()))?;
        let mode = plan.mode();
        let phase = mode.phase();
        let (mut trace, outcome) = match plan {
            OpeningPlan::Comedy {
                task,
                constraints,
                allow_gag_premise,
                comedy,
            } => {
                let mut result: ComedyOpenings = raw.decode()?;
                let valid = super::designer::valid_comedy_opening_indices(
                    &result,
                    constraints,
                    self.config.event_designer().comedy.candidate_count,
                    *allow_gag_premise,
                    &self.context.session.player_character,
                )?;
                self.pick_comedy_outcome(
                    mode,
                    &task.direction_id,
                    &valid,
                    &mut result.candidates,
                    |opening| SelectedContent::Comedy {
                        task: task.clone(),
                        constraints: constraints.clone(),
                        comedy: comedy.clone(),
                        allow_gag_premise: *allow_gag_premise,
                        opening,
                    },
                )
            }
            OpeningPlan::ReactiveComedy { task, foreground } => {
                let mut result: ComedyOpenings = raw.decode()?;
                let valid = super::designer::valid_reactive_comedy_indices(
                    &result,
                    foreground,
                    &self.context.session.player_character,
                    self.config.event_designer().reactive_comedy.candidate_count,
                )?;
                self.pick_comedy_outcome(
                    mode,
                    &format!("reactive-turn-{}", self.turn),
                    &valid,
                    &mut result.candidates,
                    |opening| SelectedContent::ReactiveComedy {
                        task: task.clone(),
                        foreground: foreground.clone(),
                        opening,
                    },
                )
            }
            OpeningPlan::Payoff { hook, foreground } => {
                let mut result: Openings = raw.decode()?;
                let constraints = super::designer::OpeningConstraints {
                    foreground: foreground.clone(),
                    required: vec![],
                    counterparts: vec![],
                };
                let valid = super::designer::valid_payoff_opening_indices(
                    &result,
                    &constraints,
                    self.config.event_designer().payoff.candidate_count,
                )?;
                if valid.is_empty() {
                    (
                        json!({"phase":phase,"valid_indices":[],"selected_index":null,"reason":"no eligible candidate"}),
                        OpeningOutcome::Empty {
                            mode,
                            owner_id: hook.id.clone(),
                        },
                    )
                } else {
                    let (index, point) = crate::components::planning::drama::pick(
                        &self.seed,
                        phase,
                        &vec![1; valid.len()],
                    );
                    let chosen = result.candidates.swap_remove(valid[index]);
                    (
                        json!({"phase":phase,"valid_indices":&valid,"point":point,"selected_index":valid[index]}),
                        OpeningOutcome::Selected(Box::new(SelectedOpening {
                            origin: self.preparation,
                            revision: OpeningRevisionId::new(),
                            content: SelectedContent::Payoff {
                                hook: hook.clone(),
                                foreground: foreground.clone(),
                                opening: chosen,
                            },
                        })),
                    )
                }
            }
            OpeningPlan::ComedyEscalation { task, foreground } => {
                let result: super::designer::ComedyEscalationOutput = raw.decode()?;
                super::designer::validate_escalation_output(
                    &result,
                    &task.allowed_decisions,
                    foreground,
                    &self.context.session.player_character,
                )?;
                match result.decision {
                    super::designer::EscalationDecision::Drop => (
                        json!({"phase":phase,"decision":"drop"}),
                        OpeningOutcome::EscalationDrop {
                            gag_id: task.gag_id.clone(),
                        },
                    ),
                    super::designer::EscalationDecision::Escalate
                    | super::designer::EscalationDecision::Resolve => {
                        let closing_beat =
                            result.decision == super::designer::EscalationDecision::Resolve;
                        let opening = result.opening.expect("checked");
                        (
                            json!({"phase":phase,"decision":result.decision,"next_beat":task.next_beat,"closing_beat":closing_beat}),
                            OpeningOutcome::Selected(Box::new(SelectedOpening {
                                origin: self.preparation,
                                revision: OpeningRevisionId::new(),
                                content: SelectedContent::Escalation {
                                    task: task.clone(),
                                    foreground: foreground.clone(),
                                    opening,
                                    closing_beat,
                                },
                            })),
                        )
                    }
                }
            }
            OpeningPlan::EnvironmentDesign { task, foreground } => {
                let result: crate::components::planning::drama::events::EnvironmentCandidates =
                    raw.decode()?;
                let mut deduped = super::designer::dedup_environment_candidates(
                    &result,
                    self.config.event_designer().environment.candidate_count,
                )?;
                if deduped.is_empty() {
                    (
                        json!({
                            "phase": phase,
                            "trigger_kind": task.trigger_kind,
                            "departure_tier": task.departure_tier,
                            "raw_count": result.candidates.len(),
                            "deduped_count": 0,
                            "selected_index": null,
                            "reason": "no eligible candidate",
                        }),
                        OpeningOutcome::Empty {
                            mode,
                            owner_id: format!("env-turn-{}", self.turn),
                        },
                    )
                } else {
                    let deduped_count = deduped.len();
                    let (index, point) = crate::components::planning::drama::pick(
                        &self.seed,
                        "environment-select-v1",
                        &vec![1; deduped_count],
                    );
                    let chosen = deduped.swap_remove(index);
                    (
                        json!({
                            "phase": phase,
                            "trigger_kind": task.trigger_kind,
                            "departure_tier": task.departure_tier,
                            "raw_count": result.candidates.len(),
                            "deduped_count": deduped_count,
                            "point": point,
                            "selected_index": index,
                            "condition": &chosen.condition,
                        }),
                        OpeningOutcome::Selected(Box::new(SelectedOpening {
                            origin: self.preparation,
                            revision: OpeningRevisionId::new(),
                            content: SelectedContent::Environment {
                                task: task.clone(),
                                foreground: foreground.clone(),
                                candidate: chosen,
                            },
                        })),
                    )
                }
            }
        };
        if let Some(comedy) = plan.comedy() {
            trace["facet_comedy"] = serde_json::to_value(comedy)?;
        }
        Ok(OpeningSelection {
            origin: self.preparation,
            trace,
            outcome,
        })
    }
    fn pick_comedy_outcome(
        &self,
        mode: OpeningMode,
        owner_id: &str,
        valid: &[usize],
        candidates: &mut Vec<ComedyOpening>,
        select: impl FnOnce(ComedyOpening) -> SelectedContent,
    ) -> (Value, OpeningOutcome) {
        let phase = mode.phase();
        if valid.is_empty() {
            (
                json!({"phase":phase,"valid_indices":[],"selected_index":null,"reason":"no eligible candidate"}),
                OpeningOutcome::Empty {
                    mode,
                    owner_id: owner_id.to_owned(),
                },
            )
        } else {
            let (index, point) =
                crate::components::planning::drama::pick(&self.seed, phase, &vec![1; valid.len()]);
            let chosen = candidates.swap_remove(valid[index]);
            (
                json!({"phase":phase,"valid_indices":&valid,"point":point,"selected_index":valid[index]}),
                OpeningOutcome::Selected(Box::new(SelectedOpening {
                    origin: self.preparation,
                    revision: OpeningRevisionId::new(),
                    content: select(chosen),
                })),
            )
        }
    }
    fn propose_running_gag(
        &mut self,
        id: String,
        origin: crate::components::planning::drama::events::RunningGagOrigin,
        premise: &str,
        actors: &[String],
    ) {
        if self.state.creative.running_gag.is_some() {
            return;
        }
        let npc_actors: Vec<String> = actors
            .iter()
            .filter(|a| *a != &self.context.session.player_character)
            .cloned()
            .collect();
        self.state.creative.running_gag =
            Some(crate::components::planning::drama::events::RunningGag {
                id,
                origin,
                premise: premise.trim().to_owned(),
                actors: npc_actors,
                current_beat: 0,
                prior_beats: vec![],
                pending_beat_review: true,
                pending_resolution: false,
                status: crate::components::planning::drama::events::RunningGagStatus::Proposed,
                end_reason: None,
                source_turn: self.turn,
            });
    }
    pub(crate) fn finish(mut self, selection: Option<OpeningSelection>) -> Result<CreativeUpdate> {
        if self.opening.is_some() != selection.is_some() {
            return Err(ComponentError::InvalidModelOutput(
                "creative selection does not match the decided task".into(),
            )
            .into());
        }
        if let Some(selection) = selection {
            same_origin(&selection.origin, &self.preparation)?;
            self.state.creative.opening_trace = Some(selection.trace);
            match selection.outcome {
                OpeningOutcome::Selected(selected) => {
                    let selected = *selected;
                    match selected.content {
                        SelectedContent::Payoff { hook, opening, .. } => {
                            self.state.creative.selected_payoff =
                                Some(crate::components::planning::drama::events::SelectedPayoff {
                                    hook_id: hook.id,
                                    opening,
                                });
                        }
                        SelectedContent::Comedy { task, opening, .. } => {
                            let premise = opening.gag_premise.clone();
                            let actors = opening.actors.clone();
                            self.state
                                .accept_comedy_opening(&task.direction_id, Some(opening))?;
                            if let Some(premise) = premise {
                                self.propose_running_gag(
                                    format!("gag-{}-turn-{}", task.direction_id, self.turn),
                                    crate::components::planning::drama::events::RunningGagOrigin::FacetComedy,
                                    &premise,
                                    &actors,
                                );
                            }
                        }
                        SelectedContent::ReactiveComedy { opening, .. } => {
                            let beat_id = format!("reactive-turn-{}", self.turn);
                            if let Some(premise) = opening
                                .gag_premise
                                .as_deref()
                                .filter(|p| !p.trim().is_empty())
                            {
                                self.propose_running_gag(
                                    format!("gag-{beat_id}"),
                                    crate::components::planning::drama::events::RunningGagOrigin::ReactiveComedy,
                                    premise,
                                    &opening.actors,
                                );
                            } else {
                                self.state.creative.pending_reactive_review = true;
                            }
                            self.state.creative.selected_comedy_beat = Some(
                                crate::components::planning::drama::events::SelectedComedyBeat {
                                    id: beat_id,
                                    kind: crate::components::planning::drama::events::StandaloneComedyKind::Reactive,
                                    opening,
                                },
                            );
                        }
                        SelectedContent::Escalation {
                            task,
                            opening,
                            closing_beat,
                            ..
                        } => {
                            let gag = self
                                .state
                                .creative
                                .running_gag
                                .as_mut()
                                .filter(|g| g.id == task.gag_id)
                                .ok_or_else(|| {
                                    ComponentError::InvalidModelOutput(
                                        "missing running_gag for escalation".into(),
                                    )
                                })?;
                            gag.pending_beat_review = true;
                            gag.pending_resolution = closing_beat;
                            self.state.creative.selected_comedy_beat = Some(
                                crate::components::planning::drama::events::SelectedComedyBeat {
                                    id: format!("escalation-{}-turn-{}", task.gag_id, self.turn),
                                    kind: crate::components::planning::drama::events::StandaloneComedyKind::Escalation {
                                        gag_id: task.gag_id,
                                    },
                                    opening,
                                },
                            );
                        }
                        SelectedContent::Environment {
                            task, candidate, ..
                        } => {
                            let id = format!("env-turn-{}", self.turn);
                            if task.trigger_kind
                                == crate::components::planning::drama::events::EnvironmentTriggerKind::MidScene
                            {
                                self.state.creative.environment_pressure = 0.0;
                            }
                            self.state.creative.selected_environment = Some(
                                crate::components::planning::drama::events::SelectedEnvironmentProposal {
                                    id: id.clone(),
                                    trigger_kind: task.trigger_kind,
                                    departure_tier: task.departure_tier,
                                    condition: candidate.condition.clone(),
                                    sensory_details: candidate.sensory_details,
                                    source_turn: self.turn,
                                },
                            );
                            self.state.creative.pending_environment_review = Some(
                                crate::components::planning::drama::events::PendingEnvironmentReview {
                                    id,
                                    trigger_kind: task.trigger_kind,
                                    departure_tier: task.departure_tier,
                                    condition: candidate.condition,
                                    turn: self.turn,
                                },
                            );
                        }
                    }
                }
                OpeningOutcome::Empty {
                    mode: OpeningMode::Comedy,
                    owner_id,
                } => {
                    self.state.accept_comedy_opening(&owner_id, None)?;
                }
                OpeningOutcome::Empty {
                    mode: OpeningMode::Payoff,
                    owner_id,
                } => {
                    self.state.creative.record_empty_payoff(
                        &owner_id,
                        self.turn,
                        self.config.event_designer().payoff.empty_backoff_turns,
                    );
                }
                OpeningOutcome::Empty {
                    mode: OpeningMode::ReactiveComedy | OpeningMode::EnvironmentDesign,
                    ..
                } => {}
                OpeningOutcome::EscalationDrop { gag_id } => {
                    let mut gag = self
                        .state
                        .creative
                        .running_gag
                        .take()
                        .filter(|g| g.id == gag_id)
                        .ok_or_else(|| {
                            ComponentError::InvalidModelOutput(
                                "missing running_gag for drop".into(),
                            )
                        })?;
                    gag.pending_beat_review = false;
                    gag.pending_resolution = false;
                    gag.status =
                        crate::components::planning::drama::events::RunningGagStatus::Dropped;
                    gag.end_reason = Some("escalation_drop".into());
                    self.state.creative.ended_running_gags.push(gag);
                    self.state.creative.selected_comedy_beat = None;
                }
                OpeningOutcome::Empty {
                    mode: OpeningMode::ComedyEscalation,
                    ..
                } => {
                    return Err(ComponentError::InvalidModelOutput(
                        "comedy escalation cannot be empty".into(),
                    )
                    .into());
                }
            }
        }
        Ok(CreativeUpdate {
            origin: self.origin,
            state: self.state,
        })
    }
}
impl CreativePlanning<'_> {
    pub(crate) fn player(&self) -> &str {
        &self.context.session.player_character
    }
    pub(crate) fn opening_task(&self) -> Result<Option<PlanningRequest>> {
        self.opening
            .as_ref()
            .map(|plan| self.task(CreativeRequest::Generate(plan)))
            .transpose()
    }
}
pub(crate) fn decode_comedy_review(raw: SchemaValue<SchemaChecked>) -> Result<ComedyReview> {
    Ok(raw.decode()?)
}

impl SelectedOpening {
    pub(crate) fn review_task(
        &self,
        creative: &CreativePlanning<'_>,
    ) -> Result<Option<PlanningRequest>> {
        same_origin(&self.origin, &creative.preparation)?;
        if !creative.config.event_designer().comedy_review_enabled
            || self.comedy_opening().is_none()
        {
            return Ok(None);
        }
        creative.task(CreativeRequest::Review(self)).map(Some)
    }
    pub(crate) fn revision_task(
        &self,
        creative: &CreativePlanning<'_>,
        diagnosis: &ComedyReview,
    ) -> Result<Option<PlanningRequest>> {
        same_origin(&self.origin, &creative.preparation)?;
        if !diagnosis.requires_revision() {
            return Ok(None);
        }
        creative
            .task(CreativeRequest::Revise {
                selected: self,
                diagnosis,
            })
            .map(Some)
    }
    pub(crate) fn prepare_revision(
        &self,
        raw: SchemaValue<SchemaChecked>,
        player: &str,
    ) -> Result<RevisedOpening> {
        let mut value: ComedyOpenings = raw.decode()?;
        if value.candidates.len() != 1 {
            return Err(ComponentError::InvalidModelOutput(
                "opening revision must return exactly one candidate".into(),
            )
            .into());
        }
        let candidate = value.candidates.remove(0);
        let original = self.comedy_opening().ok_or_else(|| {
            ComponentError::InvalidModelOutput("only comedy openings can be revised".into())
        })?;
        let same_members = |a: &[String], b: &[String]| {
            a.iter().collect::<BTreeSet<_>>() == b.iter().collect::<BTreeSet<_>>()
        };
        let valid_structure = match &self.content {
            SelectedContent::Comedy {
                allow_gag_premise,
                constraints,
                ..
            } => super::designer::valid_comedy_opening(
                &candidate,
                constraints,
                *allow_gag_premise,
                player,
            ),
            SelectedContent::ReactiveComedy { foreground, .. } => {
                super::designer::valid_reactive_comedy_opening(&candidate, foreground, player)
            }
            SelectedContent::Escalation { foreground, .. } => {
                super::designer::valid_escalation_opening(
                    &candidate,
                    original.mode,
                    foreground,
                    player,
                )
            }
            SelectedContent::Payoff { .. } | SelectedContent::Environment { .. } => false,
        };
        if !valid_structure
            || candidate.mode != original.mode
            || !same_members(&candidate.actors, &original.actors)
            || !same_members(&candidate.selection_actors, &original.selection_actors)
            || candidate.gag_premise != original.gag_premise
        {
            return Err(ComponentError::InvalidModelOutput(
                "opening revision must preserve selected casting, eligibility, and gag_premise"
                    .into(),
            )
            .into());
        }
        Ok(RevisedOpening {
            origin: self.revision,
            opening: candidate,
        })
    }
    pub(crate) fn accept_revision(&mut self, value: RevisedOpening) -> Result<()> {
        same_origin(&value.origin, &self.revision)?;
        match &mut self.content {
            SelectedContent::Comedy { opening, .. }
            | SelectedContent::ReactiveComedy { opening, .. }
            | SelectedContent::Escalation { opening, .. } => *opening = value.opening,
            SelectedContent::Payoff { .. } | SelectedContent::Environment { .. } => {
                return Err(ComponentError::InvalidModelOutput(
                    "only comedy openings can be revised".into(),
                )
                .into());
            }
        }
        self.revision = OpeningRevisionId::new();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn checked<T: schemars::JsonSchema>(value: Value) -> SchemaValue<SchemaChecked> {
        StructuredRequest {
            logical_context: None,
            name: "fixture".into(),
            instructions: String::new(),
            input: "".into(),
            options: CallOptions::default(),
            schema: serde_json::to_value(schemars::schema_for!(T)).unwrap(),
        }
        .check_output(value)
        .unwrap()
    }

    use crate::components::planning::drama::events::ActualEvent;
    use crate::components::planning::drama::events::Citation;
    use crate::components::planning::drama::events::EventStatus;
    use nekos_contracts::persistence::Session;

    fn empty_context() -> StoryContext {
        StoryContext {
            session: Session {
                id: "session".into(),
                player_character: "嘉祥".into(),
                last_turn_id: None,
                context_revision: 0,
                scene_id: None,
                fork_origin: None,
            },
            transcript: vec![],
            current_time: "2026-10-01T12:00:00Z".into(),
            scene_context: String::new(),
        }
    }

    #[test]
    fn comedy_draw_is_stable_bounded_and_independent_of_candidate_selection() {
        use crate::components::planning::drama::events::FacetComedyConfig;
        let selections: Vec<_> = [("a", "facet", true), ("b", "facet", true)]
            .into_iter()
            .collect();
        let mut results = BTreeSet::new();
        for n in 0..128 {
            let seed = format!("branch:parent:{n}");
            let before = crate::components::planning::drama::pick(&seed, "opening", &[1; 5]);
            let config = FacetComedyConfig {
                enabled: true,
                probability: 0.25,
            };
            let draw = FacetComedyDraws::prepare_eligible(&config, &seed, &selections);
            assert_eq!(
                draw,
                FacetComedyDraws::prepare_eligible(&config, &seed, &selections)
            );
            let mut reversed = selections.clone();
            reversed.reverse();
            let reverse_draw = FacetComedyDraws::prepare_eligible(&config, &seed, &reversed);
            assert!(draw.facets.iter().eq(reverse_draw.facets.iter().rev()));
            let alone = FacetComedyDraws::prepare_eligible(&config, &seed, &selections[..1]);
            assert_eq!(alone.facets[0], draw.facets[0]);
            assert!(!FacetComedyDraws::prepare_eligible(&config, &seed, &[]).requested);
            assert!(
                draw.facets
                    .iter()
                    .all(|f| f.eligible && (0.0..1.0).contains(&f.roll.unwrap()))
            );
            assert_ne!(draw.facets[0].roll, draw.facets[1].roll);
            results.insert(draw.requested);
            assert!(
                !FacetComedyDraws::prepare_eligible(
                    &FacetComedyConfig {
                        enabled: true,
                        probability: 0.0
                    },
                    &seed,
                    &selections
                )
                .requested
            );
            assert!(
                FacetComedyDraws::prepare_eligible(
                    &FacetComedyConfig {
                        enabled: true,
                        probability: 1.0
                    },
                    &seed,
                    &selections
                )
                .requested
            );
            let disabled = FacetComedyDraws::prepare_eligible(
                &FacetComedyConfig {
                    enabled: false,
                    probability: 1.0,
                },
                &seed,
                &selections,
            );
            assert!(disabled.facets.iter().all(|f| f.roll.is_none()));
            assert!(!disabled.requested);
            let ineligible = FacetComedyDraws::prepare_eligible(
                &FacetComedyConfig {
                    enabled: true,
                    probability: 1.0,
                },
                &seed,
                &[("a", "facet", false)],
            );
            assert!(!ineligible.requested);
            assert!(!ineligible.facets[0].eligible);
            assert!(ineligible.facets[0].roll.is_none());
            let all = FacetComedyDraws::prepare_eligible(
                &FacetComedyConfig {
                    enabled: true,
                    probability: 1.0,
                },
                &seed,
                &selections,
            );
            assert!(
                selections
                    .iter()
                    .all(|(actor, facet_id, _)| all.includes_actor_facet(actor, facet_id))
            );
            assert_eq!(
                before,
                crate::components::planning::drama::pick(&seed, "opening", &[1; 5])
            );
        }
        assert_eq!(results.len(), 2);
    }

    #[test]
    fn setup_prepared_hooks_apply_the_checked_transition_without_reinterpreting_the_proposal() {
        let config = crate::components::planning::config::file::load_drama_config(
            std::path::Path::new("planning.toml"),
        )
        .unwrap()
        .unwrap();
        let context = empty_context();
        let mut state = DramaState::default();
        state.creative.events.push(ActualEvent {
            id: "event".into(),
            source_direction: None,
            actors: vec!["巧克力".into()],
            cause: "earlier action".into(),
            matter: "finished task".into(),
            changes: vec![],
            unresolved: vec![],
            player_dependency: None,
            status: EventStatus::Completed,
            evidence: vec![Citation { turn: 1 }],
        });
        let mut creative = CreativePlanning {
            origin: PlanningBoundaryId::new(),
            preparation: CreativePreparationId::new(),
            setups_applied: false,
            state,
            config: &config,
            context: &context,
            seed: "seed".into(),
            input: String::new(),
            foreground: vec![],
            visible_changes: None,
            through_time: None,
            turn: 2,
            attempt: "attempt",
            request_id: "request",
            opening: None,
        };
        // Active events are ignored by setups; only closed unattempted events enter the task batch.
        for index in 0..3 {
            let mut recent = creative.state.creative.events[0].clone();
            recent.id = format!("active-{index}");
            recent.status = EventStatus::Active;
            recent.evidence = vec![Citation { turn: index + 2 }];
            creative.state.creative.events.push(recent);
        }
        let setup_request = creative.setup_task().unwrap().unwrap();
        let payload: Value = serde_json::from_str(&setup_request.request.input.text()).unwrap();
        assert_eq!(payload["task"][0]["id"], "event");
        assert!(payload.get("recent_events").is_none());
        assert!(
            setup_request
                .request
                .check_output(json!({"events":[{"event_id":"active-0","candidates":[]}]}))
                .is_err()
        );
        assert!(
            setup_request
                .request
                .check_output(json!({"events":[{"event_id":"event","candidates":[]}]}))
                .is_ok()
        );
        let prepared = creative.prepare_setups(checked::<HookProposals>(json!({"events":[{"event_id":"event","candidates":[{"detail":"a note","existing_evidence":null,"trigger_window":"later when tidying up","earliest_time":null}]}]}))).unwrap();
        assert!(creative.state.creative.hooks.is_empty());
        let duplicate = PreparedSetups {
            origin: prepared.origin,
            state: prepared.state.clone(),
        };
        let foreign = PreparedSetups {
            origin: CreativePreparationId::new(),
            state: prepared.state.clone(),
        };
        let before = creative.state.clone();
        assert!(creative.accept_setups(foreign).is_err());
        assert_eq!(creative.state, before);
        creative.accept_setups(prepared).unwrap();
        let after = creative.state.clone();
        assert!(creative.accept_setups(duplicate).is_err());
        assert_eq!(creative.state, after);
        assert_eq!(creative.state.creative.setup_attempted_event_ids, ["event"]);
        assert_eq!(creative.state.creative.hooks.len(), 1);
        assert_eq!(creative.state.creative.hooks[0].proposal.detail, "a note");
    }

    #[test]
    fn payoff_task_unions_older_hook_evidence_turns_with_history_window() {
        use crate::components::context::TranscriptTurn;
        use crate::components::planning::drama::events::{Hook, HookCandidate, HookStatus};
        use nekos_contracts::persistence::ArchivedTurn;

        let config = crate::components::planning::config::file::load_drama_config(
            std::path::Path::new("planning.toml"),
        )
        .unwrap()
        .unwrap();
        let history_window = config.event_designer().payoff.history_window;
        let total_turns = history_window + 4;
        let transcript: Vec<TranscriptTurn> = (1..=total_turns)
            .map(|n| TranscriptTurn {
                turn: ArchivedTurn {
                    id: format!("turn-{n}"),
                    session_id: "session".into(),
                    parent_turn_id: (n > 1).then(|| format!("turn-{}", n - 1)),
                    request_id: format!("req-{n}"),
                    turn_sequence: n as u64,
                    user_input: format!("input-{n}"),
                    end_time: "2026-10-01T12:00:00Z".into(),
                },
                narrative: format!("narrative-{n}"),
            })
            .collect();
        let context = StoryContext {
            session: Session {
                id: "session".into(),
                player_character: "嘉祥".into(),
                last_turn_id: Some(format!("turn-{total_turns}")),
                context_revision: 0,
                scene_id: None,
                fork_origin: None,
            },
            transcript,
            current_time: "2026-10-01T12:30:00Z".into(),
            scene_context: String::new(),
        };
        // Cite turn 1 (existing_evidence), turn 2 (evidence, duplicated), and a recent turn
        // inside history_window to verify union, deduplication, and chronological ordering.
        let recent_turn = total_turns - 1;
        let hook = Hook {
            id: "old-hook".into(),
            event_id: "old-event".into(),
            proposal: HookCandidate {
                detail: "early setup detail".into(),
                existing_evidence: Some(Citation { turn: 1 }),
                trigger_window: "later".into(),
                earliest_time: None,
            },
            status: HookStatus::Ready,
            evidence: vec![
                Citation { turn: 2 },
                Citation { turn: 2 },
                Citation { turn: recent_turn },
            ],
            ready_since: Some(3),
            payoff_backoff_until_turn: None,
            created_turn: 2,
        };
        let creative = CreativePlanning {
            origin: PlanningBoundaryId::new(),
            preparation: CreativePreparationId::new(),
            setups_applied: false,
            state: DramaState::default(),
            config: &config,
            context: &context,
            seed: "seed".into(),
            input: "continue".into(),
            foreground: vec!["巧克力".into()],
            visible_changes: None,
            through_time: None,
            turn: total_turns + 1,
            attempt: "attempt",
            request_id: "request",
            opening: Some(OpeningPlan::Payoff {
                hook,
                foreground: vec!["巧克力".into()],
            }),
        };

        let task = creative.opening_task().unwrap().unwrap();
        let mut expected: Vec<u64> = vec![1, 2];
        expected.extend(((total_turns - history_window + 1) as u64)..=(total_turns as u64));
        assert_eq!(task.committed_turns, expected);

        let payload: Value = serde_json::from_str(&task.request.input.text()).unwrap();
        assert!(payload.get("recent_events").is_none());
        let payload_turns: Vec<u64> = payload["committed_turns"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["turn"].as_u64().unwrap())
            .collect();
        assert_eq!(payload_turns, expected);
        let authority = task
            .request
            .logical_context
            .as_ref()
            .unwrap()
            .authority
            .as_ref()
            .unwrap();
        let expected_ids: Vec<String> = expected.iter().map(|n| format!("turn-{n}")).collect();
        assert_eq!(authority.committed_turn_ids, expected_ids);
    }

    #[test]
    fn selected_opening_rejects_casting_changes_and_accepts_a_prepared_revision() {
        let original = ComedyOpening {
            mode: crate::components::planning::drama::events::ComedyBeatMode::Closing,
            setup: "first".into(),
            foil_or_ally: Some("foil".into()),
            key_line: "line".into(),
            new_details: vec![],
            actors: vec!["a".into(), "b".into()],
            selection_actors: vec!["a".into()],
            unresolved: "continue".into(),
            gag_premise: None,
        };
        let mut selected = SelectedOpening {
            origin: CreativePreparationId::new(),
            revision: OpeningRevisionId::new(),
            content: SelectedContent::Comedy {
                allow_gag_premise: true,
                comedy: FacetComedyDraws::prepare_eligible(
                    &crate::components::planning::drama::events::FacetComedyConfig {
                        enabled: true,
                        probability: 0.25,
                    },
                    "test",
                    &[],
                ),
                task: ComedyTask {
                    direction_id: "fixture".into(),
                    selections: vec![],
                },
                constraints: super::super::designer::OpeningConstraints {
                    foreground: vec!["a".into(), "b".into()],
                    required: vec!["a".into()],
                    counterparts: vec!["b".into()],
                },
                opening: original.clone(),
            },
        };
        let mut invalid = original.clone();
        invalid.actors.push("c".into());
        assert!(
            selected
                .prepare_revision(
                    checked::<ComedyOpenings>(json!({"candidates":[invalid]})),
                    "player"
                )
                .is_err()
        );
        assert_eq!(selected.comedy_opening(), Some(&original));
        let mut revised = original;
        revised.setup = "revised".into();
        let prepared = selected
            .prepare_revision(
                checked::<ComedyOpenings>(json!({"candidates":[revised]})),
                "player",
            )
            .unwrap();
        let mut other = SelectedOpening {
            origin: CreativePreparationId::new(),
            revision: OpeningRevisionId::new(),
            content: selected.content.clone(),
        };
        let foreign = selected
            .prepare_revision(
                checked::<ComedyOpenings>(json!({"candidates":[revised]})),
                "player",
            )
            .unwrap();
        let before = other.comedy_opening().cloned();
        assert!(other.accept_revision(foreign).is_err());
        assert_eq!(other.comedy_opening().cloned(), before);
        let stale = selected
            .prepare_revision(
                checked::<ComedyOpenings>(json!({"candidates":[revised]})),
                "player",
            )
            .unwrap();
        selected.accept_revision(prepared).unwrap();
        let after = selected.comedy_opening().cloned();
        assert!(selected.accept_revision(stale).is_err());
        assert_eq!(selected.comedy_opening().cloned(), after);
        assert_eq!(selected.comedy_opening().unwrap().setup, "revised");
        assert_eq!(selected.comedy_opening().unwrap().actors, ["a", "b"]);
    }
    fn ready_payoff_hook() -> crate::components::planning::drama::events::Hook {
        use crate::components::planning::drama::events::HookCandidate;
        use crate::components::planning::drama::events::HookStatus;
        crate::components::planning::drama::events::Hook {
            id: "ready".into(),
            event_id: "event".into(),
            proposal: HookCandidate {
                detail: "existing detail".into(),
                existing_evidence: None,
                trigger_window: "when the time comes".into(),
                earliest_time: None,
            },
            status: HookStatus::Ready,
            evidence: vec![],
            ready_since: Some(1),
            payoff_backoff_until_turn: None,
            created_turn: 1,
        }
    }
    fn settle(planner: &mut WorldPlanningSession) {
        use crate::components::planning::WorldUpdate;
        use crate::components::planning::drama::{Eligibility, InterventionAssessment};
        use crate::components::planning::output::WorldPlanningUpdate;
        let foreground = planner.drama_config().unwrap().characters().to_vec();
        let assessment = InterventionAssessment {
            eligibility: foreground
                .iter()
                .map(|actor| Eligibility {
                    actor: actor.clone(),
                    available: false,
                    present: false,
                    exclusions: vec![],
                    active_facets: vec![],
                })
                .collect(),
            reviews: vec![],
            block_new_reason: None,
            facts: crate::components::planning::drama::events::FactReview::default(),
            activity_turns: vec![],
            required_actors: vec![],
            pending_requests: vec![],
        };
        let value = WorldPlanningUpdate {
            background: crate::components::planning::background::BackgroundUpdate {
                target_time: planner.context().current_time.clone(),
                foreground,
                visible: vec![],
                updates: vec![],
            },
            drama: Some(assessment),
            appearances: vec![],
        };
        WorldUpdate::new(value)
            .prepare(planner)
            .unwrap()
            .apply(planner)
            .unwrap();
    }
    fn creative_test_settings() -> crate::components::planning::config::CheckedPlanningConfig {
        let config = crate::components::planning::config::file::PlanningConfigFile::load(
            std::path::Path::new("planning.toml"),
        )
        .unwrap()
        .resolve_checked(std::path::Path::new("."))
        .unwrap()
        .unwrap();
        let (mut planning, drama) = config.into_unchecked();
        planning.relationships.enabled = false;
        crate::components::planning::config::CheckedPlanningConfig::new(planning, drama).unwrap()
    }
    fn settled_planner(payoff: bool) -> WorldPlanningSession<'static> {
        static SETTINGS: std::sync::OnceLock<
            crate::components::planning::config::CheckedPlanningConfig,
        > = std::sync::OnceLock::new();
        let settings = SETTINGS.get_or_init(creative_test_settings);
        let mut world = crate::components::planning::state::PlanningState::default();
        if payoff {
            world
                .drama
                .as_mut()
                .unwrap()
                .creative
                .hooks
                .push(ready_payoff_hook());
        }
        let mut planner = WorldPlanningSession::new(
            world,
            settings,
            empty_context(),
            "continue".into(),
            "root".into(),
        )
        .unwrap();
        settle(&mut planner);
        planner
    }
    #[test]
    fn creative_updates_reject_other_sessions_stale_boundaries_and_reapplication_atomically() {
        let mut owner = settled_planner(false);
        let mut other = settled_planner(false);
        let update = CreativePlanning::new(&owner, "root", "attempt", "request")
            .unwrap()
            .unwrap()
            .finish(None)
            .unwrap();
        let before = other.state().clone();
        assert!(other.apply_creative_state(update.clone()).is_err());
        assert_eq!(other.state(), &before);
        let stale = CreativePlanning::new(&owner, "root", "attempt", "request")
            .unwrap()
            .unwrap()
            .finish(None)
            .unwrap();
        owner.apply_creative_state(update.clone()).unwrap();
        let after = owner.state().clone();
        assert!(owner.apply_creative_state(update).is_err());
        assert_eq!(owner.state(), &after);
        let after = owner.state().clone();
        assert!(owner.apply_creative_state(stale).is_err());
        assert_eq!(owner.state(), &after);
        assert!(
            CreativePlanning::new(&owner, "root", "attempt", "request")
                .unwrap()
                .is_none()
        );
    }
    fn payoff_selection(creative: &CreativePlanning<'_>) -> OpeningSelection {
        let candidates: Vec<_> = (0..creative.config.event_designer().payoff.candidate_count)
            .map(|_| Opening {
                beginning: "begin".into(),
                new_details: vec![],
                actors: vec!["巧克力".into()],
                selection_actors: vec!["巧克力".into()],
                unresolved: "continue".into(),
            })
            .collect();
        creative
            .choose(checked::<Openings>(json!({"candidates": candidates})))
            .unwrap()
    }
    #[test]
    fn selected_variants_preserve_generation_task_and_review_projection() {
        use super::super::designer::EscalationDecision;
        use crate::components::planning::drama::events::{
            EnvironmentTier, EnvironmentTriggerKind, RunningGagOrigin,
        };
        let planner = settled_planner(true);
        let mut creative = CreativePlanning::new(&planner, "root", "attempt", "request")
            .unwrap()
            .unwrap();
        let foreground = vec!["巧克力".into()];
        let comedy = json!({"mode":"closing","setup":"setup",
            "foil_or_ally":null,"key_line":"line","new_details":[],"actors":foreground,
            "selection_actors":[],"unresolved":"continue","gag_premise":null});
        let payoff = json!({"beginning":"begin","new_details":[],"actors":foreground,
            "selection_actors":[],"unresolved":"continue"});
        let plans = [
            (
                OpeningPlan::Comedy {
                    task: ComedyTask {
                        direction_id: "direction".into(),
                        selections: vec![],
                    },
                    constraints: super::super::designer::OpeningConstraints {
                        foreground: foreground.clone(),
                        required: vec![],
                        counterparts: vec![],
                    },
                    comedy: FacetComedyDraws::prepare_eligible(
                        &creative.config.event_designer().facet_comedy,
                        "seed",
                        &[],
                    ),
                    allow_gag_premise: false,
                },
                json!({"candidates":[comedy.clone()]}),
            ),
            (
                OpeningPlan::ReactiveComedy {
                    task: ReactiveComedyTask {
                        required_actors: vec![],
                        pending_requests: vec![],
                    },
                    foreground: foreground.clone(),
                },
                json!({"candidates":[comedy.clone()]}),
            ),
            (
                OpeningPlan::ComedyEscalation {
                    task: ComedyEscalationTask {
                        gag_id: "gag".into(),
                        origin: RunningGagOrigin::ReactiveComedy,
                        premise: "premise".into(),
                        actors: foreground.clone(),
                        current_beat: 1,
                        next_beat: 2,
                        prior_beats: vec!["first beat".into()],
                        past_soft_horizon: false,
                        allowed_decisions: vec![EscalationDecision::Resolve],
                    },
                    foreground: foreground.clone(),
                },
                json!({"decision":"resolve","opening":comedy}),
            ),
            (
                OpeningPlan::Payoff {
                    hook: ready_payoff_hook(),
                    foreground: foreground.clone(),
                },
                json!({"candidates":vec![payoff; 2]}),
            ),
            (
                OpeningPlan::EnvironmentDesign {
                    task: EnvironmentDesignTask {
                        trigger_kind: EnvironmentTriggerKind::MidScene,
                        departure_tier: EnvironmentTier::Everyday,
                        recent_realized_environments: vec![],
                    },
                    foreground,
                },
                json!({"candidates":[{"condition":"sunlight","sensory_details":["warm"]}]}),
            ),
        ];
        for (plan, raw) in plans {
            let expected_task = serde_json::to_value(&plan).unwrap();
            let expected_foreground = plan.foreground().to_vec();
            let expected_comedy = plan.comedy().cloned();
            creative.opening = Some(plan);
            let request = creative.opening_task().unwrap().unwrap();
            let generation: Value = serde_json::from_str(&request.request.input.text()).unwrap();
            let selection = creative
                .choose(request.request.check_output(raw).unwrap())
                .unwrap();
            let OpeningOutcome::Selected(selected) = selection.outcome else {
                panic!("expected selected opening")
            };
            assert_eq!(selected.task_payload().unwrap(), expected_task);
            assert_eq!(selected.foreground(), expected_foreground);
            assert_eq!(selected.facet_comedy(), expected_comedy.as_ref());
            if selected.comedy_opening().is_some() {
                let request = creative.task(CreativeRequest::Review(&selected)).unwrap();
                let review: Value = serde_json::from_str(&request.request.input.text()).unwrap();
                for field in ["task", "foreground", "facet_comedy"] {
                    assert_eq!(review[field], generation[field], "{field}");
                }
                assert_eq!(
                    review["selected_opening"],
                    serde_json::to_value(selected.comedy_opening()).unwrap()
                );
            }
        }
    }

    #[test]
    fn selections_cannot_cross_preparations() {
        let planner = settled_planner(true);
        let a = CreativePlanning::new(&planner, "root", "attempt", "request")
            .unwrap()
            .unwrap();
        let b = CreativePlanning::new(&planner, "root", "attempt", "request")
            .unwrap()
            .unwrap();
        let mut left = payoff_selection(&a);
        let selected = left.selected_mut().unwrap();
        assert!(selected.review_task(&b).is_err());
        assert!(b.finish(Some(left)).is_err());
        assert!(a.finish(None).is_err());
    }
    #[test]
    fn diagnostics_and_prompt_edits_do_not_change_creative_selection() {
        let planning = creative_test_settings();
        let characters = planning.characters.clone();
        let first = planning.drama().cloned().unwrap();
        let mut second: DramaConfig = first.clone().into_unchecked();
        second.event_designer_mut().payoff.instructions = "independent replacement prompt".into();
        let second = second.check(&characters).unwrap();
        let context = empty_context();
        let mut world = crate::components::planning::state::PlanningState::default();
        world.background.foreground = vec!["巧克力".into()];
        world
            .drama
            .as_mut()
            .unwrap()
            .creative
            .hooks
            .push(ready_payoff_hook());
        let mut changed = world.clone();
        let state = changed.drama.as_mut().unwrap();
        state.last_trace = Some(json!({"diagnostic_only":"changed"}));
        state.creative.opening_trace = Some(json!({"diagnostic_only":"also changed"}));
        let mut left = WorldPlanningSession::new(
            world,
            &planning,
            context.clone(),
            "continue".into(),
            "root".into(),
        )
        .unwrap();
        let second_planning = crate::components::planning::config::CheckedPlanningConfig::new(
            crate::components::planning::config::PlanningConfig::from_data(
                planning.planner().clone(),
            ),
            Some(second.clone()),
        )
        .unwrap();
        let mut right = WorldPlanningSession::new(
            changed,
            &second_planning,
            context.clone(),
            "continue".into(),
            "root".into(),
        )
        .unwrap();
        settle(&mut left);
        settle(&mut right);
        let a = CreativePlanning::new(&left, "root", "attempt", "request")
            .unwrap()
            .unwrap();
        let b = CreativePlanning::new(&right, "root", "attempt", "request")
            .unwrap()
            .unwrap();
        assert_eq!(a.seed, b.seed);

        assert_ne!(
            a.opening_task().unwrap().unwrap().request.instructions,
            b.opening_task().unwrap().unwrap().request.instructions
        );
        assert!(
            !b.opening_task()
                .unwrap()
                .unwrap()
                .request
                .input
                .text()
                .contains("diagnostic_only")
        );
        let candidates: Vec<_> = (0..first.event_designer().payoff.candidate_count)
            .map(|n| Opening {
                beginning: format!("candidate-{n}"),
                new_details: vec![],
                actors: vec!["巧克力".into()],
                selection_actors: vec!["巧克力".into()],
                unresolved: "continue".into(),
            })
            .collect();
        let raw = json!({"candidates":candidates});
        let selected_a = a.choose(checked::<Openings>(raw.clone())).unwrap();
        let selected_b = b.choose(checked::<Openings>(raw)).unwrap();
        left.apply_creative_state(a.finish(Some(selected_a)).unwrap())
            .unwrap();
        right
            .apply_creative_state(b.finish(Some(selected_b)).unwrap())
            .unwrap();
        assert_eq!(
            left.state()
                .drama
                .as_ref()
                .unwrap()
                .creative
                .selected_payoff,
            right
                .state()
                .drama
                .as_ref()
                .unwrap()
                .creative
                .selected_payoff
        );
    }

    #[test]
    fn single_beat_rejects_gag_premise_and_two_tier_escalation_enforces_schema_bounds() {
        use super::super::designer::{
            ComedyEscalationOutput, EscalationDecision, OpeningConstraints,
            allowed_escalation_decisions, valid_comedy_opening_indices, validate_escalation_output,
        };
        use super::super::drama::events::{ComedyBeatMode, ComedyOpening, ComedyOpenings};

        let constraints = OpeningConstraints {
            foreground: vec!["a".into(), "b".into()],
            required: vec!["a".into()],
            counterparts: vec!["b".into()],
        };
        let with_premise = ComedyOpenings {
            candidates: vec![ComedyOpening {
                mode: ComedyBeatMode::Volley,
                setup: "setup".into(),
                foil_or_ally: Some("foil".into()),
                key_line: "line".into(),
                new_details: vec![],
                actors: vec!["a".into(), "b".into()],
                selection_actors: vec!["a".into()],
                unresolved: "next".into(),
                gag_premise: Some("ongoing bit".into()),
            }],
        };
        assert!(valid_comedy_opening_indices(&with_premise, &constraints, 3, false, "player").is_err());
        assert_eq!(
            valid_comedy_opening_indices(&with_premise, &constraints, 3, true, "player").unwrap(),
            vec![0]
        );

        // Two-tier beat control (soft_beats = 3, hard_max_beats = 5)
        let (b2, past2) = allowed_escalation_decisions(2, 3, 5, "");
        assert_eq!(
            b2,
            vec![
                EscalationDecision::Escalate,
                EscalationDecision::Resolve,
                EscalationDecision::Drop
            ]
        );
        assert!(!past2);

        let (b3_blank, past3_blank) = allowed_escalation_decisions(3, 3, 5, "   ");
        assert_eq!(
            b3_blank,
            vec![EscalationDecision::Resolve, EscalationDecision::Drop]
        );
        assert!(!past3_blank);
        let schema_blank = ComedyEscalationOutput::schema(&b3_blank).unwrap();
        let schema_required = schema_blank["required"].as_array().unwrap();
        assert!(schema_required.contains(&json!("opening")));
        assert!(!schema_required.contains(&json!("drop_reason")));
        let enum_vals = schema_blank["properties"]["decision"]["enum"]
            .as_array()
            .unwrap();
        assert_eq!(enum_vals, &vec![json!("resolve"), json!("drop")]);

        let (b3_input, past3_input) = allowed_escalation_decisions(3, 3, 5, "player chimes in");
        assert_eq!(
            b3_input,
            vec![
                EscalationDecision::Escalate,
                EscalationDecision::Resolve,
                EscalationDecision::Drop
            ]
        );
        assert!(past3_input);

        let (b5, past5) = allowed_escalation_decisions(5, 3, 5, "player chimes in");
        assert_eq!(
            b5,
            vec![EscalationDecision::Resolve, EscalationDecision::Drop]
        );
        assert!(!past5);
        let escalate_out = ComedyEscalationOutput {
            decision: EscalationDecision::Escalate,
            opening: Some(ComedyOpening {
                mode: ComedyBeatMode::Volley,
                setup: "s".into(),
                foil_or_ally: Some("f".into()),
                key_line: "l".into(),
                new_details: vec![],
                actors: vec!["a".into()],
                selection_actors: vec!["a".into()],
                unresolved: "u".into(),
                gag_premise: None,
            }),
        };
        assert!(
            validate_escalation_output(&escalate_out, &b5, &["a".into(), "b".into()], "player")
                .is_err()
        );
    }
}
