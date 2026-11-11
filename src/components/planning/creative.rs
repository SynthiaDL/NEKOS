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
use crate::components::planning::drama::events::HookProposals;
use crate::components::planning::drama::events::Opening;
use crate::components::planning::drama::events::OpeningReview;
use crate::components::planning::drama::events::Openings;
use crate::components::prompt::render_player_character;
use crate::inference::types::CallOptions;
use crate::inference::types::StructuredRequest;
use crate::inference::types::{SchemaChecked, SchemaValue};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// One opening opportunity, independent of casting and candidate selection RNG streams.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(crate) struct OpeningComedyDraw {
    enabled: bool,
    probability: f64,
    roll: Option<f64>,
    requested: bool,
}
impl OpeningComedyDraw {
    fn prepare(
        config: &crate::components::planning::drama::events::OpeningComedyConfig,
        seed: &str,
    ) -> Self {
        use rand::{Rng, SeedableRng, rngs::StdRng};
        use sha2::{Digest, Sha256};
        let roll = config.enabled.then(|| {
            let mut rng =
                StdRng::from_seed(Sha256::digest(format!("{seed}\nopening-comedy-v1")).into());
            rng.random::<f64>()
        });
        Self {
            enabled: config.enabled,
            probability: config.probability,
            requested: roll.is_some_and(|value| value < config.probability),
            roll,
        }
    }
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
    Opening {
        direction: crate::components::planning::drama::Direction,
        constraints: super::designer::OpeningConstraints,
        comedy: OpeningComedyDraw,
    },
    Payoff {
        hook: crate::components::planning::drama::events::Hook,
        foreground: Vec<String>,
    },
}
impl OpeningPlan {
    fn comedy(&self) -> Option<&OpeningComedyDraw> {
        match self {
            Self::Opening { comedy, .. } => Some(comedy),
            Self::Payoff { .. } => None,
        }
    }
    fn mode(&self) -> OpeningMode {
        match self {
            Self::Opening { .. } => OpeningMode::Opening,
            Self::Payoff { .. } => OpeningMode::Payoff,
        }
    }
    fn constraints(&self) -> super::designer::OpeningConstraints {
        match self {
            Self::Opening { constraints, .. } => constraints.clone(),
            Self::Payoff { foreground, .. } => super::designer::OpeningConstraints {
                foreground: foreground.clone(),
                required: vec![],
                counterparts: vec![],
            },
        }
    }
    fn foreground(&self) -> &[String] {
        match self {
            Self::Opening { constraints, .. } => &constraints.foreground,
            Self::Payoff { foreground, .. } => foreground,
        }
    }
}
impl Serialize for OpeningPlan {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Self::Opening { direction, .. } => direction.projection().serialize(serializer),
            Self::Payoff { hook, .. } => hook.serialize(serializer),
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
        diagnosis: &'a OpeningReview,
    },
}
impl<'a> CreativeRequest<'a> {
    fn opening_comedy(self) -> Option<&'a OpeningComedyDraw> {
        match self {
            Self::Setups(_) => None,
            Self::Generate(plan) => plan.comedy(),
            Self::Review(selected) | Self::Revise { selected, .. } => selected.plan.comedy(),
        }
    }
}
#[derive(Serialize)]
struct CreativeInput<'a, T> {
    scene: &'a str,
    current_time: &'a Option<String>,
    foreground: &'a [String],
    visible_changes: &'a Option<Vec<crate::components::planning::background::Perceptible>>,
    player_character: &'a str,
    current_input: &'a str,
    committed_turns: Vec<super::planner::requests::CommittedTurn<'a>>,
    recent_events: Vec<&'a crate::components::planning::drama::events::ActualEvent>,
    proposal_rejections: Vec<crate::components::planning::proposals::FeedbackView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    candidate_count: Option<usize>,
    phase: &'static str,
    task: &'a T,
    #[serde(skip_serializing_if = "Option::is_none")]
    opening_comedy: Option<&'a OpeningComedyDraw>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selected_opening: Option<&'a Opening>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diagnosis: Option<&'a OpeningReview>,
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
pub(crate) struct SelectedOpening {
    origin: CreativePreparationId,
    revision: OpeningRevisionId,
    plan: OpeningPlan,
    opening: Opening,
}
pub(crate) struct RevisedOpening {
    origin: OpeningRevisionId,
    opening: Opening,
}
enum OpeningOutcome {
    Empty { mode: OpeningMode, owner_id: String },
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
            OpeningOutcome::Empty { .. } => None,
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
impl<'a> CreativePlanning<'a> {
    pub(crate) fn new(
        planner: &'a WorldPlanningSession<'a>,
        root: &str,
        attempt: &'a str,
        request_id: &'a str,
    ) -> Result<Option<Self>> {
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
        let turn = context.transcript.len() + 1;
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
        let opening = if let Some(super::drama::CreativeTarget::Payoff(id)) = &decision.target {
            let hook = state
                .creative
                .hooks
                .iter()
                .find(|h| &h.id == id)
                .ok_or_else(|| {
                    ComponentError::InvalidModelOutput("decided payoff is missing".into())
                })?;
            Some(OpeningPlan::Payoff {
                hook: hook.clone(),
                foreground,
            })
        } else if let Some(super::drama::CreativeTarget::Opening(id)) = &decision.target {
            let pending = state
                .pending_allocation
                .as_ref()
                .filter(|p| &p.direction.core.id == id)
                .ok_or_else(|| {
                    ComponentError::InvalidModelOutput("decided allocation is missing".into())
                })?;
            let selections: Vec<_> = pending
                .direction
                .core
                .selections
                .iter()
                .filter(|s| {
                    s.realization.scale
                        == crate::components::planning::drama::realization::Scale::MultiBeat
                })
                .collect();
            let required = selections.iter().map(|s| s.actor.clone()).collect();
            let counterparts = selections
                .iter()
                .filter(|s| s.realization.required())
                .filter_map(|s| s.realization.counterpart().cloned())
                .collect();
            Some(OpeningPlan::Opening {
                direction: pending.direction.clone(),
                comedy: OpeningComedyDraw::prepare(&config.event_designer().opening_comedy, &seed),
                constraints: super::designer::OpeningConstraints {
                    foreground,
                    required,
                    counterparts,
                },
            })
        } else {
            None
        };
        Ok(Some(Self {
            origin: planner.boundary_id(),
            preparation: CreativePreparationId::new(),
            setups_applied: false,
            state: state.clone(),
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
    fn step_settings(&self, task: PlanningTask) -> (Option<usize>, usize, usize, u64, &str) {
        let ed = self.config.event_designer();
        match task {
            PlanningTask::Opening => (
                Some(ed.opening.candidate_count),
                ed.opening.recent_events,
                ed.opening.history_window,
                ed.opening.timeout_seconds,
                &ed.opening.instructions,
            ),
            PlanningTask::Setups => (
                Some(ed.setups.candidate_count),
                ed.setups.recent_events,
                ed.setups.history_window,
                ed.setups.timeout_seconds,
                &ed.setups.instructions,
            ),
            PlanningTask::Payoff => (
                Some(ed.payoff.candidate_count),
                ed.payoff.recent_events,
                ed.payoff.history_window,
                ed.payoff.timeout_seconds,
                &ed.payoff.instructions,
            ),
            PlanningTask::OpeningReview => (
                None,
                ed.opening_review.recent_events,
                ed.opening_review.history_window,
                ed.opening_review.timeout_seconds,
                &ed.opening_review.instructions,
            ),
            PlanningTask::OpeningRevision => (
                Some(1),
                ed.opening_revision.recent_events,
                ed.opening_revision.history_window,
                ed.opening_revision.timeout_seconds,
                &ed.opening_revision.instructions,
            ),
            _ => unreachable!("creative task"),
        }
    }
    pub(crate) fn timeout_seconds(&self, task: PlanningTask) -> u64 {
        self.step_settings(task).3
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
                PlanningTask::OpeningReview,
                serde_json::to_value(&selected.plan)?,
                selected.plan.foreground(),
                Some(&selected.opening),
                None,
            ),
            CreativeRequest::Revise {
                selected,
                diagnosis,
            } => (
                PlanningTask::OpeningRevision,
                serde_json::to_value(&selected.plan)?,
                selected.plan.foreground(),
                Some(&selected.opening),
                Some(diagnosis),
            ),
        };
        let (candidate_count, recent_events, history_window, _, instructions) =
            self.step_settings(kind);
        let selected: Vec<_> = self
            .context
            .transcript
            .iter()
            .skip(self.context.transcript.len().saturating_sub(history_window))
            .collect();
        let payload = CreativeInput {
            scene: &self.context.scene_context,
            current_time: &self.through_time,
            foreground,
            visible_changes: &self.visible_changes,
            player_character: &self.context.session.player_character,
            current_input: &self.input,
            committed_turns: selected.iter().map(|t| (*t).into()).collect(),
            recent_events: self.state.creative.recent(recent_events),
            proposal_rejections: crate::components::planning::proposals::feedback_input(
                &self.state.creative.proposal_rejections,
            ),
            candidate_count,
            phase: match kind {
                PlanningTask::Setups => "setups",
                PlanningTask::Payoff => "payoff",
                PlanningTask::OpeningRevision => "revision",
                _ => "opening",
            },
            task: &task_payload,
            opening_comedy: request.opening_comedy(),
            selected_opening,
            diagnosis,
        };
        let schema = match kind {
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
            PlanningTask::OpeningReview => {
                serde_json::to_value(schemars::schema_for!(OpeningReview))?
            }
            _ => serde_json::to_value(schemars::schema_for!(Openings))?,
        };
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
                developer_instructions: String::new(),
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
            &self
                .context
                .transcript
                .iter()
                .map(|t| {
                    Ok((
                        usize::try_from(t.turn.turn_sequence).map_err(|_| {
                            crate::storage::Error::InvalidStoredDocument(
                                "turn sequence exceeds platform index range".into(),
                            )
                        })?,
                        t.narrative.as_str(),
                    ))
                })
                .collect::<std::result::Result<Vec<_>, crate::storage::Error>>()?,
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
        let mut result: Openings = raw.decode()?;
        let constraints = plan.constraints();
        let mode = plan.mode();
        let valid = super::designer::valid_opening_indices(
            mode,
            &result,
            &constraints,
            match mode {
                OpeningMode::Opening => self.config.event_designer().opening.candidate_count,
                OpeningMode::Payoff => self.config.event_designer().payoff.candidate_count,
            },
        )?;
        let phase = mode.phase();
        let (mut trace, outcome) = if valid.is_empty() {
            (
                json!({"phase":phase,"valid_indices":[],"selected_index":null,"reason":"no eligible candidate; allocation not consumed"}),
                OpeningOutcome::Empty {
                    mode,
                    owner_id: match plan {
                        OpeningPlan::Opening { direction, .. } => direction.core.id.clone(),
                        OpeningPlan::Payoff { hook, .. } => hook.id.clone(),
                    },
                },
            )
        } else {
            let (index, point) =
                crate::components::planning::drama::pick(&self.seed, phase, &vec![1; valid.len()]);
            (
                json!({"phase":phase,"valid_indices":&valid,"point":point,"selected_index":valid[index]}),
                OpeningOutcome::Selected(Box::new(SelectedOpening {
                    origin: self.preparation,
                    revision: OpeningRevisionId::new(),
                    plan: plan.clone(),
                    opening: result.candidates.swap_remove(valid[index]),
                })),
            )
        };
        if let Some(comedy) = plan.comedy() {
            trace["opening_comedy"] = serde_json::to_value(comedy)?;
        }
        Ok(OpeningSelection {
            origin: self.preparation,
            trace,
            outcome,
        })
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
                OpeningOutcome::Selected(selected) => match selected.plan {
                    OpeningPlan::Payoff { hook, .. } => {
                        self.state.creative.selected_payoff =
                            Some(crate::components::planning::drama::events::SelectedPayoff {
                                hook_id: hook.id,
                                opening: selected.opening,
                            });
                    }
                    OpeningPlan::Opening { direction, .. } => {
                        self.state.accept_opening(
                            &direction.core.id,
                            Some(selected.opening),
                            self.config,
                            self.turn,
                        )?;
                    }
                },
                OpeningOutcome::Empty {
                    mode: OpeningMode::Opening,
                    owner_id,
                } => {
                    self.state
                        .accept_opening(&owner_id, None, self.config, self.turn)?;
                }
                OpeningOutcome::Empty {
                    mode: OpeningMode::Payoff,
                    ..
                } => {}
            }
        }
        Ok(CreativeUpdate {
            origin: self.origin,
            state: self.state,
        })
    }
}
impl CreativePlanning<'_> {
    pub(crate) fn opening_task(&self) -> Result<Option<PlanningRequest>> {
        self.opening
            .as_ref()
            .map(|plan| self.task(CreativeRequest::Generate(plan)))
            .transpose()
    }
}
pub(crate) fn decode_opening_review(raw: SchemaValue<SchemaChecked>) -> Result<OpeningReview> {
    Ok(raw.decode()?)
}

