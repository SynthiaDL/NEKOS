//! Typed recognition assembly and semantic checks over a disposable world preview.
use super::{
    BackgroundOutput, BackgroundPlanner, EventsResult, InteractionResult, MetricsResult,
    PersonaResult, PlanningRequest, PlanningTask, RecognitionResult, Result, invalid,
};
use crate::storage::Error as StorageError;
use crate::{
    components::planning::{
        PlannedWorld, recognition::CharacterizationTemplate, tasks::CharacterizationsResult,
    },
    domain::drama::{ActorMetrics, Eligibility, InterventionAssessment, Metrics, Repetition},
};

#[derive(Default)]
struct Recognitions {
    persona: Option<PersonaResult>,
    interaction: Option<InteractionResult>,
    events: Option<EventsResult>,
    metrics: Option<MetricsResult>,
    characterizations: Option<CharacterizationsResult>,
    coupling: Option<crate::domain::drama::ActivityCoupling>,
}
impl Recognitions {
    fn insert(&mut self, result: RecognitionResult) -> Result<()> {
        let duplicate = match result {
            RecognitionResult::Persona(v) => self.persona.replace(v).is_some(),
            RecognitionResult::Interaction(v) => self.interaction.replace(v).is_some(),
            RecognitionResult::Events(v) => self.events.replace(v).is_some(),
            RecognitionResult::Metrics(v) => self.metrics.replace(v).is_some(),
            RecognitionResult::Characterizations(v) => self.characterizations.replace(v).is_some(),
            RecognitionResult::Coupling(v) => self.coupling.replace(v).is_some(),
        };
        if duplicate {
            return Err(invalid("duplicate recognition component"));
        }
        Ok(())
    }
    fn output(
        self,
        background: crate::domain::background::BackgroundUpdate,
        enabled: bool,
    ) -> Result<(
        BackgroundOutput,
        Option<crate::domain::drama::ActivityCoupling>,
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
                BackgroundOutput {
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
            BackgroundOutput {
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
impl BackgroundPlanner {
    pub fn background_task(
        &self,
        instructions: &crate::prompt_config::PlanningInstructions,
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
                    .saturating_sub(self.config.input_windows[&task]),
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
    pub(crate) fn validate_background(
        &self,
        value: &crate::domain::background::BackgroundUpdate,
    ) -> Result<()> {
        self.state.background.apply(
            value,
            &self.characters,
            &self.context.session.player_character,
            &self.context.current_time,
        )?;
        Ok(())
    }
    fn neutral_assessment(&self) -> Result<InterventionAssessment> {
        let ready = self
            .context
            .transcript
            .len()
            .min(self.config.intervention.window)
            >= self.config.intervention.minimum_samples;
        Ok(InterventionAssessment {
            metrics: ready.then(|| Metrics {
                actors: self
                    .characters
                    .iter()
                    .filter(|a| *a != &self.context.session.player_character)
                    .map(|actor| ActorMetrics {
                        actor: actor.clone(),
                        persona_facets: Repetition::MostlyChanging,
                        evidence: vec![],
                    })
                    .collect(),
            }),
            characterizations: vec![],
            reviews: vec![],
            eligibility: self
                .characters
                .iter()
                .filter(|a| *a != &self.context.session.player_character)
                .map(|actor| Eligibility {
                    actor: actor.clone(),
                    available: false,
                    present: false,
                    exclusions: vec![],
                    active_facets: vec![],
                })
                .collect(),
            block_new_reason: None,
            facts: crate::domain::drama::events::FactReview {
                events: vec![],
                event_updates: vec![],
                hooks: vec![],
            },
            topology_turns: self
                .context
                .transcript
                .iter()
                .filter(|t| {
                    t.turn.turn_sequence
                        > self.state.drama.as_ref().map_or(0, |s| s.topology.through) as u64
                })
                .map(|t| {
                    Ok(crate::domain::drama::topology::Turn {
                        turn: usize::try_from(t.turn.turn_sequence).map_err(|_| {
                            StorageError::InvalidStoredDocument(
                                "turn sequence exceeds platform index range".into(),
                            )
                        })?,
                        structures: vec![],
                        scenes: vec![],
                    })
                })
                .collect::<Result<_>>()?,
            required_actors: vec![],
            pending_requests: vec![],
        })
    }
    fn neutral_appearances(&self) -> Result<Vec<crate::domain::drama::AppearanceBatch>> {
        let through = self
            .state
            .drama
            .as_ref()
            .map_or(0, |s| s.appearances_through);
        self.context
            .transcript
            .iter()
            .filter(|t| t.turn.turn_sequence > through as u64)
            .map(|t| {
                Ok(crate::domain::drama::AppearanceBatch {
                    turn: usize::try_from(t.turn.turn_sequence).map_err(|_| {
                        StorageError::InvalidStoredDocument(
                            "turn sequence exceeds platform index range".into(),
                        )
                    })?,
                    facets: vec![],
                })
            })
            .collect()
    }
    pub fn validate_recognition(
        &self,
        result: &RecognitionResult,
        background: &crate::domain::background::BackgroundUpdate,
    ) -> Result<()> {
        if let RecognitionResult::Coupling(coupling) = result {
            return Ok(coupling.validate()?);
        }
        if let RecognitionResult::Characterizations(value) = result {
            self.config.characterizations.validate_verdicts(
                &self.characterization_candidates(),
                &value.characterizations,
            )?;
        }
        let mut preview = self.clone();
        if !matches!(result, RecognitionResult::Events(_)) {
            preview
                .state
                .drama
                .as_mut()
                .ok_or_else(|| invalid("missing drama state"))?
                .directions
                .clear();
        }
        let mut assessment = self.neutral_assessment()?;
        let mut appearances = self.neutral_appearances()?;
        match result {
            RecognitionResult::Persona(v) => {
                appearances.clone_from(&v.appearances);
                assessment.eligibility.clone_from(&v.eligibility);
            }
            RecognitionResult::Interaction(v) => {
                assessment.topology_turns.clone_from(&v.topology_turns);
                assessment.required_actors.clone_from(&v.required_actors);
                assessment.pending_requests.clone_from(&v.pending_requests);
            }
            RecognitionResult::Events(v) => {
                assessment.reviews.clone_from(&v.reviews);
                assessment.facts.clone_from(&v.facts);
                assessment.block_new_reason.clone_from(&v.block_new_reason);
            }
            RecognitionResult::Metrics(v) => assessment.metrics = Some(v.metrics.clone()),
            RecognitionResult::Characterizations(v) => assessment
                .characterizations
                .clone_from(&v.characterizations),
            RecognitionResult::Coupling(_) => unreachable!(),
        }
        preview.accept(&BackgroundOutput {
            background: background.clone(),
            drama: Some(assessment),
            appearances,
        })
    }
    pub fn accept_recognitions(
        &mut self,
        background: crate::domain::background::BackgroundUpdate,
        values: Vec<RecognitionResult>,
    ) -> Result<()> {
        let mut batch = Recognitions::default();
        for result in values {
            batch.insert(result)?;
        }
        let (output, coupling) = batch.output(background, self.config.enabled)?;
        let mut next = self.clone();
        if let Some(coupling) = coupling {
            coupling.validate()?;
            next.state
                .drama
                .as_mut()
                .ok_or_else(|| invalid("missing drama state"))?
                .activity_coupling = Some(coupling);
        }
        next.accept(&output)?;
        *self = next;
        Ok(())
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
            snapshot: Some(self.state),
            inputs: Some(inputs),
        })
    }
}
