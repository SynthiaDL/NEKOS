//! Creative task construction, deterministic selection and tentative lifecycle changes.
use super::tasks::{PlanningRequest, PlanningTask};
use crate::Result;
use crate::components::context::CommittedContext;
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
use crate::storage::Error as StorageError;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy)]
enum OpeningKind {
    Opening,
    Payoff,
}
impl OpeningKind {
    fn phase(self) -> &'static str {
        match self {
            Self::Opening => "opening",
            Self::Payoff => "payoff",
        }
    }
    fn task(self) -> PlanningTask {
        match self {
            Self::Opening => PlanningTask::Opening,
            Self::Payoff => PlanningTask::Payoff,
        }
    }
}
#[derive(Clone)]
pub(crate) enum OpeningPlan {
    Opening {
        direction: crate::components::planning::drama::Direction,
        constraints: super::designer::OpeningConstraints,
    },
    Payoff {
        hook: crate::components::planning::drama::events::Hook,
        foreground: Vec<String>,
    },
}
impl OpeningPlan {
    fn kind(&self) -> OpeningKind {
        match self {
            Self::Opening { .. } => OpeningKind::Opening,
            Self::Payoff { .. } => OpeningKind::Payoff,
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
#[derive(Serialize)]
struct CreativeInput<'a, T> {
    scene: &'a str,
    canon: &'a str,
    current_time: &'a Option<String>,
    foreground: &'a [String],
    visible_changes: &'a Option<Vec<crate::components::planning::background::Perceptible>>,
    player_character: &'a str,
    current_input: &'a str,
    committed_turns: Vec<super::planner::requests::CommittedTurn<'a>>,
    recent_events: Vec<&'a crate::components::planning::drama::events::ActualEvent>,
    proposal_rejections: Vec<crate::components::planning::proposals::FeedbackView<'a>>,
    candidate_count: usize,
    protected_actors: &'a BTreeSet<String>,
    topology_adjustments: &'a [crate::components::planning::drama::topology::Adjustment],
    omitted_actors: BTreeSet<String>,
    phase: &'static str,
    task: &'a T,
    #[serde(skip_serializing_if = "Option::is_none")]
    selected_opening: Option<&'a Opening>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diagnosis: Option<&'a OpeningReview>,
}
pub(crate) struct CreativePlanning<'a> {
    state: DramaState,
    config: &'a DramaConfig<ConfigChecked>,
    context: &'a CommittedContext,
    seed: String,
    input: String,
    foreground: Vec<String>,
    visible_changes: Option<Vec<crate::components::planning::background::Perceptible>>,
    through_time: Option<String>,
    committed: Vec<(usize, String)>,
    turn: usize,
    attempt: &'a str,
    request_id: &'a str,
    opening: Option<OpeningPlan>,
}
/// A successfully prepared hook transition; application does not repeat validation or draws.
pub(crate) struct PreparedSetups(crate::components::planning::drama::events::CreativeState);
pub(crate) struct SelectedOpening {
    plan: OpeningPlan,
    opening: Opening,
}
pub(crate) struct RevisedOpening(Opening);
enum OpeningOutcome {
    Empty(OpeningKind),
    Selected(Box<SelectedOpening>),
}
pub(crate) struct OpeningSelection {
    trace: Value,
    outcome: OpeningOutcome,
}
impl OpeningSelection {
    pub(crate) fn selected_mut(&mut self) -> Option<&mut SelectedOpening> {
        match &mut self.outcome {
            OpeningOutcome::Selected(selected) => Some(selected),
            OpeningOutcome::Empty(_) => None,
        }
    }
}
impl<'a> CreativePlanning<'a> {
    pub(super) fn into_state(self) -> DramaState {
        self.state
    }

