use crate::components::planning::output::WorldPlanningUpdate;
// Parallel v16 background authorship and committed narrative recognition.
use crate::Error;
use crate::Result;
use crate::components::context::CommittedContext;
use crate::components::error::Error as ComponentError;
use crate::components::planning::tasks::EventsResult;
use crate::components::planning::tasks::InteractionResult;
use crate::components::planning::tasks::MetricsResult;
use crate::components::planning::tasks::PersonaResult;
use crate::components::planning::tasks::PlanningRequest;
use crate::components::planning::tasks::PlanningTask;
use crate::components::planning::tasks::RecognitionResult;
use crate::components::planning::world::WorldState;
use crate::components::turns::time::timestamp;
use crate::inference::types::StructuredRequest;
use crate::storage::Error as StorageError;
mod assembly;
pub use assembly::{
    Background, BackgroundChecked, Recognition, RecognitionChecked, RecognitionPending,
    UpdatePending, UpdateReady, WorldUpdate,
};
pub(crate) mod requests;

fn invalid(message: &str) -> Error {
    ComponentError::InvalidModelOutput(format!("world planning: {message}")).into()
}

#[derive(Clone)]
pub struct WorldPlanningSession {
    state: WorldState,
    boundary: std::sync::Arc<()>,
    planning: crate::components::planning::config::PlanningConfig,
    config: Option<
        crate::components::planning::drama::DramaConfig<
            crate::components::planning::drama::ConfigChecked,
        >,
    >,
    characters: Vec<String>,
    context: CommittedContext,
    input: String,
    seed_material: String,
    characterization_seed: Option<String>,
    drama_start_time: String,
    output: Option<WorldPlanningUpdate>,
}
impl WorldPlanningSession {
    fn drama_config(
        &self,
    ) -> Result<
        &crate::components::planning::drama::DramaConfig<
            crate::components::planning::drama::ConfigChecked,
        >,
    > {
        self.config
            .as_ref()
            .ok_or_else(|| invalid("drama is disabled"))
    }
    pub(super) fn boundary_id(&self) -> std::sync::Arc<()> {
        self.boundary.clone()
    }
    pub fn state(&self) -> &WorldState {
        &self.state
    }
    /// Diagnostic serialization does not expose the mutable state representation to workflow.
    pub(crate) fn draw_diagnostic(&self) -> Result<String> {
        Ok(serde_json::to_string(&self.state.drama)?)
    }
    pub fn context(&self) -> &CommittedContext {
        &self.context
    }
    pub(super) fn apply_creative_state(
        &mut self,
        state: crate::components::planning::drama::DramaState,
    ) {
        self.state.drama = Some(state);
        self.boundary = std::sync::Arc::new(());
    }
    fn validate_event_sources(
        &self,
        creative: &crate::components::planning::drama::events::CreativeState,
        facts: &crate::components::planning::drama::events::FactReview,
    ) -> Result<()> {
        validate_event_sources(
            self.state
                .drama
                .as_ref()
                .ok_or_else(|| invalid("missing drama state"))?,
            creative,
            facts,
        )
    }

