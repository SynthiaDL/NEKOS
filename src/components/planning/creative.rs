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
use crate::components::planning::drama::events::ComedyReview;
use crate::components::planning::drama::events::HookProposals;
use crate::components::planning::drama::events::Opening;
use crate::components::planning::drama::events::Openings;
use crate::components::prompt::render_player_character;
use crate::inference::types::CallOptions;
use crate::inference::types::StructuredRequest;
use crate::inference::types::{SchemaChecked, SchemaValue};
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
struct FacetComedyDraw {
    actor: String,
    facet_id: String,
    roll: Option<f64>,
    requested: bool,
}
impl FacetComedyDraws {
    fn prepare(
        config: &crate::components::planning::drama::events::FacetComedyConfig,
        seed: &str,
        selections: &[crate::components::planning::drama::Selection],
    ) -> Self {
        use rand::{Rng, SeedableRng, rngs::StdRng};
        use sha2::{Digest, Sha256};
        let facets: Vec<_> = selections
            .iter()
            .map(|selection| {
                let actor = &selection.actor;
                let facet_id = &selection.facet.id;
                let roll = config.enabled.then(|| {
                    let mut rng = StdRng::from_seed(
                        Sha256::digest(format!("{seed}\nfacet-comedy-v1\n{actor:?}\n{facet_id:?}"))
                            .into(),
                    );
                    rng.random::<f64>()
                });
                FacetComedyDraw {
                    actor: actor.clone(),
                    facet_id: facet_id.clone(),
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
    fn includes(&self, selection: &crate::components::planning::drama::Selection) -> bool {
        self.facets
            .iter()
            .any(|f| f.requested && f.actor == selection.actor && f.facet_id == selection.facet.id)
    }
}

/// Only generation input. The installed direction retains every selected facet.
#[derive(Clone, Serialize)]
pub(crate) struct ComedyTask {
    direction_id: String,
    selections: Vec<crate::components::planning::drama::Selection>,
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
    },
    Payoff {
        hook: crate::components::planning::drama::events::Hook,
        foreground: Vec<String>,
    },
}
impl OpeningPlan {
    fn comedy(&self) -> Option<&FacetComedyDraws> {
        match self {
            Self::Comedy { comedy, .. } => Some(comedy),
            Self::Payoff { .. } => None,
        }
    }
    fn mode(&self) -> OpeningMode {
        match self {
            Self::Comedy { .. } => OpeningMode::Comedy,
            Self::Payoff { .. } => OpeningMode::Payoff,
        }
    }
    fn constraints(&self) -> super::designer::OpeningConstraints {
        match self {
            Self::Comedy { constraints, .. } => constraints.clone(),
            Self::Payoff { foreground, .. } => super::designer::OpeningConstraints {
                foreground: foreground.clone(),
                required: vec![],
                counterparts: vec![],
            },
        }
    }
    fn foreground(&self) -> &[String] {
        match self {
            Self::Comedy { constraints, .. } => &constraints.foreground,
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
            Self::Comedy { task, .. } => task.serialize(serializer),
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
        diagnosis: &'a ComedyReview,
    },
}
impl<'a> CreativeRequest<'a> {
    fn facet_comedy(self) -> Option<&'a FacetComedyDraws> {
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
    facet_comedy: Option<&'a FacetComedyDraws>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selected_opening: Option<&'a Opening>,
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
fn prepare_opening_plan(
    decision: &super::drama::RoundDecision,
    config: &DramaConfig<ConfigChecked>,
    seed: &str,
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
        Some(super::drama::CreativeTarget::Comedy(id)) => {
            let direction = state
                .directions
                .iter()
                .find(|d| &d.core.id == id)
                .ok_or_else(|| {
                    ComponentError::InvalidModelOutput("decided allocation is missing".into())
                })?;
            let comedy = FacetComedyDraws::prepare(
                &config.event_designer().facet_comedy,
                seed,
                &direction.core.selections,
            );
            let selections: Vec<_> = direction
                .core
                .selections
                .iter()
                .filter(|s| comedy.includes(s))
                .cloned()
                .collect();
            let required = selections.iter().map(|s| s.actor.clone()).collect();
            let counterparts = selections
                .iter()
                .filter_map(|s| s.required_counterpart().map(str::to_owned))
                .collect();
            state.creative.opening_trace = Some(json!({"phase":"comedy","facet_comedy":&comedy}));
            Ok(comedy.requested.then_some(OpeningPlan::Comedy {
                task: ComedyTask {
                    direction_id: id.clone(),
                    selections,
                },
                comedy,
                constraints: super::designer::OpeningConstraints {
                    foreground,
                    required,
                    counterparts,
                },
            }))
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
        let opening = prepare_opening_plan(decision, config, &seed, foreground, &mut state)?;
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
    fn step_settings(&self, task: PlanningTask) -> (Option<usize>, usize, usize, u64, &str) {
        let ed = self.config.event_designer();
        match task {
            PlanningTask::Comedy => (
                Some(ed.comedy.candidate_count),
                ed.comedy.recent_events,
                ed.comedy.history_window,
                ed.comedy.timeout_seconds,
                &ed.comedy.instructions,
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
            PlanningTask::ComedyReview => (
                None,
                ed.comedy_review.recent_events,
                ed.comedy_review.history_window,
                ed.comedy_review.timeout_seconds,
                &ed.comedy_review.instructions,
            ),
            PlanningTask::ComedyRevision => (
                Some(1),
                ed.comedy_revision.recent_events,
                ed.comedy_revision.history_window,
                ed.comedy_revision.timeout_seconds,
                &ed.comedy_revision.instructions,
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
                PlanningTask::ComedyReview,
                serde_json::to_value(&selected.plan)?,
                selected.plan.foreground(),
                Some(&selected.opening),
                None,
            ),
            CreativeRequest::Revise {
                selected,
                diagnosis,
            } => (
                PlanningTask::ComedyRevision,
                serde_json::to_value(&selected.plan)?,
                selected.plan.foreground(),
                Some(&selected.opening),
                Some(diagnosis),
            ),
        };
        let (candidate_count, recent_events, history_window, _, instructions) =
            self.step_settings(kind);
        let selected: Vec<_> =
            crate::components::context::recent_slice(&self.context.transcript, history_window)
                .iter()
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
                PlanningTask::ComedyRevision => "revision",
                _ => "comedy",
            },
            task: &task_payload,
            facet_comedy: request.facet_comedy(),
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
            PlanningTask::ComedyReview => {
                serde_json::to_value(schemars::schema_for!(ComedyReview))?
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
        let mut result: Openings = raw.decode()?;
        let constraints = plan.constraints();
        let mode = plan.mode();
        let valid = super::designer::valid_opening_indices(
            mode,
            &result,
            &constraints,
            match mode {
                OpeningMode::Comedy => self.config.event_designer().comedy.candidate_count,
                OpeningMode::Payoff => self.config.event_designer().payoff.candidate_count,
            },
        )?;
        let phase = mode.phase();
        let (mut trace, outcome) = if valid.is_empty() {
            (
                json!({"phase":phase,"valid_indices":[],"selected_index":null,"reason":"no eligible candidate"}),
                OpeningOutcome::Empty {
                    mode,
                    owner_id: match plan {
                        OpeningPlan::Comedy { task, .. } => task.direction_id.clone(),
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
            trace["facet_comedy"] = serde_json::to_value(comedy)?;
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
                    OpeningPlan::Comedy { task, .. } => {
                        self.state
                            .accept_comedy_opening(&task.direction_id, Some(selected.opening))?;
                    }
                },
                OpeningOutcome::Empty {
                    mode: OpeningMode::Comedy,
                    owner_id,
                } => {
                    self.state.accept_comedy_opening(&owner_id, None)?;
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
            || !matches!(self.plan, OpeningPlan::Comedy { .. })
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
        use crate::components::planning::drama::events::FacetComedyConfig;
        use crate::components::planning::drama::realization::{Realization, Relationship, Scale};
        use crate::components::planning::drama::{SelectedFacet, Selection};
        let selections: Vec<_> = [("a", Scale::SingleBeat), ("b", Scale::MultiBeat)]
            .into_iter()
            .map(|(actor, scale)| Selection {
                actor: actor.into(),
                facet: SelectedFacet {
                    id: "facet".into(),
                    description: "test".into(),
                    characters: vec!["a".into(), "b".into()],
                    boundary: None,
                    impact: crate::components::planning::drama::Impact::SingleOrMultiBeat,
                },
                realization: Realization {
                    scale,
                    relationship: Relationship::Solo,
                },
                characterization: None,
                stays_in: None,
            })
            .collect();
        let mut results = BTreeSet::new();
        for n in 0..128 {
            let seed = format!("branch:parent:{n}");
            let before = crate::components::planning::drama::pick(&seed, "opening", &[1; 5]);
            let config = FacetComedyConfig {
                enabled: true,
                probability: 0.25,
            };
            let draw = FacetComedyDraws::prepare(&config, &seed, &selections);
            assert_eq!(draw, FacetComedyDraws::prepare(&config, &seed, &selections));
            let mut reversed = selections.clone();
            reversed.reverse();
            let reverse_draw = FacetComedyDraws::prepare(&config, &seed, &reversed);
            assert!(draw.facets.iter().eq(reverse_draw.facets.iter().rev()));
            let alone = FacetComedyDraws::prepare(&config, &seed, &selections[..1]);
            assert_eq!(alone.facets[0], draw.facets[0]);
            assert!(!FacetComedyDraws::prepare(&config, &seed, &[]).requested);
            assert!(
                draw.facets
                    .iter()
                    .all(|f| (0.0..1.0).contains(&f.roll.unwrap()))
            );
            assert_ne!(draw.facets[0].roll, draw.facets[1].roll);
            results.insert(draw.requested);
            assert!(
                !FacetComedyDraws::prepare(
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
                FacetComedyDraws::prepare(
                    &FacetComedyConfig {
                        enabled: true,
                        probability: 1.0
                    },
                    &seed,
                    &selections
                )
                .requested
            );
            let disabled = FacetComedyDraws::prepare(
                &FacetComedyConfig {
                    enabled: false,
                    probability: 1.0,
                },
                &seed,
                &selections,
            );
            assert!(disabled.facets.iter().all(|f| f.roll.is_none()));
            assert!(!disabled.requested);
            let all = FacetComedyDraws::prepare(
                &FacetComedyConfig {
                    enabled: true,
                    probability: 1.0,
                },
                &seed,
                &selections,
            );
            assert!(selections.iter().all(|s| all.includes(s)));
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
            plan: OpeningPlan::Comedy {
                comedy: FacetComedyDraws::prepare(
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
