//! Typed recognition assembly and semantic checks over a disposable world preview.
use super::products::PlannedWorld;
use super::session::{RelationshipPending, WorldPlanningSession};
use super::{
    EventsResult, InteractionResult, PersonaResult, PlanningRequest, PlanningTask,
    RecognitionResult, Result, WorldPlanningUpdate, invalid,
};
use crate::components::context::StoryContext;
use crate::components::planning::drama::{DramaAdvanceContext, DramaState, InterventionAssessment};
use crate::components::planning::identity::{BackgroundAcceptanceId, PlanningBoundaryId};
use crate::components::planning::output::WorldInputs;
use crate::components::planning::recognition::CharacterizationTemplate;
use crate::components::planning::relationship::Opportunity;
use crate::components::planning::state::PlanningState;
use crate::components::turns::time::timestamp;
use nekos_contracts::state::Unchecked;
use std::collections::BTreeSet;

mod settlement;
pub(super) use settlement::ForegroundDelta;
pub(crate) use settlement::Settlement;

pub struct Recognition<State = RecognitionPending> {
    state: State,
}
pub struct RecognitionPending {
    result: RecognitionResult,
}
pub struct RecognitionChecked {
    origin: PlanningBoundaryId,
    background: Option<BackgroundAcceptanceId>,
    prepared: CheckedRecognition,
}
pub(super) enum CheckedRecognition {
    Relationships {
        opportunities: Vec<Opportunity>,
        observations: Vec<crate::components::planning::relationship::Observation>,
        through: usize,
    },
    Coupling(crate::components::planning::drama::ActivityCoupling),
    TurnTone(crate::components::planning::drama::events::TurnToneVerdict),
    EnvironmentGate(crate::components::planning::drama::events::EnvironmentGateVerdict),
    WishGate(crate::components::planning::drama::events::WishGateVerdict),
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
/// Checked transitions are available only through the owning contract.
/// ```compile_fail
/// use nekos::components::planning::{WorldUpdate, WorldPlanningSession};
/// fn apply(raw: WorldUpdate, planner: &mut WorldPlanningSession) { raw.apply(planner); }
/// ```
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
    relationships: Option<Vec<Opportunity>>,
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
        planner.relationship_pending =
            self.state
                .relationships
                .map(|opportunities| RelationshipPending {
                    origin: planner.boundary,
                    opportunities,
                });
        Ok(())
    }
}

#[derive(Default)]
struct Recognitions {
    relationships: Option<Vec<Opportunity>>,
    persona: Option<PersonaResult>,
    interaction: Option<InteractionResult>,
    events: Option<EventsResult>,
    coupling: Option<crate::components::planning::drama::ActivityCoupling>,
    turn_tone: Option<crate::components::planning::drama::events::TurnToneVerdict>,
    environment_gate: Option<crate::components::planning::drama::events::EnvironmentGateVerdict>,
    wish_gate: Option<crate::components::planning::drama::events::WishGateVerdict>,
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
                || self.turn_tone.is_some()
                || self.environment_gate.is_some()
                || self.wish_gate.is_some()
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
                    pending_requests: interaction.pending_requests,
                    reviews: events.reviews,
                    facts: events.facts,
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
    reviews: Vec<
        crate::components::planning::drama::DirectionReview<
            crate::components::planning::drama::ReviewChecked,
        >,
    >,
    turn_tone: Option<crate::components::planning::drama::events::TurnToneVerdict>,
    environment_gate: Option<crate::components::planning::drama::events::EnvironmentGateVerdict>,
    wish_gate: Option<crate::components::planning::drama::events::WishGateVerdict>,
    wish_seed_trace: Option<crate::components::planning::drama::wish::WishSeedTrace>,
    scene_transition: bool,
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
    Option<crate::components::planning::drama::events::TurnToneVerdict>,
    Option<crate::components::planning::drama::events::EnvironmentGateVerdict>,
    Option<crate::components::planning::drama::events::WishGateVerdict>,
    Option<crate::components::planning::drama::wish::WishSeedTrace>,
    bool,
);
impl<'a> PreparedAdvance<'a> {
    /// Consuming the proof exposes its bound inputs without permitting reassembly.
    pub(in crate::components::planning) fn into_advance_parts(self) -> AdvanceParts<'a> {
        let Self {
            assessment,
            foreground,
            context,
            snapshot,
            reviews,
            turn_tone,
            environment_gate,
            wish_gate,
            wish_seed_trace,
            scene_transition,
        } = self;
        (
            assessment,
            foreground,
            context,
            snapshot,
            reviews,
            turn_tone,
            environment_gate,
            wish_gate,
            wish_seed_trace,
            scene_transition,
        )
    }
}