impl SelectedOpening {
    pub(crate) fn review_task(
        &self,
        creative: &CreativePlanning<'_>,
    ) -> Result<Option<PlanningRequest>> {
        same_origin(&self.origin, &creative.preparation)?;
        if !creative.config.event_designer().opening_review_enabled
            || !matches!(self.plan, OpeningPlan::Opening { .. })
        {
            return Ok(None);
        }
        creative.task(CreativeRequest::Review(self)).map(Some)
    }
    pub(crate) fn revision_task(
        &self,
        creative: &CreativePlanning<'_>,
        diagnosis: &OpeningReview,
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
    ) -> Result<RevisedOpening> {
        let mut value: Openings = raw.decode()?;
        if value.candidates.len() != 1 {
            return Err(ComponentError::InvalidModelOutput(
                "opening revision must return exactly one candidate".into(),
            )
            .into());
        }
        let candidate = value.candidates.remove(0);
        let original = &self.opening;
        let plan = self.plan.constraints();
        let same_members = |a: &[String], b: &[String]| {
            a.iter().collect::<BTreeSet<_>>() == b.iter().collect::<BTreeSet<_>>()
        };
        if !candidate.validate(&plan.foreground, &plan.required)
            || !plan
                .counterparts
                .iter()
                .all(|a| candidate.actors.contains(a))
            || !same_members(&candidate.actors, &original.actors)
            || !same_members(&candidate.selection_actors, &original.selection_actors)
        {
            return Err(ComponentError::InvalidModelOutput(
                "opening revision must preserve selected casting and eligibility".into(),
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
        self.opening = value.opening;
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
            developer_instructions: String::new(),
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
    use crate::contracts::persistence::Session;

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
        use crate::components::planning::drama::events::OpeningComedyConfig;
        let mut results = BTreeSet::new();
        for n in 0..128 {
            let seed = format!("branch:parent:{n}");
            let before = crate::components::planning::drama::pick(&seed, "opening", &[1; 5]);
            let config = OpeningComedyConfig {
                enabled: true,
                probability: 0.25,
            };
            let draw = OpeningComedyDraw::prepare(&config, &seed);
            assert_eq!(draw, OpeningComedyDraw::prepare(&config, &seed));
            assert!((0.0..1.0).contains(&draw.roll.unwrap()));
            results.insert(draw.requested);
            assert!(
                !OpeningComedyDraw::prepare(
                    &OpeningComedyConfig {
                        enabled: true,
                        probability: 0.0
                    },
                    &seed
                )
                .requested
            );
            assert!(
                OpeningComedyDraw::prepare(
                    &OpeningComedyConfig {
                        enabled: true,
                        probability: 1.0
                    },
                    &seed
                )
                .requested
            );
            let disabled = OpeningComedyDraw::prepare(
                &OpeningComedyConfig {
                    enabled: false,
                    probability: 1.0,
                },
                &seed,
            );
            assert!(disabled.roll.is_none());
            assert!(!disabled.requested);
            assert_eq!(
                before,
                crate::components::planning::drama::pick(&seed, "opening", &[1; 5])
            );
        }
        assert_eq!(results.len(), 2);
    }

    #[test]
    fn setup_prepared_hooks_apply_the_checked_transition_without_reinterpreting_the_proposal() {
        let prompts =
            crate::config::RuntimeConfigFile::load(std::path::Path::new("runtime.toml")).unwrap();
        let config = prompts.drama_designer().cloned().unwrap();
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
        // A long-running completed event may be older than the reference window.
        for index in 0..=config.event_designer().setups.recent_events {
            let mut recent = creative.state.creative.events[0].clone();
            recent.id = format!("active-{index}");
            recent.status = EventStatus::Active;
            recent.evidence = vec![Citation { turn: index + 2 }];
            creative.state.creative.events.push(recent);
        }
        let setup_request = creative.setup_task().unwrap().unwrap();
        let payload: Value = serde_json::from_str(&setup_request.request.input.text()).unwrap();
        assert_eq!(payload["task"][0]["id"], "event");
        assert!(
            payload["recent_events"]
                .as_array()
                .unwrap()
                .iter()
                .all(|e| e["id"] != "event")
        );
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
        let prepared = creative.prepare_setups(checked::<HookProposals>(json!({"events":[{"event_id":"event","candidates":[{"detail":"a note","existing_evidence":null,"future_direction":"read the note later","earliest_time":null,"required_conditions":[],"invalidating_conditions":[]}]}]}))).unwrap();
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
    fn selected_opening_rejects_casting_changes_and_accepts_a_prepared_revision() {
        let original = Opening {
            beginning: "first".into(),
            new_details: vec![],
            actors: vec!["a".into(), "b".into()],
            selection_actors: vec!["a".into()],
            unresolved: "continue".into(),
        };
        let mut selected = SelectedOpening {
            origin: CreativePreparationId::new(),
            revision: OpeningRevisionId::new(),
            plan: OpeningPlan::Opening {
                comedy: OpeningComedyDraw::prepare(
                    &crate::components::planning::drama::events::OpeningComedyConfig {
                        enabled: true,
                        probability: 0.25,
                    },
                    "test",
                ),
                direction: crate::components::planning::drama::Direction {
                    opening: None,
                    core: crate::components::planning::drama::DirectionCore {
                        id: "fixture".into(),
                        selections: vec![],
                        created_turn: 1,
                        created_at: "2026-10-20T00:00:00Z".into(),
                        status: crate::components::planning::drama::Status::Pending,
                        evidence: vec![],
                        reason: String::new(),
                    },
                },
                constraints: super::super::designer::OpeningConstraints {
                    foreground: vec!["a".into(), "b".into()],
                    required: vec!["a".into()],
                    counterparts: vec!["b".into()],
                },
            },
            opening: original.clone(),
        };
        let mut invalid = original.clone();
        invalid.actors.push("c".into());
        assert!(
            selected
                .prepare_revision(checked::<Openings>(json!({"candidates":[invalid]})))
                .is_err()
        );
        assert_eq!(selected.opening, original);
        let mut revised = original;
        revised.beginning = "revised".into();
        let prepared = selected
            .prepare_revision(checked::<Openings>(json!({"candidates":[revised]})))
            .unwrap();
        let mut other = SelectedOpening {
            origin: CreativePreparationId::new(),
            revision: OpeningRevisionId::new(),
            plan: selected.plan.clone(),
            opening: selected.opening.clone(),
        };
        let foreign = selected
            .prepare_revision(checked::<Openings>(json!({"candidates":[revised]})))
            .unwrap();
        let before = other.opening.clone();
        assert!(other.accept_revision(foreign).is_err());
        assert_eq!(other.opening, before);
        let stale = selected
            .prepare_revision(checked::<Openings>(json!({"candidates":[revised]})))
            .unwrap();
        selected.accept_revision(prepared).unwrap();
        let after = selected.opening.clone();
        assert!(selected.accept_revision(stale).is_err());
        assert_eq!(selected.opening, after);
        assert_eq!(selected.opening.beginning, "revised");
        assert_eq!(selected.opening.actors, ["a", "b"]);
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
                future_direction: "future".into(),
                earliest_time: None,
                required_conditions: vec![],
                invalidating_conditions: vec![],
            },
            status: HookStatus::Ready,
            evidence: vec![],
            ready_since: Some(1),
            created_turn: 1,
            reason: String::new(),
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
        let prompts =
            crate::config::RuntimeConfigFile::load(std::path::Path::new("runtime.toml")).unwrap();
        let mut planning = prompts.planner().as_ref().unwrap().planner().clone();
        planning.relationships.enabled = false;
        crate::components::planning::config::CheckedPlanningConfig::new(
            planning,
            prompts.drama_designer().cloned(),
        )
        .unwrap()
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
            planning.planner().clone(),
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
}
