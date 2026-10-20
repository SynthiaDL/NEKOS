//! Creative task construction, deterministic selection and tentative lifecycle changes.
use super::tasks::{PlanningRequest, PlanningTask};
use crate::{
    Error, Result,
    background_planner::BackgroundPlanner,
    drama::{DramaConfig, InterventionState},
    drama_events::{HookProposals, Opening, OpeningReview, Openings},
    llm::{CallOptions, StructuredRequest},
    prompt_config::render_player_character,
    runtime_types::ContextDraft,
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
struct OpeningPlan {
    kind: OpeningKind,
    payload: Value,
    foreground: Vec<String>,
    required: Vec<String>,
    counterparts: Vec<String>,
}
pub(crate) struct CreativePlanning<'a> {
    state: InterventionState,
    config: &'a DramaConfig,
    context: &'a ContextDraft,
    seed: String,
    base: Value,
    committed: Vec<(usize, String)>,
    turn: usize,
    attempt: &'a str,
    request_id: &'a str,
    opening: Option<OpeningPlan>,
    chosen: Option<Opening>,
}
impl<'a> CreativePlanning<'a> {
    pub(crate) fn new(
        planner: &BackgroundPlanner,
        config: &'a DramaConfig,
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
            .map(|t| (t.turn.turn_sequence as usize, t.narrative.clone()))
            .collect();
        let mut foreground = planner.state.background.foreground.clone();
        foreground.retain(|a| !state.topology.omitted().contains(a));
        foreground.push(context.session.player_character.clone());
        let dc = &config.event_designer;
        let seed = serde_json::to_string(
            &json!({"boundary":context.session.last_turn_id,"input":input,"state":state,"config":config,"root":root}),
        )?;
        let base = json!({"scene":context.scene_context,"canon":context.character_canon,
            "current_time":planner.state.through_time,"foreground":foreground,"visible_changes":planner.visible_changes(),
            "player_character":context.session.player_character,"current_input":input,
            "committed_turns":context.transcript.iter().skip(context.transcript.len().saturating_sub(config.intervention.window)).map(|t| json!({"turn":t.turn.turn_sequence,"user_input":t.turn.user_input,"narrative":t.narrative})).collect::<Vec<_>>(),"recent_events":state.creative.recent(dc.recent_events),
            "proposal_rejections":crate::proposal_feedback::feedback_input(&state.creative.proposal_rejections),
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
                .filter(|s| s.realization.scale == crate::drama_realization::Scale::MultiBeat)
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
            chosen: None,
        }))
    }
    pub(crate) fn timeout_seconds(&self) -> u64 {
        self.config.event_designer.timeout_seconds
    }
    fn task(
        &self,
        kind: PlanningTask,
        payload: &Value,
        schema: Value,
        instructions: String,
    ) -> Result<PlanningRequest> {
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
                        .saturating_sub(self.config.intervention.window),
                )
                .map(|t| t.turn.turn_sequence)
                .collect(),
            request: StructuredRequest {
                logical_context: None,
                name: kind.label().into(),
                instructions,
                developer_instructions: String::new(),
                options: CallOptions {
                    thinking_enabled: Some(true),
                    ..Default::default()
                },
                input: serde_json::to_string(payload)?.into(),
                schema,
            },
        };
        task.bind(self.context, self.attempt, self.request_id)?;
        Ok(task)
    }
    fn instructions(&self) -> String {
        render_player_character(
            &self.config.event_designer.instructions,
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
            self.instructions(),
        )
        .map(Some)
    }
    pub(crate) fn validate_setups(&self, value: &HookProposals) -> Result<()> {
        self.state.creative.clone().accept_hooks(
            value,
            &self.committed,
            self.config.event_designer.candidate_count,
            &self.seed,
            self.turn,
        )
    }
    pub(crate) fn accept_setups(&mut self, value: &HookProposals) -> Result<()> {
        self.state.creative.accept_hooks(
            value,
            &self.committed,
            self.config.event_designer.candidate_count,
            &self.seed,
            self.turn,
        )
    }
    fn opening_payload(&self) -> Result<Value> {
        let plan = self
            .opening
            .as_ref()
            .ok_or_else(|| Error::InvalidModelOutput("no creative opening task".into()))?;
        let mut payload = self.base.clone();
        payload["phase"] = plan.kind.phase().into();
        payload["task"] = plan.payload.clone();
        payload["foreground"] = serde_json::to_value(&plan.foreground)?;
        Ok(payload)
    }
    pub(crate) fn opening_task(&self) -> Result<Option<PlanningRequest>> {
        let Some(plan) = &self.opening else {
            return Ok(None);
        };
        self.task(
            plan.kind.task(),
            &self.opening_payload()?,
            serde_json::to_value(schemars::schema_for!(Openings))?,
            self.instructions(),
        )
        .map(Some)
    }
    pub(crate) fn validate_openings(&self, value: &Openings) -> Result<()> {
        if !value.candidates.is_empty()
            && value.candidates.len() != self.config.event_designer.candidate_count
        {
            return Err(Error::InvalidModelOutput(
                "return configured candidate count or an empty list".into(),
            ));
        }
        Ok(())
    }
    pub(crate) fn choose(&mut self, result: &Openings) -> Result<()> {
        let plan = self
            .opening
            .as_ref()
            .ok_or_else(|| Error::InvalidModelOutput("no creative opening task".into()))?;
        let mut beginnings = BTreeSet::new();
        let valid: Vec<_> = result
            .candidates
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                beginnings.insert(p.beginning.trim())
                    && match plan.kind {
                        OpeningKind::Payoff { .. } => p.validate_payoff(&plan.foreground),
                        OpeningKind::Opening => p.validate(&plan.foreground, &plan.required),
                    }
                    && plan.counterparts.iter().all(|a| p.actors.contains(a))
            })
            .collect();
        let phase = plan.kind.phase();
        self.chosen = if valid.is_empty() {
            self.state.creative.opening_trace = Some(
                json!({"phase":phase,"valid_indices":[],"selected_index":null,"reason":"no eligible candidate; allocation not consumed"}),
            );
            None
        } else {
            let (index, point) = crate::drama::pick(&self.seed, phase, &vec![1; valid.len()]);
            self.state.creative.opening_trace = Some(
                json!({"phase":phase,"valid_indices":valid.iter().map(|(i,_)| i).collect::<Vec<_>>(),"point":point,"selected_index":valid[index].0}),
            );
            Some(valid[index].1.clone())
        };
        Ok(())
    }
    pub(crate) fn review_task(&self) -> Result<Option<PlanningRequest>> {
        if !self.config.event_designer.opening_review_enabled
            || !self
                .opening
                .as_ref()
                .is_some_and(|p| matches!(p.kind, OpeningKind::Opening))
        {
            return Ok(None);
        }
        let Some(opening) = &self.chosen else {
            return Ok(None);
        };
        let mut payload = self.opening_payload()?;
        payload["selected_opening"] = serde_json::to_value(opening)?;
        self.task(
            PlanningTask::OpeningReview,
            &payload,
            serde_json::to_value(schemars::schema_for!(OpeningReview))?,
            render_player_character(
                &self.config.event_designer.opening_review_instructions,
                &self.context.session.player_character,
            ),
        )
        .map(Some)
    }
    pub(crate) fn revision_task(
        &self,
        diagnosis: &OpeningReview,
    ) -> Result<Option<PlanningRequest>> {
        if !diagnosis.requires_revision {
            return Ok(None);
        }
        let opening = self
            .chosen
            .as_ref()
            .ok_or_else(|| Error::InvalidModelOutput("no selected opening to revise".into()))?;
        let mut payload = self.opening_payload()?;
        payload["selected_opening"] = serde_json::to_value(opening)?;
        payload["diagnosis"] = serde_json::to_value(diagnosis)?;
        payload["phase"] = "revision".into();
        payload["candidate_count"] = 1.into();
        let instructions = self.instructions()
            + "\n\n"
            + &render_player_character(
                &self.config.event_designer.opening_revision_instructions,
                &self.context.session.player_character,
            );
        self.task(
            PlanningTask::OpeningRevision,
            &payload,
            serde_json::to_value(schemars::schema_for!(Openings))?,
            instructions,
        )
        .map(Some)
    }
    pub(crate) fn validate_revision(&self, value: &Openings) -> Result<()> {
        let Some(candidate) = value
            .candidates
            .first()
            .filter(|_| value.candidates.len() == 1)
        else {
            return Err(Error::InvalidModelOutput(
                "opening revision must return exactly one candidate".into(),
            ));
        };
        let original = self
            .chosen
            .as_ref()
            .ok_or_else(|| Error::InvalidModelOutput("no selected opening to revise".into()))?;
        let plan = self
            .opening
            .as_ref()
            .ok_or_else(|| Error::InvalidModelOutput("no opening plan".into()))?;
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
            return Err(Error::InvalidModelOutput(
                "opening revision must preserve selected casting and eligibility".into(),
            ));
        }
        Ok(())
    }
    pub(crate) fn accept_revision(&mut self, mut value: Openings) -> Result<()> {
        self.validate_revision(&value)?;
        self.chosen = Some(value.candidates.remove(0));
        Ok(())
    }
    pub(crate) fn finish(mut self, planner: &mut BackgroundPlanner) {
        match self.opening.as_ref().map(|p| &p.kind) {
            Some(OpeningKind::Payoff { hook_id }) => {
                if self.chosen.is_some() {
                    self.state.creative.selected_payoff = Some(hook_id.clone());
                    self.state.creative.payoff_opening = self.chosen;
                }
            }
            Some(OpeningKind::Opening) => {
                self.state
                    .accept_opening(self.chosen, self.config, self.turn);
            }
            None => {}
        }
        planner.state.drama = Some(self.state);
    }
}
