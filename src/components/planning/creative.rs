//! Creative task construction, deterministic selection and tentative lifecycle changes.
use super::designer::OpeningMode;
use super::identity::{CreativePreparationId, OpeningRevisionId, PlanningBoundaryId};
use super::tasks::{PlanningRequest, PlanningTask};
use crate::Result;
use crate::components::context::{HistoryPolicy, StoryContext};
use crate::components::error::Error as ComponentError;
use crate::components::planning::WorldPlanningSession;
use crate::components::planning::drama::ConfigChecked;
use crate::components::planning::drama::DramaConfig;
use crate::components::planning::drama::DramaState;
use crate::components::planning::drama::events::ComedyOpening;
use crate::components::planning::drama::events::ComedyOpenings;
use crate::components::planning::drama::events::ComedyOpeningsChecked;
use crate::components::planning::drama::events::ComedyReview;
use crate::components::planning::drama::events::ComedyReviewChecked;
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
#[derive(Clone)]
pub(crate) struct ComedyTask {
    direction_id: String,
    selections: Vec<crate::components::planning::drama::Selection>,
}

#[derive(Serialize)]
struct ComedySelectionView<'a> {
    actor: &'a str,
    facet: crate::components::planning::drama::brief::FacetBrief<'a>,
    realization: &'a crate::components::planning::drama::realization::Realization,
    #[serde(skip_serializing_if = "Option::is_none")]
    characterization: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stays_in: Option<&'a str>,
}

#[derive(Serialize)]
struct ComedyTaskView<'a> {
    selections: Vec<ComedySelectionView<'a>>,
}

impl ComedyTask {
    fn view(&self) -> ComedyTaskView<'_> {
        ComedyTaskView {
            selections: self
                .selections
                .iter()
                .map(|s| ComedySelectionView {
                    actor: &s.actor,
                    facet: crate::components::planning::drama::brief::FacetBrief::from(&s.facet),
                    realization: &s.realization,
                    characterization: s
                        .characterization
                        .as_ref()
                        .map(|c| c.characterization.as_str()),
                    stays_in: s.stays_in.as_deref(),
                })
                .collect(),
        }
    }
}

#[derive(Serialize)]
struct PayoffHookView<'a> {
    detail: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    earliest_time: Option<&'a str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    evidence: Vec<usize>,
}

impl<'a> PayoffHookView<'a> {
    fn from_hook(hook: &'a crate::components::planning::drama::events::Hook) -> Self {
        let evidence: BTreeSet<usize> = hook.evidence.iter().map(|citation| citation.turn).collect();
        Self {
            detail: &hook.detail,
            earliest_time: hook.earliest_time.as_deref(),
            evidence: evidence.into_iter().collect(),
        }
    }
}

#[derive(Clone, Serialize)]
pub(crate) struct ReactiveComedyTask {
    pub required_actors: Vec<String>,
    pub pending_requests: Vec<crate::components::planning::drama::activity::PendingRequest>,
}
#[derive(Clone)]
pub(crate) struct ComedyEscalationTask {
    gag_id: String,
    premise: String,
    actors: Vec<String>,
    next_beat: usize,
    prior_beats: Vec<String>,
    past_soft_horizon: bool,
    allowed_decisions: Vec<super::designer::EscalationDecision>,
}

#[derive(Serialize)]
struct ComedyEscalationTaskView<'a> {
    premise: &'a str,
    actors: &'a [String],
    next_beat: usize,
    prior_beats: &'a [String],
    past_soft_horizon: bool,
    allowed_decisions: &'a [super::designer::EscalationDecision],
}

