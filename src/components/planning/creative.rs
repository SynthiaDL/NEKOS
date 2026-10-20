//! Creative task construction, deterministic selection and tentative lifecycle changes.
use super::tasks::{PlanningRequest, PlanningTask};
use crate::domain::Error as DomainError;
use crate::storage::Error as StorageError;
use crate::{
    Result,
    components::planning::BackgroundPlanner,
    domain::{
        drama::{
            InterventionState, ValidatedDramaConfig,
            events::{HookProposals, Opening, OpeningReview, Openings},
        },
        turns::ContextDraft,
    },
    inference::types::{CallOptions, StructuredRequest},
    prompt_config::render_player_character,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Debug, Clone)]
enum OpeningKind {
    Opening,
    Payoff { hook_id: String },
}
impl OpeningKind {
    fn phase(&self) -> &'static str {
        match self {
            Self::Opening => "opening",
            Self::Payoff { .. } => "payoff",
        }
    }
    fn task(&self) -> PlanningTask {
        match self {
            Self::Opening => PlanningTask::Opening,
            Self::Payoff { .. } => PlanningTask::Payoff,
        }
    }
}
#[derive(Clone)]
pub(crate) struct OpeningPlan {
    kind: OpeningKind,
    payload: Value,
    foreground: Vec<String>,
    required: Vec<String>,
    counterparts: Vec<String>,
}
pub(crate) struct CreativePlanning<'a> {
    state: InterventionState,
    config: &'a ValidatedDramaConfig,
    context: &'a ContextDraft,
    seed: String,
    base: Value,
    committed: Vec<(usize, String)>,
    turn: usize,
    attempt: &'a str,
    request_id: &'a str,
    opening: Option<OpeningPlan>,
}
/// A successfully prepared hook transition; application does not repeat validation or draws.
pub(crate) struct PreparedSetups(crate::domain::drama::events::CreativeState);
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
    pub(crate) fn new(
        planner: &BackgroundPlanner,
        config: &'a ValidatedDramaConfig,
        context: &'a ContextDraft,
        input: &str,
        root: &str,
        attempt: &'a str,
        request_id: &'a str,
    ) -> Result<Option<Self>> {
        if !config.enabled {
            return Ok(None);
        }
        let Some(state) = planner.state.drama.as_ref() else {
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
        let mut foreground = planner.state.background.foreground.clone();
        foreground.retain(|a| !state.topology.omitted().contains(a));
        foreground.push(context.session.player_character.clone());
        let dc = &config.event_designer.opening;
        let seed = serde_json::to_string(
            &json!({"boundary":context.session.last_turn_id,"input":input,"state":state,"root":root}),
        )?;
        let base = json!({"scene":context.scene_context,"canon":context.character_canon,
            "current_time":planner.state.through_time,"foreground":foreground,"visible_changes":planner.visible_changes(),
            "player_character":context.session.player_character,"current_input":input,
            "committed_turns":context.transcript.iter().skip(context.transcript.len().saturating_sub(config.intervention.window)).map(|t| json!({"turn":t.turn.turn_sequence,"user_input":t.turn.user_input,"narrative":t.narrative})).collect::<Vec<_>>(),"recent_events":state.creative.recent(dc.recent_events),
            "proposal_rejections":crate::domain::proposal_feedback::feedback_input(&state.creative.proposal_rejections),
            "candidate_count":dc.candidate_count,"protected_actors":state.protected_actors,"topology_adjustments":state.topology.adjustments,"omitted_actors":state.topology.omitted()});
        let topology_priority = state
            .pending_allocation
            .as_ref()
            .is_some_and(|p| p.direction.topology_allocation)
            || state
                .directions()
                .any(|d| d.topology_allocation && d.episode.created_turn == turn);
        let ready = (!planner.new_direction_blocked() && !topology_priority)
            .then(|| state.creative.ready_hook())
            .flatten();
        let opening = if let Some(hook) = ready {
            Some(OpeningPlan {
                kind: OpeningKind::Payoff {
                    hook_id: hook.id.clone(),
                },
                payload: serde_json::to_value(hook)?,
                foreground,
                required: vec![],
                counterparts: vec![],
            })
        } else if let Some(pending) = &state.pending_allocation {
            let selections: Vec<_> = pending
                .direction
                .episode
                .selections
                .iter()
                .filter(|s| {
                    s.realization.scale == crate::domain::drama::realization::Scale::MultiBeat
                })
                .collect();
            let required = selections.iter().map(|s| s.actor.clone()).collect();
            let counterparts = selections
                .iter()
                .filter(|s| s.realization.required)
                .filter_map(|s| s.realization.counterpart.clone())
                .collect();
            let foreground = foreground
                .into_iter()
                .filter(|a| !state.protected_actors.contains(a))
                .collect();
            Some(OpeningPlan {
                kind: OpeningKind::Opening,
                payload: serde_json::to_value(pending.direction.projection())?,
                foreground,
                required,
                counterparts,
            })
        } else {
            None
        };
        Ok(Some(Self {
            state: state.clone(),
            config,
            context,
            seed,
            base,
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
    ) -> &crate::domain::drama::events::CreativeFunction {
        match task {
            PlanningTask::Opening => &self.config.event_designer.opening,
            PlanningTask::Setups => &self.config.event_designer.setups,
            PlanningTask::Payoff => &self.config.event_designer.payoff,
            PlanningTask::OpeningReview => &self.config.event_designer.review,
            PlanningTask::OpeningRevision => &self.config.event_designer.revision,
            _ => unreachable!("creative task"),
        }
    }
    pub(crate) fn timeout_seconds(&self, task: PlanningTask) -> u64 {
        self.settings(task).timeout_seconds
    }
    fn task(
        &self,
        kind: PlanningTask,
        payload: &Value,
        schema: Value,
        instructions: String,
    ) -> Result<PlanningRequest> {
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
        let mut payload = payload.clone();
        payload["committed_turns"]=serde_json::to_value(selected.iter().map(|t|json!({"turn":t.turn.turn_sequence,"user_input":t.turn.user_input,"narrative":t.narrative})).collect::<Vec<_>>())?;
        payload["recent_events"] =
            serde_json::to_value(self.state.creative.recent(settings.recent_events))?;
        payload["candidate_count"] = settings.candidate_count.into();
        let mut task = PlanningRequest {
            task: kind,
            committed_turns: self
                .context
                .transcript
                .iter()
                .skip(
                    self.context
                        .transcript
                        .len()
                        .saturating_sub(settings.history_window),
                )
                .map(|t| t.turn.turn_sequence)
                .collect(),
            request: match kind {
                PlanningTask::Opening | PlanningTask::Setups | PlanningTask::Payoff => {
                    let phase = match kind {
                        PlanningTask::Opening => super::designer::DesignerPhase::Opening,
                        PlanningTask::Setups => super::designer::DesignerPhase::Setups,
                        _ => super::designer::DesignerPhase::Payoff,
                    };
                    super::designer::designer_request(
                        phase,
                        &self.config.event_designer,
                        payload.clone(),
                    )?
                }
                _ => StructuredRequest {
                    logical_context: None,
                    name: kind.label().into(),
                    instructions,
                    developer_instructions: String::new(),
                    options: CallOptions {
                        ..Default::default()
                    },
                    input: serde_json::to_string(&payload)?.into(),
                    schema,
                },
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
        let mut payload = self.base.clone();
        payload["phase"] = "setups".into();
        payload["task"] = serde_json::to_value(closed)?;
        self.task(
            PlanningTask::Setups,
            &payload,
            serde_json::to_value(schemars::schema_for!(HookProposals))?,
            self.instructions(PlanningTask::Setups),
        )
        .map(Some)
    }
    pub(crate) fn prepare_setups(&self, raw: Value) -> Result<PreparedSetups> {
        let value: HookProposals = serde_json::from_value(raw)?;
        let mut next = self.state.creative.clone();
        next.accept_hooks(
            &value,
            &self.committed,
            self.config.event_designer.setups.candidate_count,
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
    fn opening_payload(&self, plan: &OpeningPlan) -> Result<Value> {
        let mut payload = self.base.clone();
        payload["phase"] = plan.kind.phase().into();
        payload["task"] = plan.payload.clone();
        payload["foreground"] = serde_json::to_value(&plan.foreground)?;
        Ok(payload)
    }
    pub(crate) fn choose(&self, plan: &OpeningPlan, raw: Value) -> Result<OpeningSelection> {
        let result: Openings = serde_json::from_value(raw)?;
        let constraints = super::designer::OpeningConstraints {
            foreground: plan.foreground.clone(),
            required: plan.required.clone(),
            counterparts: plan.counterparts.clone(),
        };
        let phase = match plan.kind {
            OpeningKind::Opening => super::designer::OpeningMode::Opening,
            OpeningKind::Payoff { .. } => super::designer::OpeningMode::Payoff,
        };
        let indices = super::designer::valid_opening_indices(
            phase,
            &result,
            &constraints,
            self.settings(plan.kind.task()).candidate_count,
        )?;
        let valid: Vec<_> = indices
            .into_iter()
            .map(|i| (i, &result.candidates[i]))
            .collect();
        let phase = plan.kind.phase();
        let (trace, outcome) = if valid.is_empty() {
            (
                json!({"phase":phase,"valid_indices":[],"selected_index":null,"reason":"no eligible candidate; allocation not consumed"}),
                OpeningOutcome::Empty(plan.kind.clone()),
            )
        } else {
            let (index, point) =
                crate::domain::drama::pick(&self.seed, phase, &vec![1; valid.len()]);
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
        planner: &mut BackgroundPlanner,
        selection: Option<OpeningSelection>,
    ) {
        if let Some(selection) = selection {
            self.state.creative.opening_trace = Some(selection.trace);
            match selection.outcome {
                OpeningOutcome::Selected(selected) => match selected.plan.kind {
                    OpeningKind::Payoff { hook_id } => {
                        self.state.creative.selected_payoff = Some(hook_id);
                        self.state.creative.payoff_opening = Some(selected.opening);
                    }
                    OpeningKind::Opening => {
                        self.state
                            .accept_opening(Some(selected.opening), self.config, self.turn);
                    }
                },
                OpeningOutcome::Empty(OpeningKind::Opening) => {
                    self.state.accept_opening(None, self.config, self.turn);
                }
                OpeningOutcome::Empty(OpeningKind::Payoff { .. }) => {}
            }
        }
        planner.state.drama = Some(self.state);
    }
}
impl OpeningPlan {
    pub(crate) fn task(&self, creative: &CreativePlanning<'_>) -> Result<PlanningRequest> {
        creative.task(
            self.kind.task(),
            &creative.opening_payload(self)?,
            serde_json::to_value(schemars::schema_for!(Openings))?,
            creative.instructions(self.kind.task()),
        )
    }
}
pub(crate) fn decode_opening_review(raw: Value) -> Result<OpeningReview> {
    let value: OpeningReview = serde_json::from_value(raw)?;
    value.validate()?;
    Ok(value)
}

impl SelectedOpening {
    pub(crate) fn review_task(
        &self,
        creative: &CreativePlanning<'_>,
    ) -> Result<Option<PlanningRequest>> {
        if !creative.config.event_designer.opening_review_enabled
            || !matches!(self.plan.kind, OpeningKind::Opening)
        {
            return Ok(None);
        }
        let mut payload = creative.opening_payload(&self.plan)?;
        payload["selected_opening"] = serde_json::to_value(&self.opening)?;
        creative
            .task(
                PlanningTask::OpeningReview,
                &payload,
                serde_json::to_value(schemars::schema_for!(OpeningReview))?,
                render_player_character(
                    &creative.config.event_designer.review.instructions,
                    &creative.context.session.player_character,
                ),
            )
            .map(Some)
    }
    pub(crate) fn revision_task(
        &self,
        creative: &CreativePlanning<'_>,
        diagnosis: &OpeningReview,
    ) -> Result<Option<PlanningRequest>> {
        if !diagnosis.requires_revision {
            return Ok(None);
        }
        let mut payload = creative.opening_payload(&self.plan)?;
        payload["selected_opening"] = serde_json::to_value(&self.opening)?;
        payload["diagnosis"] = serde_json::to_value(diagnosis)?;
        payload["phase"] = "revision".into();
        payload["candidate_count"] = 1.into();
        let instructions = creative.instructions(PlanningTask::OpeningRevision);
        creative
            .task(
                PlanningTask::OpeningRevision,
                &payload,
                serde_json::to_value(schemars::schema_for!(Openings))?,
                instructions,
            )
            .map(Some)
    }
    pub(crate) fn prepare_revision(&self, raw: Value) -> Result<RevisedOpening> {
        let mut value: Openings = serde_json::from_value(raw)?;
        if value.candidates.len() != 1 {
            return Err(DomainError::InvalidModelOutput(
                "opening revision must return exactly one candidate".into(),
            )
            .into());
        }
        let candidate = value.candidates.remove(0);
        let original = &self.opening;
        let plan = &self.plan;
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
            return Err(DomainError::InvalidModelOutput(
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
    use crate::{
        contracts::persistence::Session,
        domain::drama::events::{ActualEvent, Citation, EventStatus},
    };

    #[test]
    fn prepared_hooks_apply_the_checked_transition_without_reinterpreting_the_proposal() {
        let prompts =
            crate::prompt_config::PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
        let config = prompts
            .drama_designer
            .unwrap()
            .into_validated(&prompts.planner.unwrap().characters)
            .unwrap();
        let context = ContextDraft {
            session: Session {
                id: "session".into(),
                player_character: "嘉祥".into(),
                last_turn_id: None,
                context_revision: 0,
                scene_id: None,
                parent_session_id: None,
                parent_session_last_turn_id: None,
            },
            transcript: vec![],
            current_time: "2026-10-01T12:00:00Z".into(),
            scene_context: String::new(),
            character_canon: String::new(),
        };
        let mut state = InterventionState::default();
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
            base: json!({}),
            committed: vec![(1, "final".into())],
            turn: 2,
            attempt: "attempt",
            request_id: "request",
            opening: None,
        };
        let prepared = creative.prepare_setups(json!({"events":[{"event_id":"event","candidates":[{"detail":"a note","existing_evidence":null,"future_direction":"read the note later","earliest_time":null,"required_conditions":[],"invalidating_conditions":[]}]}]})).unwrap();
        assert!(creative.state.creative.hooks.is_empty());
        creative.accept_setups(prepared);
        assert_eq!(creative.state.creative.setup_attempted, ["event"]);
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
            plan: OpeningPlan {
                kind: OpeningKind::Opening,
                payload: json!({}),
                foreground: vec!["a".into(), "b".into(), "c".into()],
                required: vec!["a".into()],
                counterparts: vec!["b".into()],
            },
            opening: original.clone(),
        };
        let mut invalid = original.clone();
        invalid.actors.push("c".into());
        assert!(
            selected
                .prepare_revision(json!({"candidates":[invalid]}))
                .is_err()
        );
        assert_eq!(selected.opening, original);
        let mut revised = original;
        revised.beginning = "revised".into();
        let prepared = selected
            .prepare_revision(json!({"candidates":[revised]}))
            .unwrap();
        selected.accept_revision(prepared);
        assert_eq!(selected.opening.beginning, "revised");
        assert_eq!(selected.opening.actors, ["a", "b"]);
    }
}
