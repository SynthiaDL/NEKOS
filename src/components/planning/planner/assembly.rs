//! Typed recognition assembly and semantic checks over a disposable world preview.
use super::products::PlannedWorld;
use super::session::{RelationshipInputReady, RelationshipPending, WorldPlanningSession};
use super::{
    EventsResult, InteractionResult, PersonaResult, PlanningRequest, PlanningTask,
    RecognitionResult, Result, WorldPlanningUpdate, invalid,
};
use crate::components::context::StoryContext;
use crate::components::planning::drama::{DramaAdvanceContext, DramaState, InterventionAssessment};
use crate::components::planning::identity::{BackgroundAcceptanceId, PlanningBoundaryId};
use crate::components::planning::output::WorldInputs;
use crate::components::planning::recognition::CharacterizationTemplate;
use crate::components::planning::state::PlanningState;
use crate::components::turns::time::timestamp;
use crate::contracts::state::Unchecked;
use std::collections::BTreeSet;

pub struct Recognition<State = RecognitionPending> {
    state: State,
}
pub struct RecognitionPending {
    result: RecognitionResult,
}
pub struct RecognitionChecked {
    origin: PlanningBoundaryId,
    background: BackgroundAcceptanceId,
    prepared: CheckedRecognition,
}
pub(super) enum CheckedRecognition {
    Relationships {
        input: RelationshipInputReady,
        observations: Vec<crate::components::planning::relationship::Observation>,
        through: usize,
    },
    Coupling(crate::components::planning::drama::ActivityCoupling),
    ReactiveGate(crate::components::planning::drama::events::ReactiveGateVerdict),
    Persona {
        value: PersonaResult,
        appearances: Vec<crate::components::planning::drama::AppearanceBatch>,
        through: usize,
    },
    Interaction {
        value: InteractionResult,
        activities: crate::components::planning::drama::activity::State,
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
    origin: PlanningBoundaryId,
    identity: BackgroundAcceptanceId,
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
    origin: PlanningBoundaryId,
    world: PlanningState,
    output: WorldPlanningUpdate,
    relationships: Option<RelationshipInputReady>,
    decision: super::super::drama::RoundDecision,
}
impl WorldUpdate<UpdateReady> {
    pub fn apply(self, planner: &mut WorldPlanningSession) -> Result<()> {
        if self.state.origin != planner.boundary {
            return Err(invalid(
                "prepared world belongs to a different planning boundary",
            ));
        }
        planner.state = self.state.world;
        planner.output = Some(self.state.output);
        planner.decision = self.state.decision;
        planner.boundary = PlanningBoundaryId::new();
        planner.relationship_finalized = false;
        planner.relationship_pending = self.state.relationships.map(|input| RelationshipPending {
            origin: planner.boundary,
            input,
        });
        Ok(())
    }
}

#[derive(Default)]
struct Recognitions {
    relationships: Option<RelationshipInputReady>,
    persona: Option<PersonaResult>,
    interaction: Option<InteractionResult>,
    events: Option<EventsResult>,
    coupling: Option<crate::components::planning::drama::ActivityCoupling>,
    reactive_gate: Option<crate::components::planning::drama::events::ReactiveGateVerdict>,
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
                || self.coupling.is_some()
                || self.reactive_gate.is_some()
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
                    activity_turns: interaction.activity_turns,
                    required_actors: interaction.required_actors,
                    pending_requests: interaction.pending_requests,
                    reviews: events.reviews,
                    facts: events.facts,
                    block_new_reason: events.block_new_reason,
                }),
            },
            self.coupling,
        ))
    }
}

/// Only single-component acceptance can prepare a drama advancement.
pub(in crate::components::planning) struct PreparedAdvance<'a> {
    assessment: &'a InterventionAssessment,
    foreground: &'a [String],
    context: DramaAdvanceContext<'a>,
    snapshot: DramaState,
    checks: AdvanceChecks,
}
struct AdvanceChecks {
    reviews: Vec<
        crate::components::planning::drama::DirectionReview<
            crate::components::planning::drama::ReviewChecked,
        >,
    >,
    reactive_gate: Option<crate::components::planning::drama::events::ReactiveGateVerdict>,
}
type AdvanceParts<'a> = (
    &'a InterventionAssessment,
    &'a [String],
    DramaAdvanceContext<'a>,
    DramaState,
    Vec<
        crate::components::planning::drama::DirectionReview<
            crate::components::planning::drama::ReviewChecked,
        >,
    >,
    Option<crate::components::planning::drama::events::ReactiveGateVerdict>,
);
impl<'a> PreparedAdvance<'a> {
    /// Consuming the proof exposes its bound inputs without permitting reassembly.
    pub(in crate::components::planning) fn into_advance_parts(self) -> AdvanceParts<'a> {
        let Self {
            assessment,
            foreground,
            context,
            snapshot,
            checks,
        } = self;
        (
            assessment,
            foreground,
            context,
            snapshot,
            checks.reviews,
            checks.reactive_gate,
        )
    }
}

