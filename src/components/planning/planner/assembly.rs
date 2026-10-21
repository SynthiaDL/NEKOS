//! Typed recognition assembly and semantic checks over a disposable world preview.
use super::{
    EventsResult, InteractionResult, MetricsResult, PersonaResult, PlanningRequest, PlanningTask,
    RecognitionResult, Result, WorldPlanningSession, WorldPlanningUpdate, invalid,
};
use crate::components::planning::PlannedWorld;
use crate::components::planning::drama::InterventionAssessment;
use crate::components::planning::recognition::CharacterizationTemplate;
use crate::components::planning::tasks::CharacterizationsResult;
use crate::storage::Error as StorageError;

use crate::contracts::state::Unchecked;
use std::sync::Arc;

pub struct Recognition<State = RecognitionPending> {
    state: State,
}
pub struct RecognitionPending {
    result: RecognitionResult,
}
pub struct RecognitionChecked {
    origin: Arc<()>,
    background: Arc<()>,
    prepared: CheckedRecognition,
}
enum CheckedRecognition {
    Metrics(MetricsResult),
    Characterizations(CharacterizationsResult),
    Coupling(crate::components::planning::drama::ActivityCoupling),
    Persona {
        value: PersonaResult,
        protected: std::collections::BTreeSet<String>,
        appearances: Vec<crate::components::planning::drama::AppearanceBatch>,
        through: usize,
    },
    Interaction {
        value: InteractionResult,
        topology: crate::components::planning::drama::topology::State,
        required: std::collections::BTreeSet<String>,
    },
    Events {
        value: EventsResult,
        creative: Box<crate::components::planning::drama::events::CreativeState>,
        reviews: Vec<
            crate::components::planning::drama::DirectionReview<
                crate::components::planning::drama::ReviewChecked,
            >,
        >,
    },
}
impl Recognition {
    pub fn new(result: RecognitionResult) -> Self {
        Self {
            state: RecognitionPending { result },
        }
    }
}
pub struct Background<State = Unchecked> {
    value: crate::components::planning::background::BackgroundUpdate,
    state: State,
}
pub struct BackgroundChecked {
    origin: Arc<()>,
    identity: Arc<()>,
    next: crate::components::planning::background::BackgroundState,
}
impl Background {
    pub fn new(value: crate::components::planning::background::BackgroundUpdate) -> Self {
        Self {
            value,
            state: Unchecked,
        }
    }
}
impl<State> Background<State> {
    pub fn update(&self) -> &crate::components::planning::background::BackgroundUpdate {
        &self.value
    }
}
pub struct WorldUpdate<State = UpdatePending> {
    state: State,
}
pub struct UpdatePending {
    value: WorldPlanningUpdate,
}
impl WorldUpdate {
    pub fn new(value: WorldPlanningUpdate) -> Self {
        Self {
            state: UpdatePending { value },
        }
    }
    pub fn prepare(self, planner: &WorldPlanningSession) -> Result<WorldUpdate<UpdateReady>> {
        planner.prepare_update(self.state.value)
    }
}
pub struct UpdateReady {
    origin: Arc<()>,
    planner: WorldPlanningSession,
}
impl WorldUpdate<UpdateReady> {
    pub fn apply(self, planner: &mut WorldPlanningSession) -> Result<()> {
        if !Arc::ptr_eq(&self.state.origin, &planner.boundary) {
            return Err(invalid(
                "prepared world belongs to a different planning boundary",
            ));
        }
        *planner = self.state.planner;
        planner.boundary = Arc::new(());
        Ok(())
    }
}