    pub(crate) fn new(
        planner: &WorldPlanningSession,
        config: &'a DramaConfig<ConfigChecked>,
        context: &'a CommittedContext,
        input: &str,
        root: &str,
        attempt: &'a str,
        request_id: &'a str,
    ) -> Result<Option<Self>> {
        if !config.enabled() {
            return Ok(None);
        }
        let Some(state) = planner.state().drama.as_ref() else {
            return Ok(None);
        };
        if state.strongly_coupled() {
            return Ok(None);
        }
        let turn = context.transcript.len() + 1;
        let committed = context
            .transcript
            .iter()
            .map(|t| {
                Ok((
                    usize::try_from(t.turn.turn_sequence).map_err(|_| {
                        StorageError::InvalidStoredDocument(
                            "turn sequence exceeds platform index range".into(),
                        )
                    })?,
                    t.narrative.clone(),
                ))
            })
            .collect::<Result<_>>()?;
        let mut foreground = planner.state().background.foreground.clone();
        foreground.retain(|a| !state.topology.omitted().contains(a));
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
        let topology_priority = state
            .pending_allocation
            .as_ref()
            .is_some_and(|p| p.direction.topology_allocation)
            || state
                .directions()
                .any(|d| d.topology_allocation && d.core.created_turn == turn);
        let ready = (!planner.new_direction_blocked() && !topology_priority)
            .then(|| state.creative.ready_hook())
            .flatten();
        let settled_foreground = foreground.clone();
        let opening = if let Some(hook) = ready {
            Some(OpeningPlan::Payoff {
                hook: hook.clone(),
                foreground,
            })
        } else if let Some(pending) = &state.pending_allocation {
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
            let foreground = foreground
                .into_iter()
                .filter(|a| !state.protected_actors.contains(a))
                .collect();
            Some(OpeningPlan::Opening {
                direction: pending.direction.clone(),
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
            state: state.clone(),
            config,
            context,
            seed,
            input: input.to_owned(),
            foreground: settled_foreground,
            visible_changes: planner.visible_changes().map(<[_]>::to_vec),
            through_time: planner.state().through_time.clone(),
            committed,
            turn,
            attempt,
            request_id,
            opening,
        }))
    }
    pub(crate) fn settings(
        &self,
        task: PlanningTask,
    ) -> &crate::components::planning::drama::events::CreativeTaskConfig {
        match task {
            PlanningTask::Opening => &self.config.event_designer().opening,
            PlanningTask::Setups => &self.config.event_designer().setups,
            PlanningTask::Payoff => &self.config.event_designer().payoff,
            PlanningTask::OpeningReview => &self.config.event_designer().review,
            PlanningTask::OpeningRevision => &self.config.event_designer().revision,
            _ => unreachable!("creative task"),
        }
    }
    pub(crate) fn timeout_seconds(&self, task: PlanningTask) -> u64 {
        self.settings(task).timeout_seconds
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
                plan.kind().task(),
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
        let settings = self.settings(kind);
        let selected: Vec<_> = self
            .context
            .transcript
            .iter()
            .skip(
                self.context
                    .transcript
                    .len()
                    .saturating_sub(settings.history_window),
            )
            .collect();
        let payload = CreativeInput {
            scene: &self.context.scene_context,
            canon: &self.context.character_canon,
            current_time: &self.through_time,
            foreground,
            visible_changes: &self.visible_changes,
            player_character: &self.context.session.player_character,
            current_input: &self.input,
            committed_turns: selected.iter().map(|t| (*t).into()).collect(),
            recent_events: self.state.creative.recent(settings.recent_events),
            proposal_rejections: crate::components::planning::proposals::feedback_input(
                &self.state.creative.proposal_rejections,
            ),
            candidate_count: settings.candidate_count,
            protected_actors: &self.state.protected_actors,
            topology_adjustments: &self.state.topology.adjustments,
            omitted_actors: self.state.topology.omitted(),
            phase: match kind {
                PlanningTask::Setups => "setups",
                PlanningTask::Payoff => "payoff",
                PlanningTask::OpeningRevision => "revision",
                _ => "opening",
            },
            task: &task_payload,
            selected_opening,
            diagnosis,
        };
        let schema = match kind {
            PlanningTask::Setups => serde_json::to_value(schemars::schema_for!(HookProposals))?,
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
                instructions: self.instructions(kind),
                developer_instructions: String::new(),
                options: CallOptions::default(),
                input: serde_json::to_string(&payload)?.into(),
                schema,
            },
        };
        task.bind(self.context, self.attempt, self.request_id)?;
        Ok(task)
    }
    fn instructions(&self, task: PlanningTask) -> String {
        render_player_character(
            &self.settings(task).instructions,
            &self.context.session.player_character,
        )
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
            &self.committed,
            self.config.event_designer().setups.candidate_count,
            &self.seed,
            self.turn,
        )?;
        Ok(PreparedSetups(next))
    }
    pub(crate) fn accept_setups(&mut self, prepared: PreparedSetups) {
        self.state.creative = prepared.0;
    }
    pub(crate) fn opening_plan(&self) -> Option<&OpeningPlan> {
        self.opening.as_ref()
    }
    pub(crate) fn choose(
        &self,
        plan: &OpeningPlan,
        raw: SchemaValue<SchemaChecked>,
    ) -> Result<OpeningSelection> {
        let result: Openings = raw.decode()?;
        let constraints = plan.constraints();
        let phase = match plan.kind() {
            OpeningKind::Opening => super::designer::OpeningMode::Opening,
            OpeningKind::Payoff => super::designer::OpeningMode::Payoff,
        };
        let indices = super::designer::valid_opening_indices(
            phase,
            &result,
            &constraints,
            self.settings(plan.kind().task()).candidate_count,
        )?;
        let valid: Vec<_> = indices
            .into_iter()
            .map(|i| (i, &result.candidates[i]))
            .collect();
        let phase = plan.kind().phase();
        let (trace, outcome) = if valid.is_empty() {
            (
                json!({"phase":phase,"valid_indices":[],"selected_index":null,"reason":"no eligible candidate; allocation not consumed"}),
                OpeningOutcome::Empty(plan.kind()),
            )
        } else {
            let (index, point) =
                crate::components::planning::drama::pick(&self.seed, phase, &vec![1; valid.len()]);
            (
                json!({"phase":phase,"valid_indices":valid.iter().map(|(i,_)| i).collect::<Vec<_>>(),"point":point,"selected_index":valid[index].0}),
                OpeningOutcome::Selected(Box::new(SelectedOpening {
                    plan: plan.clone(),
                    opening: valid[index].1.clone(),
                })),
            )
        };
        Ok(OpeningSelection { trace, outcome })
    }
    pub(crate) fn finish(
        mut self,
        planner: &mut WorldPlanningSession,
        selection: Option<OpeningSelection>,
    ) {
        if let Some(selection) = selection {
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
                    OpeningPlan::Opening { .. } => {
                        self.state
                            .accept_opening(Some(selected.opening), self.config, self.turn);
                    }
                },
                OpeningOutcome::Empty(OpeningKind::Opening) => {
                    self.state.accept_opening(None, self.config, self.turn);
                }
                OpeningOutcome::Empty(OpeningKind::Payoff) => {}
            }
        }
        planner.apply_creative_state(self);
    }
}
impl OpeningPlan {
    pub(crate) fn task(&self, creative: &CreativePlanning<'_>) -> Result<PlanningRequest> {
        creative.task(CreativeRequest::Generate(self))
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
        Ok(RevisedOpening(candidate))
    }
    pub(crate) fn accept_revision(&mut self, value: RevisedOpening) {
        self.opening = value.0;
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

    fn empty_context() -> CommittedContext {
        CommittedContext {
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
            character_canon: String::new(),
        }
    }

    #[test]
    fn prepared_hooks_apply_the_checked_transition_without_reinterpreting_the_proposal() {
        let prompts =
            crate::config::RuntimeConfigFile::load(std::path::Path::new("runtime.toml")).unwrap();
        let config = prompts.drama_designer().clone().unwrap();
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
            state,
            config: &config,
            context: &context,
            seed: "seed".into(),
            input: String::new(),
            foreground: vec![],
            visible_changes: None,
            through_time: None,
            committed: vec![(1, "final".into())],
            turn: 2,
            attempt: "attempt",
            request_id: "request",
            opening: None,
        };
        let prepared = creative.prepare_setups(checked::<HookProposals>(json!({"events":[{"event_id":"event","candidates":[{"detail":"a note","existing_evidence":null,"future_direction":"read the note later","earliest_time":null,"required_conditions":[],"invalidating_conditions":[]}]}]}))).unwrap();
        assert!(creative.state.creative.hooks.is_empty());
        creative.accept_setups(prepared);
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
            plan: OpeningPlan::Opening {
                direction: crate::components::planning::drama::Direction {
                    topology_allocation: false,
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
        selected.accept_revision(prepared);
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
    #[test]
    fn diagnostics_and_prompt_edits_do_not_change_creative_selection() {
        let prompts =
            crate::config::RuntimeConfigFile::load(std::path::Path::new("runtime.toml")).unwrap();
        let planning = prompts.planner().as_ref().unwrap();
        let characters = planning.characters.clone();
        let first = prompts.drama_designer().clone().unwrap();
        let mut second: DramaConfig = first.clone().into_unchecked();
        second.event_designer_mut().payoff.instructions = "independent replacement prompt".into();
        let second = second.check(&characters).unwrap();
        let context = empty_context();
        let mut world = crate::components::planning::world::WorldState::default();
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
            planning.clone(),
            Some(first.clone()),
            context.clone(),
            "continue".into(),
            "root".into(),
        )
        .unwrap();
        let mut right = WorldPlanningSession::new(
            changed,
            planning.clone(),
            Some(second.clone()),
            context.clone(),
            "continue".into(),
            "root".into(),
        )
        .unwrap();
        let a = CreativePlanning::new(
            &left, &first, &context, "continue", "root", "attempt", "request",
        )
        .unwrap()
        .unwrap();
        let b = CreativePlanning::new(
            &right, &second, &context, "continue", "root", "attempt", "request",
        )
        .unwrap()
        .unwrap();
        assert_eq!(a.seed, b.seed);
        let ap = a.opening_plan().unwrap();
        let bp = b.opening_plan().unwrap();
        assert_ne!(
            ap.task(&a).unwrap().request.instructions,
            bp.task(&b).unwrap().request.instructions
        );
        assert!(
            !bp.task(&b)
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
        let selected_a = a.choose(ap, checked::<Openings>(raw.clone())).unwrap();
        let selected_b = b.choose(bp, checked::<Openings>(raw)).unwrap();
        a.finish(&mut left, Some(selected_a));
        b.finish(&mut right, Some(selected_b));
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