    pub fn new(
        mut state: WorldState,
        planning: crate::components::planning::config::PlanningConfig,
        config: Option<
            crate::components::planning::drama::DramaConfig<
                crate::components::planning::drama::ConfigChecked,
            >,
        >,
        context: CommittedContext,
        input: String,
        seed_material: String,
    ) -> Result<Self> {
        planning.validate()?;
        let characters = planning.characters.clone();
        if config
            .as_ref()
            .is_some_and(|c| !c.enabled() || c.characters() != characters.as_slice())
        {
            return Err(invalid(
                "drama configuration must be enabled and checked against the planning roster",
            ));
        }
        if state.version != 16
            || state
                .through_time
                .as_ref()
                .map(|t| timestamp(t))
                .transpose()?
                .is_some_and(|t| timestamp(&context.current_time).is_ok_and(|now| t > now))
        {
            return Err(ComponentError::IncompatibleWorldState.into());
        }
        timestamp(&context.current_time)?;
        if config.is_some() && state.drama.is_none() {
            return Err(ComponentError::IncompatibleWorldState.into());
        }
        if let Some(drama) = &mut state.drama {
            drama.expire_single_beat(context.transcript.len() + 1);
            drama.activity_coupling = None;
        }
        let drama_start_time = state
            .through_time
            .clone()
            .unwrap_or_else(|| context.current_time.clone());
        Ok(Self {
            state,
            boundary: std::sync::Arc::new(()),
            planning,
            config,
            characters,
            context,
            input,
            seed_material,
            characterization_seed: None,
            drama_start_time,
            output: None,
        })
    }
    /// Only allocations made at this boundary may receive a new interpretation.
    pub fn drawn_characterization_selections(
        &self,
    ) -> Vec<&crate::components::planning::drama::Selection> {
        let turn = self.context.transcript.len() + 1;
        self.state
            .drama
            .iter()
            .flat_map(|state| {
                state
                    .directions
                    .iter()
                    .chain(state.pending_allocation.iter().map(|p| &p.direction))
            })
            .filter(|d| d.core.created_turn == turn)
            .flat_map(|d| &d.core.selections)
            .collect()
    }

    pub(crate) fn apply_draw_characterizations(
        &mut self,
        verdicts: super::recognition::DrawVerdicts<super::recognition::DrawChecked>,
    ) -> Result<()> {
        if !std::sync::Arc::ptr_eq(&verdicts.state.origin, &self.boundary) {
            return Err(invalid(
                "characterizations belong to a different planning boundary",
            ));
        }
        let config = self.drama_config()?.clone();
        let verdicts = verdicts.value.characterizations;
        let turn = self.context.transcript.len() + 1;
        let seed = self
            .characterization_seed
            .as_deref()
            .ok_or_else(|| invalid("characterization assignment requires an accepted draw"))?;
        let state = self
            .state
            .drama
            .as_mut()
            .ok_or_else(|| invalid("missing drama state"))?;
        let mut traces = Vec::new();
        for direction in state
            .directions
            .iter_mut()
            .chain(
                state
                    .pending_allocation
                    .iter_mut()
                    .map(|p| &mut p.direction),
            )
            .filter(|d| d.core.created_turn == turn)
        {
            let assigned =
                config
                    .characterizations()
                    .assign(&mut direction.core.selections, &verdicts, seed);
            traces.extend(assigned);
        }
        let realizations: Vec<_> = state
            .directions
            .iter()
            .chain(state.pending_allocation.iter().map(|p| &p.direction))
            .filter(|d| d.core.created_turn == turn)
            .flat_map(|d| &d.core.selections)
            .cloned()
            .collect();
        if let Some(trace) = &mut state.last_trace {
            trace["characterizations"] = serde_json::json!(traces);
            if trace.get("realizations").is_some() {
                trace["realizations"] = serde_json::json!(realizations);
            }
        }
        self.boundary = std::sync::Arc::new(());
        Ok(())
    }

    fn characterization_candidates(
        &self,
    ) -> Vec<&crate::components::planning::characterization::Candidate> {
        let Some(config) = &self.config else {
            return vec![];
        };
        config.characterizations().offered(
            &self.state.background.foreground,
            &self.context.session.player_character,
        )
    }