impl WorldPlanningSession<'_> {
    pub fn background_task(&self) -> Result<PlanningRequest> {
        let request = self.background_request()?;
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
    pub fn reactive_gate_task(&self) -> Result<Option<PlanningRequest>> {
        Ok(self
            .reactive_gate_request()?
            .map(|request| PlanningRequest {
                task: PlanningTask::ReactiveGate,
                request,
                committed_turns: self.recent_turns(PlanningTask::ReactiveGate),
            }))
    }
    pub(super) fn recent_turns(&self, task: PlanningTask) -> Vec<u64> {
        crate::components::context::recent_slice(
            &self.context.transcript,
            self.input_windows[&task],
        )
        .iter()
        .map(|t| t.turn.turn_sequence)
        .collect()
    }
    pub fn characterization_template(&self) -> Result<Option<CharacterizationTemplate>> {
        if !self.drama_enabled() || !self.drama_config()?.characterizations().enabled {
            return Ok(None);
        }
        Ok(Some(CharacterizationTemplate::new(
            self.characterization_snapshot()?,
            self.characterization_candidates()
                .into_iter()
                .cloned()
                .collect(),
        )))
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
                origin: self.boundary,
                identity: BackgroundAcceptanceId::new(),
                next,
            },
        })
    }
    /// Check one recognition without advancing directions or drawing any allocations.
    pub fn check_recognition(
        &self,
        result: Recognition,
        background: &Background<BackgroundChecked>,
    ) -> Result<Recognition<RecognitionChecked>> {
        if background.state.origin != self.boundary {
            return Err(invalid(
                "background belongs to a different planning boundary",
            ));
        }
        let value = result.state.result;
        let state = self.state.drama.as_ref();
        let committed = self.context.committed_evidence()?;
        let player = &self.context.session.player_character;
        let turn = self.context.next_turn_number();
        let prepared = match value {
            RecognitionResult::Relationships(value) => self.prepare_relationships(value)?,
            RecognitionResult::Coupling(value) => {
                value.validate()?;
                CheckedRecognition::Coupling(value)
            }
            RecognitionResult::ReactiveGate(value) => CheckedRecognition::ReactiveGate(value),
            RecognitionResult::Persona(value) => {
                let state = state.ok_or_else(|| invalid("missing drama state"))?;
                crate::components::planning::drama::validate::validate_persona(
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
                    citation.validate(&committed)?;
                }
                let (appearances, through) = state.prepare_appearances(
                    self.drama_config()?,
                    &value.appearances,
                    &committed,
                    player,
                )?;
                CheckedRecognition::Persona {
                    value,
                    appearances,
                    through,
                }
            }
            RecognitionResult::Interaction(value) => {
                let state = state.ok_or_else(|| invalid("missing drama state"))?;
                let activities = match (&value.activity_recheck, state.activities.recheck_required)
                {
                    (Some(recheck), true) => {
                        let mut characters = self.characters.clone();
                        characters.push(player.clone());
                        state.activities.clone().rechecked(recheck, &characters)?
                    }
                    (None, false) => state.activities.clone(),
                    _ => {
                        return Err(invalid(
                            "activity recheck must match the migration requirement",
                        ));
                    }
                };
                let mut characters = self.characters.clone();
                characters.push(player.clone());
                let activities =
                    activities.refreshed(&value.activity_turns, &committed, &characters)?;
                crate::components::planning::drama::validate::validate_required_actors(
                    &value.required_actors,
                    &self.characters,
                    player,
                )?;
                for request in &value.pending_requests {
                    request.validate(&self.characters, committed.last().map_or(0, |(n, _)| *n))?;
                }
                CheckedRecognition::Interaction { value, activities }
            }
            RecognitionResult::Events(value) => self.prepare_events(value, &background.value)?,
        };
        Ok(Recognition {
            state: RecognitionChecked {
                origin: self.boundary,
                background: background.state.identity,
                prepared,
            },
        })
    }
    pub(super) fn prepare_relationships(
        &self,
        value: crate::components::planning::tasks::RelationshipsResult,
    ) -> Result<CheckedRecognition> {
        if !self.relationships.enabled {
            return Err(invalid(
                "disabled relationships must not return recognition",
            ));
        }
        if value
            .block_new_reason
            .as_ref()
            .is_some_and(|reason| reason.trim().is_empty())
        {
            return Err(invalid("relationship prohibition reason must not be empty"));
        }
        let recent: BTreeSet<_> = self
            .recent_turns(PlanningTask::Relationships)
            .into_iter()
            .map(usize::try_from)
            .collect::<std::result::Result<_, _>>()
            .map_err(|_| invalid("relationship turn exceeds platform index range"))?;
        let mut seen = BTreeSet::new();
        let mut opportunities = Vec::new();
        for opportunity in value.opportunities {
            let group = self
                .relationships
                .groups
                .iter()
                .find(|g| g.id == opportunity.group_id)
                .ok_or_else(|| invalid("unknown relationship opportunity group"))?;
            let mut candidates = BTreeSet::new();
            if !seen.insert(group.id.clone())
                || opportunity.candidates.is_empty()
                || opportunity.candidates.iter().any(|id| {
                    !candidates.insert(id)
                        || !group.candidate_ids.contains(id)
                        || !self
                            .relationships
                            .candidates
                            .iter()
                            .any(|c| c.id == *id && c.weight > 0)
                })
            {
                return Err(invalid(
                    "relationship opportunity needs unique offered candidates",
                ));
            }
            if !self.state.background.has_pair_in_scene(
                &self.context.session.player_character,
                &group.actor,
                &group.counterpart,
            ) {
                return Err(invalid(
                    "relationship opportunity actors must be in the committed scene",
                ));
            }
            let mut evidence = BTreeSet::new();
            if opportunity.evidence.is_empty()
                || opportunity
                    .evidence
                    .iter()
                    .any(|e| !recent.contains(&e.turn) || !evidence.insert(e.turn))
            {
                return Err(invalid(
                    "relationship opportunity evidence must cite unique recent turns",
                ));
            }
            opportunities.push(crate::components::planning::relationship::Opportunity {
                group_id: opportunity.group_id,
                candidate_ids: opportunity.candidates,
            });
        }
        let (observations, through) = self.prepare_relationship_realizations(value.realizations)?;
        Ok(CheckedRecognition::Relationships {
            input: RelationshipInputReady {
                opportunities,
                block_new_reason: value.block_new_reason,
            },
            observations,
            through,
        })
    }
    fn prepare_relationship_realizations(
        &self,
        realizations: Vec<crate::components::planning::tasks::RelationshipRealization>,
    ) -> Result<(
        Vec<crate::components::planning::relationship::Observation>,
        usize,
    )> {
        let expected: BTreeSet<_> = self
            .context
            .transcript
            .iter()
            .map(|t| t.turn.turn_number())
            .collect::<std::result::Result<BTreeSet<_>, _>>()
            .map_err(|_| invalid("relationship turn exceeds platform index range"))?
            .into_iter()
            .filter(|turn| *turn > self.state.relationships.through)
            .collect();
        let mut realized_turns = BTreeSet::new();
        let mut by_group = std::collections::BTreeMap::<String, Vec<usize>>::new();
        for realized in realizations {
            if !expected.contains(&realized.turn) || !realized_turns.insert(realized.turn) {
                return Err(invalid(
                    "relationship realizations must uniquely cover new committed turns",
                ));
            }
            let mut groups = BTreeSet::new();
            for group_id in realized.groups {
                if !groups.insert(group_id.clone())
                    || !self.relationships.groups.iter().any(|g| g.id == group_id)
                {
                    return Err(invalid(
                        "relationship realization needs unique configured groups",
                    ));
                }
                by_group.entry(group_id).or_default().push(realized.turn);
            }
        }
        if realized_turns != expected {
            return Err(invalid(
                "relationship realizations omitted a new committed turn",
            ));
        }
        let observations = by_group
            .into_iter()
            .map(
                |(group_id, turns)| crate::components::planning::relationship::Observation {
                    group_id,
                    turns,
                },
            )
            .collect();
        Ok((
            observations,
            expected
                .last()
                .copied()
                .unwrap_or(self.state.relationships.through),
        ))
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
        let committed = self.context.committed_evidence()?;
        let player = &self.context.session.player_character;
        let turn = self.context.next_turn_number();

        let creative = state.creative.clone();
        let mut characters = self.characters.clone();
        characters.push(player.clone());
        let event_designer = self.drama_config()?.event_designer();
        let creative = creative.reconciled(
            &value.facts,
            &committed,
            &characters,
            &background.target_time,
            turn,
            event_designer.reactive_comedy.cooldown_turns,
            event_designer.comedy_escalation.hard_max_beats,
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
                    .filter(|r| r.direction_id == d.core.id)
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
        }
        let mut reviews = Vec::new();
        for direction in state.directions() {
            let review = value
                .reviews
                .iter()
                .find(|r| r.direction_id == direction.core.id)
                .ok_or_else(|| invalid("missing direction review"))?;
            reviews.push(
                crate::components::planning::drama::DirectionReview::new(review.clone())
                    .check(&direction.core, turn)?,
            );
        }
        validate_event_sources(state, &creative, &value.facts)?;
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
        if background.state.origin != self.boundary {
            return Err(invalid(
                "background belongs to a different planning boundary",
            ));
        }
        let mut batch = Recognitions::default();
        let mut next = self.state.clone();
        let mut reviews = Vec::new();
        for result in values {
            let prepared = self.take_checked_recognition(result, background.state.identity)?;
            let duplicate = match prepared {
                CheckedRecognition::Relationships {
                    input,
                    observations,
                    through,
                } => {
                    next.relationships
                        .observe(self.relationships, &observations, through)?;
                    batch.relationships.replace(input).is_some()
                }
                CheckedRecognition::Coupling(value) => batch.coupling.replace(value).is_some(),
                CheckedRecognition::ReactiveGate(value) => {
                    batch.reactive_gate.replace(value).is_some()
                }
                CheckedRecognition::Persona {
                    value,
                    appearances,
                    through,
                } => {
                    let drama = next
                        .drama
                        .as_mut()
                        .ok_or_else(|| invalid("missing drama state"))?;
                    drama.appearances = appearances;
                    drama.appearances_through_turn = through;
                    batch.persona.replace(value).is_some()
                }
                CheckedRecognition::Interaction { value, activities } => {
                    let drama = next
                        .drama
                        .as_mut()
                        .ok_or_else(|| invalid("missing drama state"))?;
                    drama.activities = activities;
                    batch.interaction.replace(value).is_some()
                }
                CheckedRecognition::Events {
                    value,
                    creative,
                    reviews: changes,
                } => {
                    let drama = next
                        .drama
                        .as_mut()
                        .ok_or_else(|| invalid("missing drama state"))?;
                    drama.creative = *creative;
                    reviews = changes;
                    batch.events.replace(value).is_some()
                }
            };
            if duplicate {
                return Err(invalid("duplicate recognition component"));
            }
        }
        let relationships = batch.relationships.take();
        if self.relationships.enabled && relationships.is_none() {
            return Err(invalid("missing relationship recognition"));
        }
        let reactive_gate = batch.reactive_gate.take();
        let (mut output, coupling) = batch.output(background.value, self.config.is_some())?;
        if let Some(coupling) = coupling {
            next.drama
                .as_mut()
                .ok_or_else(|| invalid("missing drama state"))?
                .activity_coupling = Some(coupling);
        }
        let decision = self.apply_prepared(
            &mut next,
            &mut output,
            background.state.next,
            AdvanceChecks {
                reviews,
                reactive_gate,
            },
        )?;
        Ok(WorldUpdate {
            state: UpdateReady {
                origin: self.boundary,
                world: next,
                output,
                relationships,
                decision,
            },
        })
    }
    fn take_checked_recognition(
        &self,
        result: Recognition<RecognitionChecked>,
        background: BackgroundAcceptanceId,
    ) -> Result<CheckedRecognition> {
        if result.state.origin != self.boundary || result.state.background != background {
            return Err(invalid(
                "recognition belongs to a different planning boundary or background",
            ));
        }
        Ok(result.state.prepared)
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
                activity_recheck: None,
                activity_turns: a.activity_turns,
                required_actors: a.required_actors,
                pending_requests: a.pending_requests,
            }));
            values.push(RecognitionResult::Events(EventsResult {
                facts: a.facts,
                reviews: a.reviews,
                block_new_reason: a.block_new_reason,
            }));
        } else if !value.appearances.is_empty() {
            return Err(invalid("appearances require drama assessment"));
        }
        let values = values
            .into_iter()
            .map(|v| self.check_recognition(Recognition::new(v), &background))
            .collect::<Result<_>>()?;
        self.prepare_recognitions(background, values)
    }
    pub(in crate::components::planning) fn creative_decision(
        &self,
    ) -> &super::super::drama::RoundDecision {
        &self.decision
    }
    pub(crate) fn into_plan(mut self) -> Result<(StoryContext, PlannedWorld)> {
        if self.has_pending_ordinary_draw() {
            return Err(invalid(
                "pending ordinary draw must be resolved before finishing plan",
            ));
        }
        if self.relationships.enabled
            && (!self.relationship_finalized
                || self.state.relationships.last_advanced_turn != self.context.next_turn_number())
        {
            return Err(invalid(
                "relationship characterization has not been finalized",
            ));
        }
        let start = self
            .state
            .through_time
            .as_deref()
            .ok_or_else(|| invalid("planner omitted settled time"))?;
        let output = self
            .output
            .take()
            .ok_or_else(|| invalid("planner has not finished"))?;
        let inputs = WorldInputs::from_background(output.background)
            .with_timing(&self.context.current_time, start);
        Ok((self.context, PlannedWorld::new(self.state, inputs)))
    }
    fn apply_prepared(
        &self,
        world: &mut PlanningState,
        value: &mut WorldPlanningUpdate,
        next: crate::components::planning::background::BackgroundState,
        checks: AdvanceChecks,
    ) -> Result<super::super::drama::RoundDecision> {
        let mut decision = super::super::drama::RoundDecision::default();
        if let Some(c) = self.config {
            let v = c.intervention();
            let a = value
                .drama
                .as_mut()
                .ok_or_else(|| invalid("missing independent drama assessment"))?;
            // Recognition ran concurrently against committed facts. Final endpoint
            // membership is enforced locally, never inferred from the other call.
            let seed = crate::components::planning::drama::projection::sampling_seed(
                v.sampling_seed.as_deref().unwrap_or(&self.seed_material),
                self.context.session.last_turn_id.as_deref(),
                &self.input,
            )?;

            let mut state = world
                .drama
                .take()
                .ok_or_else(|| invalid("missing drama state; use :new"))?;
            // A turn begins when the previous one ended; the first turn's start is unknown.
            let transcript = &self.context.transcript;
            state.activities.stamp(
                &|turn| {
                    transcript
                        .iter()
                        .find(|t| t.turn.turn_sequence.checked_add(1) == u64::try_from(turn).ok())
                        .map(|t| t.turn.end_time.clone())
                },
                &|turn| {
                    transcript
                        .iter()
                        .find(|t| u64::try_from(turn).ok() == Some(t.turn.turn_sequence))
                        .map(|t| t.turn.end_time.clone())
                },
            );
            let minutes = (timestamp(&value.background.target_time)?
                - timestamp(&self.drama_start_time)?)
            .as_seconds_f64()
                / 60.0;
            let (advanced, round_decision) = PreparedAdvance {
                assessment: a,
                foreground: &value.background.foreground,
                context: crate::components::planning::drama::DramaAdvanceContext {
                    config: c,
                    committed_foreground: &world.background.foreground,
                    player: &self.context.session.player_character,
                    seed: &seed,
                    turn: self.context.next_turn_number(),
                    at: &value.background.target_time,
                    minutes,
                },
                snapshot: state,
                checks,
            }
            .advance()?;
            world.drama = Some(advanced);
            decision = round_decision;
        } else {
            if value.drama.is_some() || !value.appearances.is_empty() {
                return Err(invalid("disabled drama must not return assessments"));
            }
            world.drama = None;
        }
        world.background = next;
        world.through_time = Some(value.background.target_time.clone());
        world
            .observed_through_turn_id
            .clone_from(&self.context.session.last_turn_id);
        Ok(decision)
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