#[derive(Default)]
struct Recognitions {
    persona: Option<PersonaResult>,
    interaction: Option<InteractionResult>,
    events: Option<EventsResult>,
    metrics: Option<MetricsResult>,
    characterizations: Option<CharacterizationsResult>,
    coupling: Option<crate::components::planning::drama::ActivityCoupling>,
}
impl Recognitions {
    fn output(
        self,
        background: crate::components::planning::background::BackgroundUpdate,
        enabled: bool,
    ) -> Result<(
        WorldPlanningUpdate,
        Option<crate::components::planning::drama::ActivityCoupling>,
    )> {
        if !enabled {
            if self.persona.is_some()
                || self.interaction.is_some()
                || self.events.is_some()
                || self.metrics.is_some()
                || self.characterizations.is_some()
                || self.coupling.is_some()
            {
                return Err(invalid("disabled drama must not return assessments"));
            }
            return Ok((
                WorldPlanningUpdate {
                    background,
                    drama: None,
                    appearances: vec![],
                },
                None,
            ));
        }
        let persona = self
            .persona
            .ok_or_else(|| invalid("missing persona result"))?;
        let interaction = self
            .interaction
            .ok_or_else(|| invalid("missing interaction result"))?;
        let events = self
            .events
            .ok_or_else(|| invalid("missing events result"))?;
        Ok((
            WorldPlanningUpdate {
                background,
                appearances: persona.appearances,
                drama: Some(InterventionAssessment {
                    eligibility: persona.eligibility,
                    topology_turns: interaction.topology_turns,
                    required_actors: interaction.required_actors,
                    pending_requests: interaction.pending_requests,
                    reviews: events.reviews,
                    facts: events.facts,
                    block_new_reason: events.block_new_reason,
                    metrics: self.metrics.map(|v| v.metrics),
                    characterizations: self
                        .characterizations
                        .map_or_else(Vec::new, |v| v.characterizations),
                }),
            },
            self.coupling,
        ))
    }
}
impl WorldPlanningSession {
    pub fn background_task(
        &self,
        instructions: &crate::components::planning::config::PlanningInstructions,
    ) -> Result<PlanningRequest> {
        let request = self.background_request(instructions)?;
        Ok(PlanningRequest {
            task: PlanningTask::Background,
            request,
            committed_turns: self.recent_turns(PlanningTask::Background),
        })
    }
    pub fn coupling_task(&self) -> Result<Option<PlanningRequest>> {
        Ok(self.coupling_request()?.map(|request| PlanningRequest {
            task: PlanningTask::Coupling,
            request,
            committed_turns: self.recent_turns(PlanningTask::Coupling),
        }))
    }
    pub(super) fn recent_turns(&self, task: PlanningTask) -> Vec<u64> {
        self.context
            .transcript
            .iter()
            .skip(
                self.context
                    .transcript
                    .len()
                    .saturating_sub(self.planning.input_windows[&task]),
            )
            .map(|t| t.turn.turn_sequence)
            .collect()
    }
    pub(crate) fn characterization_template(
        &self,
        task: PlanningRequest,
    ) -> CharacterizationTemplate {
        CharacterizationTemplate::new(
            task,
            self.clone(),
            self.characterization_candidates()
                .into_iter()
                .cloned()
                .collect(),
        )
    }
    pub fn check_background(&self, value: Background) -> Result<Background<BackgroundChecked>> {
        if self.output.is_some() {
            return Err(invalid("endpoint already accepted"));
        }
        let next = self.state.background.apply(
            &value.value,
            &self.characters,
            &self.context.session.player_character,
            &self.context.current_time,
        )?;
        Ok(Background {
            value: value.value,
            state: BackgroundChecked {
                origin: self.boundary.clone(),
                identity: Arc::new(()),
                next,
            },
        })
    }
    fn committed_evidence(&self) -> Result<Vec<(usize, String)>> {
        self.context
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
            .collect()
    }
    /// Check one recognition without advancing directions or drawing any allocations.
    pub fn check_recognition(
        &self,
        result: Recognition,
        background: &Background<BackgroundChecked>,
    ) -> Result<Recognition<RecognitionChecked>> {
        if !Arc::ptr_eq(&background.state.origin, &self.boundary) {
            return Err(invalid(
                "background belongs to a different planning boundary",
            ));
        }
        let value = result.state.result;
        let state = self
            .state
            .drama
            .as_ref()
            .ok_or_else(|| invalid("missing drama state"))?;
        let committed = self.committed_evidence()?;
        let player = &self.context.session.player_character;
        let turn = self.context.transcript.len() + 1;
        let prepared = match value {
            RecognitionResult::Coupling(value) => {
                value.validate()?;
                CheckedRecognition::Coupling(value)
            }
            RecognitionResult::Characterizations(value) => {
                self.drama_config()?.characterizations().validate_verdicts(
                    &self.characterization_candidates(),
                    &value.characterizations,
                )?;
                CheckedRecognition::Characterizations(value)
            }
            RecognitionResult::Persona(value) => {
                let protected = crate::components::planning::drama::validate::validate_persona(
                    self.drama_config()?,
                    &value.eligibility,
                    player,
                    turn,
                )?;
                for citation in value
                    .eligibility
                    .iter()
                    .flat_map(|e| &e.active_facets)
                    .flat_map(|f| &f.evidence)
                {
                    if !committed.iter().any(|(n, _)| *n == citation.turn) {
                        return Err(invalid("active facet evidence needs a committed turn"));
                    }
                }
                let mut next = state.clone();
                next.refresh_appearances(
                    self.drama_config()?,
                    &value.appearances,
                    &committed,
                    player,
                )?;
                CheckedRecognition::Persona {
                    value,
                    protected,
                    appearances: next.appearances,
                    through: next.appearances_through_turn,
                }
            }
            RecognitionResult::Interaction(value) => {
                let mut topology = state.topology.clone();
                let mut characters = self.characters.clone();
                characters.push(player.clone());
                topology.refresh(&value.topology_turns, &committed, &characters)?;
                let required =
                    crate::components::planning::drama::validate::validate_required_actors(
                        &value.required_actors,
                        &self.characters,
                        player,
                    )?;
                for request in &value.pending_requests {
                    request.validate(&self.characters, committed.last().map_or(0, |(n, _)| *n))?;
                }
                CheckedRecognition::Interaction {
                    value,
                    topology,
                    required,
                }
            }
            RecognitionResult::Metrics(value) => self.prepare_metrics(value, player)?,
            RecognitionResult::Events(value) => self.prepare_events(value, &background.value)?,
        };
        Ok(Recognition {
            state: RecognitionChecked {
                origin: self.boundary.clone(),
                background: background.state.identity.clone(),
                prepared,
            },
        })
    }
    fn prepare_metrics(&self, value: MetricsResult, player: &str) -> Result<CheckedRecognition> {
        let config = self.drama_config()?;
        let window = self.metric_window(config.intervention().window);
        if window.len() < config.intervention().minimum_samples {
            return Err(invalid("metrics returned before window ready"));
        }
        let turns = window
            .iter()
            .map(|t| {
                usize::try_from(t.turn).map_err(|_| {
                    StorageError::InvalidStoredDocument(
                        "turn sequence exceeds platform index range".into(),
                    )
                })
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        value.metrics.validate(config, player, &turns)?;
        Ok(CheckedRecognition::Metrics(value))
    }
    fn prepare_events(
        &self,
        value: EventsResult,
        background: &crate::components::planning::background::BackgroundUpdate,
    ) -> Result<CheckedRecognition> {
        let state = self
            .state
            .drama
            .as_ref()
            .ok_or_else(|| invalid("missing drama state"))?;
        let committed = self.committed_evidence()?;
        let player = &self.context.session.player_character;
        let turn = self.context.transcript.len() + 1;

        let mut creative = state.creative.clone();
        let mut characters = self.characters.clone();
        characters.push(player.clone());
        creative.reconcile(
            &value.facts,
            &committed,
            &characters,
            &background.target_time,
            turn,
        )?;
        if value
            .block_new_reason
            .as_ref()
            .is_some_and(|r| r.trim().is_empty())
        {
            return Err(invalid("empty block reason"));
        }
        if value.reviews.len() != state.directions().count()
            || state.directions().any(|d| {
                value
                    .reviews
                    .iter()
                    .filter(|r| r.episode_id == d.core.id)
                    .count()
                    != 1
            })
        {
            return Err(invalid(
                "reviews must cover every effective direction exactly once",
            ));
        }
        for review in &value.reviews {
            if review.evidence.iter().any(|e| {
                e.turn
                    .is_some_and(|n| !committed.iter().any(|(t, _)| *t == n))
            }) {
                return Err(invalid("drama evidence outside committed branch"));
            }
            let related = creative
                .events
                .iter()
                .filter(|e| e.source_direction.as_deref() == Some(review.episode_id.as_str()))
                .collect::<Vec<_>>();
            crate::components::planning::drama::events::validate_direction_events(
                &review.status,
                &related,
            )?;
        }
        let mut reviews = Vec::new();
        for direction in state.directions() {
            let review = value
                .reviews
                .iter()
                .find(|r| r.episode_id == direction.core.id)
                .ok_or_else(|| invalid("missing direction review"))?;
            reviews.push(
                crate::components::planning::drama::DirectionReview::new(review.clone())
                    .check(&direction.core, turn)?,
            );
        }
        self.validate_event_sources(&creative, &value.facts)?;
        Ok(CheckedRecognition::Events {
            value,
            creative: Box::new(creative),
            reviews,
        })
    }
    pub fn prepare_recognitions(
        &self,
        background: Background<BackgroundChecked>,
        values: Vec<Recognition<RecognitionChecked>>,
    ) -> Result<WorldUpdate<UpdateReady>> {
        if self.output.is_some() {
            return Err(invalid("endpoint already accepted"));
        }
        if !Arc::ptr_eq(&background.state.origin, &self.boundary) {
            return Err(invalid(
                "background belongs to a different planning boundary",
            ));
        }
        let mut batch = Recognitions::default();
        let mut next = self.clone();
        let mut protected = std::collections::BTreeSet::new();
        let mut required = std::collections::BTreeSet::new();
        let mut reviews = Vec::new();
        for result in values {
            if !Arc::ptr_eq(&result.state.origin, &self.boundary)
                || !Arc::ptr_eq(&result.state.background, &background.state.identity)
            {
                return Err(invalid(
                    "recognition belongs to a different planning boundary or background",
                ));
            }
            let drama = next
                .state
                .drama
                .as_mut()
                .ok_or_else(|| invalid("missing drama state"))?;
            let duplicate = match result.state.prepared {
                CheckedRecognition::Metrics(value) => batch.metrics.replace(value).is_some(),
                CheckedRecognition::Characterizations(value) => {
                    batch.characterizations.replace(value).is_some()
                }
                CheckedRecognition::Coupling(value) => batch.coupling.replace(value).is_some(),
                CheckedRecognition::Persona {
                    value,
                    protected: actors,
                    appearances,
                    through,
                } => {
                    protected = actors;
                    drama.appearances = appearances;
                    drama.appearances_through_turn = through;
                    batch.persona.replace(value).is_some()
                }
                CheckedRecognition::Interaction {
                    value,
                    topology,
                    required: actors,
                } => {
                    drama.topology = topology;
                    required = actors;
                    batch.interaction.replace(value).is_some()
                }
                CheckedRecognition::Events {
                    value,
                    creative,
                    reviews: changes,
                } => {
                    drama.creative = *creative;
                    reviews = changes;
                    batch.events.replace(value).is_some()
                }
            };
            if duplicate {
                return Err(invalid("duplicate recognition component"));
            }
        }
        let (output, coupling) = batch.output(background.value, self.config.is_some())?;
        if let Some(coupling) = coupling {
            next.state
                .drama
                .as_mut()
                .ok_or_else(|| invalid("missing drama state"))?
                .activity_coupling = Some(coupling);
        }
        next.apply_prepared(
            &output,
            background.state.next,
            crate::components::planning::drama::validate::AdvanceChecks {
                protected_actors: protected,
                required_actors: required,
                reviews,
            },
        )?;
        Ok(WorldUpdate {
            state: UpdateReady {
                origin: self.boundary.clone(),
                planner: next,
            },
        })
    }
    /// Check an external aggregate through the same single-component acceptance path.
    fn prepare_update(&self, value: WorldPlanningUpdate) -> Result<WorldUpdate<UpdateReady>> {
        let background = self.check_background(Background::new(value.background))?;
        let mut values = Vec::new();
        if let Some(a) = value.drama {
            values.push(RecognitionResult::Persona(PersonaResult {
                eligibility: a.eligibility,
                appearances: value.appearances,
            }));
            values.push(RecognitionResult::Interaction(InteractionResult {
                topology_turns: a.topology_turns,
                required_actors: a.required_actors,
                pending_requests: a.pending_requests,
            }));
            values.push(RecognitionResult::Events(EventsResult {
                facts: a.facts,
                reviews: a.reviews,
                block_new_reason: a.block_new_reason,
            }));
            if let Some(metrics) = a.metrics {
                values.push(RecognitionResult::Metrics(MetricsResult { metrics }));
            }
            values.push(RecognitionResult::Characterizations(
                CharacterizationsResult {
                    characterizations: a.characterizations,
                },
            ));
        } else if !value.appearances.is_empty() {
            return Err(invalid("appearances require drama assessment"));
        }
        let values = values
            .into_iter()
            .map(|v| self.check_recognition(Recognition::new(v), &background))
            .collect::<Result<_>>()?;
        self.prepare_recognitions(background, values)
    }
    pub(crate) fn new_direction_blocked(&self) -> bool {
        self.output
            .as_ref()
            .and_then(|o| o.drama.as_ref())
            .is_some_and(|a| a.block_new_reason.is_some())
    }
    pub(crate) fn into_plan(self) -> Result<PlannedWorld> {
        let start = self
            .state
            .through_time
            .as_deref()
            .ok_or_else(|| invalid("planner omitted settled time"))?;
        let inputs = self
            .world_inputs()?
            .with_timing(&self.context.current_time, start);
        Ok(PlannedWorld {
            snapshot: self.state,
            inputs,
        })
    }
}