    fn apply_prepared(
        &mut self,
        value: &WorldPlanningUpdate,
        next: crate::components::planning::background::BackgroundState,
        checks: crate::components::planning::drama::validate::AdvanceChecks,
    ) -> Result<()> {
        if let Some(c) = self.config.clone() {
            let v = c.intervention();
            let a = value
                .drama
                .as_ref()
                .ok_or_else(|| invalid("missing independent drama assessment"))?;
            // Recognition ran concurrently against committed facts. Final endpoint
            // membership is enforced locally, never inferred from the other call.
            let mut assessment = a.clone();
            for e in &mut assessment.eligibility {
                e.present = value.background.foreground.contains(&e.actor);
                e.available &= e.present;
            }
            let a = &mut assessment;
            let window = self.metric_window(v.window);
            let turns: Vec<_> = window
                .iter()
                .map(|t| {
                    usize::try_from(t.turn).map_err(|_| {
                        StorageError::InvalidStoredDocument(
                            "turn sequence exceeds platform index range".into(),
                        )
                    })
                })
                .collect::<std::result::Result<_, StorageError>>()?;
            let seed = crate::components::planning::drama::projection::sampling_seed(
                v.sampling_seed.as_deref().unwrap_or(&self.seed_material),
                self.context.session.last_turn_id.as_deref(),
                &self.input,
            )?;
            self.characterization_seed = Some(seed.clone());
            let state = self
                .state
                .drama
                .as_mut()
                .ok_or_else(|| invalid("missing drama state; use :new"))?;
            // A turn begins when the previous one ended; the first turn's start is unknown.
            let transcript = &self.context.transcript;
            state.topology.stamp(&|turn| {
                transcript
                    .iter()
                    .find(|t| t.turn.turn_sequence.checked_add(1) == u64::try_from(turn).ok())
                    .map(|t| t.turn.end_time.clone())
            });
            let minutes = (timestamp(&value.background.target_time)?
                - timestamp(&self.drama_start_time)?)
            .as_seconds_f64()
                / 60.0;
            *state = crate::components::planning::drama::validate::Assessment {
                assessment: a,
                state: crate::components::planning::drama::validate::AssessmentChecked {
                    context: crate::components::planning::drama::DramaAdvanceContext {
                        config: &c,
                        player: &self.context.session.player_character,
                        seed: &seed,
                        turn: self.context.transcript.len() + 1,
                        at: &value.background.target_time,
                        minutes,
                        window_turns: &turns,
                    },
                    snapshot: state.clone(),
                    checks,
                },
            }
            .advance()?;
        } else {
            if value.drama.is_some() || !value.appearances.is_empty() {
                return Err(invalid("disabled drama must not return assessments"));
            }
            self.state.drama = None;
        }
        self.state.background = next;
        self.state.through_time = Some(value.background.target_time.clone());
        self.state
            .observed_through_turn_id
            .clone_from(&self.context.session.last_turn_id);
        self.output = Some(value.clone());
        Ok(())
    }
    pub fn world_inputs(&self) -> Result<crate::components::planning::output::WorldInputs> {
        let output = self
            .output
            .as_ref()
            .ok_or_else(|| invalid("planner has not finished"))?;
        Ok(
            crate::components::planning::output::WorldInputs::from_background(
                output.background.clone(),
            ),
        )
    }
    pub fn visible_changes(
        &self,
    ) -> Option<&[crate::components::planning::background::Perceptible]> {
        self.output
            .as_ref()
            .map(|o| o.background.visible.as_slice())
    }
}

fn validate_event_sources(
    state: &crate::components::planning::drama::DramaState,
    creative: &crate::components::planning::drama::events::CreativeState,
    facts: &crate::components::planning::drama::events::FactReview,
) -> Result<()> {
    for event in creative.events.iter().filter(|e| {
        facts.events.iter().any(|n| n.id == e.id)
            || facts.event_updates.iter().any(|n| n.id == e.id)
    }) {
        if let Some(id) = &event.source_direction {
            let source = state
                .directions()
                .map(|d| &d.core)
                .chain(state.ended.iter().map(|d| &d.direction.core))
                .find(|e| &e.id == id)
                .ok_or_else(|| invalid("event cites an unknown creative direction"))?;
            if event.evidence.iter().any(|e| e.turn < source.created_turn) {
                return Err(invalid("event predates its claimed creative direction"));
            }
        }
    }
    Ok(())
}