impl ComedyEscalationTask {
    fn view(&self) -> ComedyEscalationTaskView<'_> {
        ComedyEscalationTaskView {
            premise: &self.premise,
            actors: &self.actors,
            next_beat: self.next_beat,
            prior_beats: &self.prior_beats,
            past_soft_horizon: self.past_soft_horizon,
            allowed_decisions: &self.allowed_decisions,
        }
    }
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
            Self::Comedy { task, .. } => task.view().serialize(serializer),
            Self::Payoff { hook, .. } => PayoffHookView::from_hook(hook).serialize(serializer),
            Self::ReactiveComedy { task, .. } => task.serialize(serializer),
            Self::ComedyEscalation { task, .. } => task.view().serialize(serializer),
            Self::EnvironmentDesign { task, .. } => task.serialize(serializer),
        }
    }
}
#[derive(Clone, Copy)]
enum CreativeRequest<'a> {
    Generate(&'a OpeningPlan),
    Review(&'a SelectedOpening),
    Revise {
        selected: &'a SelectedOpening,
        diagnosis: &'a ComedyReview<ComedyReviewChecked>,
    },
}
#[derive(Serialize)]
struct CreativeInput<'a, T> {
    foreground: &'a [String],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    visible_changes: Vec<crate::components::planning::output::VisibleChangeBrief<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    proposal_rejections: Vec<crate::components::planning::proposals::ReviewFeedbackView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    current_time: Option<&'a str>,
    current_input: &'a str,
    task: &'a T,
    #[serde(skip_serializing_if = "Option::is_none")]
    selected_opening: Option<&'a ComedyOpening>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diagnosis: Option<&'a ComedyReview<ComedyReviewChecked>>,
}
pub(crate) struct CreativePlanning<'a> {
    origin: PlanningBoundaryId,
    preparation: CreativePreparationId,
    state: DramaState,
    config: &'a DramaConfig<ConfigChecked>,
    context: &'a StoryContext,
    seed: String,
    input: String,
    visible_changes: Option<Vec<crate::components::planning::background::Perceptible>>,
    through_time: Option<String>,
    turn: usize,
    attempt: &'a str,
    request_id: &'a str,
    opening: Option<OpeningPlan>,
}
#[derive(Clone)]
enum SelectedContent {
    Comedy {
        task: ComedyTask,
        constraints: super::designer::OpeningConstraints,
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
    history: HistoryPolicy,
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
            SelectedContent::Comedy { task, .. } => serde_json::to_value(task.view())?,
            SelectedContent::ReactiveComedy { task, .. } => serde_json::to_value(task)?,
            SelectedContent::Escalation { task, .. } => serde_json::to_value(task.view())?,
            SelectedContent::Payoff { hook, .. } => {
                serde_json::to_value(PayoffHookView::from_hook(hook))?
            }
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
                    premise: gag.premise.clone(),
                    actors: gag.actors.clone(),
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
        let mut state = state.clone();
        let opening = prepare_opening_plan(decision, config, input, foreground, &mut state)?;
        Ok(Some(Self {
            origin: planner.boundary_id(),
            preparation: CreativePreparationId::new(),
            state,
            config,
            context,
            seed,
            input: input.to_owned(),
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
                history: ed.comedy.history,
                timeout_seconds: ed.comedy.timeout_seconds,
                instructions: &ed.comedy.instructions,
            },
            PlanningTask::Payoff => CreativeStepSettings {
                candidate_count: Some(ed.payoff.candidate_count),
                history: ed.payoff.history,
                timeout_seconds: ed.payoff.timeout_seconds,
                instructions: &ed.payoff.instructions,
            },
            PlanningTask::ComedyReview => CreativeStepSettings {
                candidate_count: None,
                history: ed.comedy_review.history,
                timeout_seconds: ed.comedy_review.timeout_seconds,
                instructions: &ed.comedy_review.instructions,
            },
            PlanningTask::ComedyRevision => CreativeStepSettings {
                candidate_count: Some(1),
                history: ed.comedy_revision.history,
                timeout_seconds: ed.comedy_revision.timeout_seconds,
                instructions: &ed.comedy_revision.instructions,
            },
            PlanningTask::ReactiveComedy => CreativeStepSettings {
                candidate_count: Some(ed.reactive_comedy.candidate_count),
                history: ed.reactive_comedy.history,
                timeout_seconds: ed.reactive_comedy.timeout_seconds,
                instructions: &ed.reactive_comedy.instructions,
            },
            PlanningTask::ComedyEscalation => CreativeStepSettings {
                candidate_count: None,
                history: ed.comedy_escalation.history,
                timeout_seconds: ed.comedy_escalation.timeout_seconds,
                instructions: &ed.comedy_escalation.instructions,
            },
            PlanningTask::EnvironmentDesign => CreativeStepSettings {
                candidate_count: Some(ed.environment.candidate_count),
                history: ed.environment.history,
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
            PlanningTask::ComedyReview => ComedyReview::schema()?,
            PlanningTask::Comedy => {
                ComedyOpenings::schema(self.config.event_designer().comedy.candidate_count)?
            }
            PlanningTask::ReactiveComedy => ComedyOpenings::schema(
                self.config.event_designer().reactive_comedy.candidate_count,
            )?,
            PlanningTask::ComedyEscalation => super::designer::ComedyEscalationOutput::schema()?,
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
            history,
            instructions,
            ..
        } = self.step_settings(kind);
        let visible_changes = self
            .visible_changes
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(crate::components::planning::output::VisibleChangeBrief::from)
            .collect();
        let payload = CreativeInput {
            current_time: self.through_time.as_deref(),
            foreground,
            visible_changes,
            current_input: &self.input,
            proposal_rejections:
                crate::components::planning::proposals::scoped_planning_feedback_input(
                    &self.state.creative.proposal_rejections,
                    &self.state,
                    self.turn,
                ),
            task: &task_payload,
            selected_opening,
            diagnosis,
        };
        let mut rendered_instructions =
            render_player_character(instructions, &self.context.session.player_character);
        if let Some(count) = candidate_count {
            super::planner::requests::append_candidate_count(&mut rendered_instructions, count);
        }
        let schema = self.output_schema(kind)?;
        let mut task = PlanningRequest::new(
            kind,
            StructuredRequest {
                logical_context: None,
                name: kind.label().into(),
                instructions: rendered_instructions,
                options: CallOptions::default(),
                input: serde_json::to_string(&payload)?.into(),
                schema,
            },
            vec![],
            history,
        );
        task.bind(self.context, self.attempt, self.request_id)?;
        Ok(task)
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
                ..
            } => {
                let checked = raw.decode::<ComedyOpenings>()?.check_comedy(
                    constraints,
                    self.config.event_designer().comedy.candidate_count,
                    *allow_gag_premise,
                    &self.context.session.player_character,
                )?;
                self.pick_comedy_outcome(
                    mode,
                    &task.direction_id,
                    checked,
                    |opening| SelectedContent::Comedy {
                        task: task.clone(),
                        constraints: constraints.clone(),
                        allow_gag_premise: *allow_gag_premise,
                        opening,
                    },
                )
            }
            OpeningPlan::ReactiveComedy { task, foreground } => {
                let checked = raw.decode::<ComedyOpenings>()?.check_reactive(
                    foreground,
                    &self.context.session.player_character,
                    self.config.event_designer().reactive_comedy.candidate_count,
                )?;
                self.pick_comedy_outcome(
                    mode,
                    &format!("reactive-turn-{}", self.turn),
                    checked,
                    |opening| SelectedContent::ReactiveComedy {
                        task: task.clone(),
                        foreground: foreground.clone(),
                        opening,
                    },
                )
            }
            OpeningPlan::Payoff { hook, foreground } => {
                let constraints = super::designer::OpeningConstraints {
                    foreground: foreground.clone(),
                    required: vec![],
                    counterparts: vec![],
                };
                let checked = raw.decode::<Openings>()?.check_payoff(
                    &constraints,
                    self.config.event_designer().payoff.candidate_count,
                )?;
                if checked.is_empty() {
                    (
                        json!({"phase":phase,"valid_indices":[],"selected_index":null,"reason":"no eligible candidate"}),
                        OpeningOutcome::Empty {
                            mode,
                            owner_id: hook.id.clone(),
                        },
                    )
                } else {
                    let valid = checked.indices().to_vec();
                    let (index, point) = crate::components::planning::drama::pick(
                        &self.seed,
                        phase,
                        &vec![1; valid.len()],
                    );
                    let (selected_index, chosen) = checked.take_selected(index);
                    (
                        json!({"phase":phase,"valid_indices":&valid,"point":point,"selected_index":selected_index}),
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
                let checked = raw
                    .decode::<super::designer::ComedyEscalationOutput>()?
                    .check(
                        &task.allowed_decisions,
                        foreground,
                        &self.context.session.player_character,
                    )?;
                let decision = checked.decision();
                match checked.into_checked() {
                    super::designer::CheckedEscalation::Drop => (
                        json!({"phase":phase,"decision":"drop"}),
                        OpeningOutcome::EscalationDrop {
                            gag_id: task.gag_id.clone(),
                        },
                    ),
                    super::designer::CheckedEscalation::Escalate(opening)
                    | super::designer::CheckedEscalation::Resolve(opening) => {
                        let closing_beat = decision == super::designer::EscalationDecision::Resolve;
                        (
                            json!({"phase":phase,"decision":decision,"next_beat":task.next_beat,"closing_beat":closing_beat}),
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
                let checked = raw
                    .decode::<crate::components::planning::drama::events::EnvironmentCandidates>()?
                    .check(self.config.event_designer().environment.candidate_count)?;
                let raw_count = checked.raw_count();
                if checked.is_empty() {
                    (
                        json!({
                            "phase": phase,
                            "trigger_kind": task.trigger_kind,
                            "departure_tier": task.departure_tier,
                            "raw_count": raw_count,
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
                    let deduped_count = checked.len();
                    let (index, point) = crate::components::planning::drama::pick(
                        &self.seed,
                        "environment-select-v1",
                        &vec![1; deduped_count],
                    );
                    let chosen = checked.take_selected(index);
                    (
                        json!({
                            "phase": phase,
                            "trigger_kind": task.trigger_kind,
                            "departure_tier": task.departure_tier,
                            "raw_count": raw_count,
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
        checked: ComedyOpenings<ComedyOpeningsChecked>,
        select: impl FnOnce(ComedyOpening) -> SelectedContent,
    ) -> (Value, OpeningOutcome) {
        let phase = mode.phase();
        if checked.is_empty() {
            (
                json!({"phase":phase,"valid_indices":[],"selected_index":null,"reason":"no eligible candidate"}),
                OpeningOutcome::Empty {
                    mode,
                    owner_id: owner_id.to_owned(),
                },
            )
        } else {
            let valid = checked.indices().to_vec();
            let (index, point) =
                crate::components::planning::drama::pick(&self.seed, phase, &vec![1; valid.len()]);
            let (selected_index, chosen) = checked.take_selected(index);
            (
                json!({"phase":phase,"valid_indices":&valid,"point":point,"selected_index":selected_index}),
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
                    self.state.creative.record_payoff_bounce(
                        &owner_id,
                        self.turn,
                        &self.config.event_designer().payoff.backoff_schedule_turns,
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
pub(crate) fn decode_comedy_review(
    raw: SchemaValue<SchemaChecked>,
) -> Result<ComedyReview<ComedyReviewChecked>> {
    Ok(raw.decode::<ComedyReview>()?.check()?)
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
        diagnosis: &ComedyReview<ComedyReviewChecked>,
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
        let candidate = raw.decode::<ComedyOpenings>()?.into_single_candidate()?;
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
#[path = "creative_tests.rs"]
mod tests;