impl WorldPlanningSession<'_> {
    pub fn background_task(&self) -> Result<PlanningRequest> {
        let request = self.background_request()?;
        Ok(PlanningRequest::new(
            PlanningTask::Background,
            request,
            vec![],
            self.background.history,
        )
        .with_prefix_scope(self.background.prefix_scope.clone()))
    }
    pub fn coupling_task(&self) -> Result<Option<PlanningRequest>> {
        let Some(request) = self.coupling_request()? else {
            return Ok(None);
        };
        let history = self.drama_config()?.intervention().activity_coupling.history;
        Ok(Some(PlanningRequest::new(
            PlanningTask::Coupling,
            request,
            vec![],
            history,
        )))
    }
    pub fn turn_tone_task(&self) -> Result<Option<PlanningRequest>> {
        Ok(self.turn_tone_request()?.map(|request| {
            PlanningRequest::new(
                PlanningTask::TurnTone,
                request,
                vec![],
                self.histories.turn_tone,
            )
        }))
    }
    pub fn environment_gate_task(&self) -> Result<Option<PlanningRequest>> {
        Ok(self.environment_gate_request()?.map(|request| {
            PlanningRequest::new(
                PlanningTask::EnvironmentGate,
                request,
                vec![],
                self.histories.environment_gate,
            )
        }))
    }
    pub fn wish_gate_task(&self) -> Result<Option<PlanningRequest>> {
        Ok(self.wish_gate_request()?.map(|request| {
            PlanningRequest::new(
                PlanningTask::WishGate,
                request,
                vec![],
                self.histories.wish_gate,
            )
        }))
    }
    pub fn characterization_template(&self) -> Result<Option<CharacterizationTemplate>> {
        if !self.drama_enabled() || !self.drama_config()?.characterizations().enabled {
            return Ok(None);
        }
        let candidates = self.characterization_candidates();
        if candidates.is_empty() {
            return Ok(None);
        }
        Ok(Some(CharacterizationTemplate::new(
            self.characterization_snapshot()?,
            candidates.into_iter().cloned().collect(),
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
        let player = &self.context.session.player_character;
        let turn = self.context.next_turn_number();
        let prepared = match value {
            RecognitionResult::Relationships(value) => self.prepare_relationships(value)?,
            RecognitionResult::Coupling(value) => {
                value.validate()?;
                CheckedRecognition::Coupling(value)
            }
            RecognitionResult::TurnTone(value) => {
                crate::components::planning::drama::validate::validate_interaction_targets(
                    &value.interaction_targets,
                    &self.characters,
                    player,
                )?;
                CheckedRecognition::TurnTone(value)
            }
            RecognitionResult::EnvironmentGate(value) => CheckedRecognition::EnvironmentGate(value),
            RecognitionResult::WishGate(value) => {
                let state = state.ok_or_else(|| invalid("missing drama state"))?;
                let dormant_ids: BTreeSet<&str> = state
                    .creative
                    .wishes
                    .iter()
                    .filter(|w| {
                        w.status == crate::components::planning::drama::events::WishStatus::Dormant
                    })
                    .map(|w| w.id.as_str())
                    .collect();
                if value.evaluations().len() != dormant_ids.len()
                    || value
                        .evaluations()
                        .iter()
                        .any(|item| !dormant_ids.contains(item.id.as_str()))
                {
                    return Err(invalid(
                        "wish_gate evaluations must cover every dormant wish exactly once",
                    ));
                }
                CheckedRecognition::WishGate(value)
            }
            RecognitionResult::Persona(value) => {
                let state = state.ok_or_else(|| invalid("missing drama state"))?;
                let committed = self.context.committed_evidence()?;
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
                let committed = self.context.committed_evidence()?;
                let mut characters = self.characters.clone();
                characters.push(player.clone());
                let activities = state.activities.clone().refreshed(
                    &value.activity_turns,
                    &committed,
                    &characters,
                )?;
                for request in &value.pending_requests {
                    request.validate(&self.characters, committed.last().map_or(0, |(n, _)| *n))?;
                }
                CheckedRecognition::Interaction { value, activities }
            }
            RecognitionResult::Events(value) => self.prepare_events(value)?,
        };
        Ok(Recognition {
            state: RecognitionChecked {
                origin: self.boundary,
                background: Some(background.state.identity),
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
        let recent: BTreeSet<_> = self
            .recent_turns_window(self.relationships_opportunity_window)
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
        let through = u64::try_from(self.state.relationships.through)
            .map_err(|_| invalid("relationship observation boundary exceeds turn range"))?;
        let start = self
            .context
            .transcript
            .partition_point(|t| t.turn.turn_sequence <= through);
        let expected: BTreeSet<_> = self.context.transcript[start..]
            .iter()
            .map(|t| t.turn.turn_number())
            .collect::<std::result::Result<_, _>>()
            .map_err(|_| invalid("relationship turn exceeds platform index range"))?;
        let mut realized_turns = BTreeSet::new();
        let mut by_group = std::collections::BTreeMap::<String, Vec<usize>>::new();
        for realized in value.realizations {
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
        let through = expected
            .last()
            .copied()
            .unwrap_or(self.state.relationships.through);
        Ok(CheckedRecognition::Relationships {
            opportunities,
            observations,
            through,
        })
    }
    pub(super) fn prepare_events(&self, value: EventsResult) -> Result<CheckedRecognition> {
        let state = self
            .state
            .drama
            .as_ref()
            .ok_or_else(|| invalid("missing drama state"))?;
        let committed = self.context.committed_evidence()?;
        let turn = self.context.next_turn_number();

        let creative = state.creative.clone();
        let event_designer = self.drama_config()?.event_designer();
        let event_turns = self
            .unobserved()?
            .iter()
            .map(|t| t.turn.turn_number())
            .collect::<std::result::Result<BTreeSet<_>, _>>()?;
        if value
            .facts
            .amendments
            .iter()
            .any(|a| !event_turns.contains(&a.replacement.evidence.turn))
            || value
                .facts
                .hooks
                .iter()
                .flat_map(|h| &h.evidence)
                .any(|c| !event_turns.contains(&c.turn))
        {
            return Err(invalid(
                "hook changes must cite newly committed event turns",
            ));
        }
        if let Some(gag) = &value.facts.new_gag
            && (self.gag_discovery_turn(state)? != Some(gag.evidence.turn)
                || gag.actors.iter().any(|actor| {
                    actor == &self.context.session.player_character
                        || !self.state.background.foreground.contains(actor)
                }))
        {
            return Err(invalid(
                "new_gag needs permission, the latest newly committed turn and foreground NPCs",
            ));
        }
        if let Some(review) = &value.facts.running_gag
            && review
                .evidence
                .iter()
                .any(|c| !event_turns.contains(&c.turn))
        {
            return Err(invalid(
                "running_gag review must cite newly committed event turns",
            ));
        }
        let mut creative = creative.reconciled(
            &value.facts,
            &committed,
            &self.context.current_time,
            turn,
            event_designer.comedy_escalation.hard_max_beats,
            event_designer.environment.cooldown_turns,
            event_designer.environment.dedup_window,
            event_designer.wish.surface_cooldown_turns,
            event_designer.wish.max_unperformed_attempts,
            &event_designer.payoff.backoff_schedule_turns,
        )?;
        // Existing snapshots can have a pending beat even after the feature is disabled.
        // Settle it once, then release the plot slot before the online gates are scheduled.
        if !event_designer.comedy_escalation.enabled
            && let Some(mut gag) = creative.running_gag.take()
        {
            gag.status = crate::components::planning::drama::events::RunningGagStatus::Dropped;
            gag.pending_beat_review = false;
            gag.pending_resolution = false;
            gag.end_reason = Some("escalation_disabled".into());
            creative.ended_running_gags.push(gag);
        }
        let targets = self.setup_targets(state)?;
        if targets.is_empty() && !value.facts.candidates.is_empty() {
            return Err(invalid("no committed setup target for new candidates"));
        }
        if let Some(&target) = targets.first() {
            let cfg = &event_designer.setups;
            let seed = crate::components::planning::drama::projection::sampling_seed(
                self.drama_config()?
                    .intervention()
                    .sampling_seed
                    .as_deref()
                    .unwrap_or(&self.seed_material),
                self.context.session.last_turn_id.as_deref(),
                &format!("setup-turn-{target}"),
            )?;
            creative.add_setup_candidates(
                cfg,
                &value.facts.candidates,
                target,
                &seed,
                turn,
                &self.context.current_time,
            )?;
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
                    .is_some_and(|n| committed.binary_search_by_key(&n, |(t, _)| *t).is_err())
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
            if result.state.origin != self.boundary
                || result
                    .state
                    .background
                    .is_some_and(|id| id != background.state.identity)
            {
                return Err(invalid(
                    "recognition belongs to a different planning boundary or background",
                ));
            }
            let duplicate = match result.state.prepared {
                CheckedRecognition::Relationships {
                    opportunities,
                    observations,
                    through,
                } => {
                    next.relationships
                        .observe(self.relationships, &observations, through)?;
                    batch.relationships.replace(opportunities).is_some()
                }
                CheckedRecognition::Coupling(value) => batch.coupling.replace(value).is_some(),
                CheckedRecognition::TurnTone(value) => batch.turn_tone.replace(value).is_some(),
                CheckedRecognition::EnvironmentGate(value) => {
                    batch.environment_gate.replace(value).is_some()
                }
                CheckedRecognition::WishGate(value) => batch.wish_gate.replace(value).is_some(),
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
        let turn_tone = batch.turn_tone.take();
        let environment_gate = batch.environment_gate.take();
        let wish_gate = batch.wish_gate.take();
        let (mut output, coupling) = batch.output(background.value, self.config.is_some())?;
        if let Some(coupling) = coupling {
            next.drama
                .as_mut()
                .ok_or_else(|| invalid("missing drama state"))?
                .activity_coupling = Some(coupling);
        }
        let mut decision = super::super::drama::RoundDecision::default();
        if let Some(c) = self.config {
            let a = output
                .drama
                .as_mut()
                .ok_or_else(|| invalid("missing independent drama assessment"))?;
            // Recognition ran concurrently against committed facts. Final endpoint
            // membership is enforced locally, never inferred from the other call.
            let seed = self.selection_seed()?;
            let mut state = next
                .drama
                .take()
                .ok_or_else(|| invalid("missing drama state; use :new"))?;
            // A turn begins when the previous one ended; the first turn's start is unknown.
            let transcript = &self.context.transcript;
            let end_time = |turn: usize| {
                let number = u64::try_from(turn).ok()?;
                let i = transcript
                    .binary_search_by_key(&number, |t| t.turn.turn_sequence)
                    .ok()?;
                Some(transcript[i].turn.end_time.clone())
            };
            state
                .activities
                .stamp(&|turn| turn.checked_sub(1).and_then(end_time), &end_time);
            let minutes = (timestamp(&output.background.target_time)?
                - timestamp(&self.drama_start_time)?)
            .as_seconds_f64()
                / 60.0;
            let time_jump = output
                .background
                .advances_time_from(&self.context.current_time)?;
            let player_left_scene = output.background.offscreen_exits.iter().any(|exit| {
                exit.reason
                    == crate::components::planning::background::OffscreenExitReason::PlayerLeft
            });
            let scene_transition =
                player_left_scene || (!next.background.foreground.is_empty() && time_jump);
            let (advanced, round_decision) = PreparedAdvance {
                assessment: a,
                foreground: &output.background.foreground,
                context: crate::components::planning::drama::DramaAdvanceContext {
                    writer_policy: self.policy,
                    checked_motive: self.checked_motive.as_deref(),
                    config: c,
                    committed_foreground: &next.background.foreground,
                    player: &self.context.session.player_character,
                    seed: &seed,
                    turn: self.context.next_turn_number(),
                    at: &output.background.target_time,
                    minutes,
                },
                snapshot: state,
                reviews,
                turn_tone,
                environment_gate,
                wish_gate,
                wish_seed_trace: self.wish_seed_trace.clone(),
                scene_transition,
            }
            .advance()?;
            next.drama = Some(advanced);
            decision = round_decision;
        } else {
            if output.drama.is_some() || !output.appearances.is_empty() {
                return Err(invalid("disabled drama must not return assessments"));
            }
            next.drama = None;
        }
        next.background = background.state.next;
        next.through_time = Some(output.background.target_time.clone());
        next.observed_through_turn_id
            .clone_from(&self.context.session.last_turn_id);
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
                activity_turns: a.activity_turns,
                pending_requests: a.pending_requests,
            }));
            values.push(RecognitionResult::Events(EventsResult {
                facts: a.facts,
                reviews: a.reviews,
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
    pub(crate) fn into_plan(mut self) -> Result<(std::sync::Arc<StoryContext>, PlannedWorld)> {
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
        let payoff_backoff_schedule = self
            .config
            .map(|c| c.event_designer().payoff.backoff_schedule_turns.clone())
            .unwrap_or_default();
        let checked_state =
            crate::components::planning::state::StoredPlanningState::new(self.state).check()?;
        Ok((
            self.context,
            PlannedWorld::new(
                checked_state,
                inputs,
                self.writer_contracts,
                payoff_backoff_schedule,
            ),
        ))
    }
}
