//! Typed recognition assembly and semantic checks over a disposable world preview.
use super::{
    EventsResult, InteractionResult, MetricsResult, PersonaResult, PlanningRequest, PlanningTask,
    RecognitionResult, Result, WorldPlanningUpdate, invalid,
};
use crate::components::context::StoryContext;
use crate::components::error::Error as ComponentError;
use crate::components::planning::drama::{DramaAdvanceContext, DramaState, InterventionAssessment};
use crate::components::planning::output::{ReviewView, WorldInputs, WritingView};
use crate::components::planning::recognition::CharacterizationTemplate;
use crate::components::planning::state::PlanningState;
use crate::components::turns::time::timestamp;
use crate::storage::Error as StorageError;
use std::collections::BTreeSet;

use crate::components::planning::identity::{BackgroundAcceptanceId, PlanningBoundaryId};
use crate::contracts::state::Unchecked;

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
enum CheckedRecognition {
    Relationships {
        input: RelationshipInputReady,
        observations: Vec<crate::components::planning::relationship::Observation>,
        through: usize,
    },
    Metrics(MetricsResult),
    Coupling(crate::components::planning::drama::ActivityCoupling),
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
    characterization_seed: Option<String>,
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
        planner.characterization_seed = self.state.characterization_seed;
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
    metrics: Option<MetricsResult>,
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
                    activity_turns: interaction.activity_turns,
                    required_actors: interaction.required_actors,
                    pending_requests: interaction.pending_requests,
                    reviews: events.reviews,
                    facts: events.facts,
                    block_new_reason: events.block_new_reason,
                    metrics: self.metrics.map(|v| v.metrics),
                }),
            },
            self.coupling,
        ))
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
    pub(super) fn recent_turns(&self, task: PlanningTask) -> Vec<u64> {
        self.context
            .transcript
            .iter()
            .skip(
                self.context
                    .transcript
                    .len()
                    .saturating_sub(self.input_windows[&task]),
            )
            .map(|t| t.turn.turn_sequence)
            .collect()
    }
    pub(crate) fn characterization_template(&self) -> Result<Option<CharacterizationTemplate>> {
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
    fn committed_evidence(&self) -> Result<Vec<(usize, &str)>> {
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
                    t.narrative.as_str(),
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
        if background.state.origin != self.boundary {
            return Err(invalid(
                "background belongs to a different planning boundary",
            ));
        }
        let value = result.state.result;
        let state = self.state.drama.as_ref();
        let committed = self.committed_evidence()?;
        let player = &self.context.session.player_character;
        let turn = self.context.transcript.len() + 1;
        let prepared = match value {
            RecognitionResult::Relationships(value) => self.prepare_relationships(value)?,
            RecognitionResult::Coupling(value) => {
                value.validate()?;
                CheckedRecognition::Coupling(value)
            }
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
                    if !committed.iter().any(|(n, _)| *n == citation.turn) {
                        return Err(invalid("active facet evidence needs a committed turn"));
                    }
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
            RecognitionResult::Metrics(value) => self.prepare_metrics(value, player)?,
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
    fn prepare_relationships(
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
            let foreground = &self.state.background.foreground;
            if !foreground.contains(&group.actor)
                || (group.counterpart != self.context.session.player_character
                    && !foreground.contains(&group.counterpart))
            {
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
            .map(|t| usize::try_from(t.turn.turn_sequence))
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
        let committed = self.committed_evidence()?;
        let player = &self.context.session.player_character;
        let turn = self.context.transcript.len() + 1;

        let creative = state.creative.clone();
        let mut characters = self.characters.clone();
        characters.push(player.clone());
        let creative = creative.reconciled(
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
                CheckedRecognition::Metrics(value) => batch.metrics.replace(value).is_some(),
                CheckedRecognition::Coupling(value) => batch.coupling.replace(value).is_some(),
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
        let (mut output, coupling) = batch.output(background.value, self.config.is_some())?;
        if let Some(coupling) = coupling {
            next.drama
                .as_mut()
                .ok_or_else(|| invalid("missing drama state"))?
                .activity_coupling = Some(coupling);
        }
        let (characterization_seed, decision) = self.apply_prepared(
            &mut next,
            &mut output,
            background.state.next,
            AdvanceChecks { reviews },
        )?;
        Ok(WorldUpdate {
            state: UpdateReady {
                origin: self.boundary,
                world: next,
                output,
                characterization_seed,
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
            if let Some(metrics) = a.metrics {
                values.push(RecognitionResult::Metrics(MetricsResult { metrics }));
            }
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
        if self.relationships.enabled
            && (!self.relationship_finalized
                || self.state.relationships.last_advanced_turn != self.context.transcript.len() + 1)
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
        Ok((
            self.context,
            PlannedWorld {
                snapshot: self.state,
                inputs,
            },
        ))
    }
}

/// Tentative planning product with a private world representation.
///
/// ```compile_fail
/// use nekos::components::planning::PlannedWorld;
/// fn mutate(plan: &mut PlannedWorld) {
///     plan.snapshot.drama = None;
/// }
/// ```
#[derive(Debug, Clone)]
pub struct PlannedWorld {
    snapshot: crate::components::planning::state::PlanningState,
    inputs: WorldInputs,
}

impl PlannedWorld {
    pub(in crate::components) fn into_commit(self) -> PlanningCommit {
        PlanningCommit {
            snapshot: self.snapshot,
        }
    }
}

/// The tentative plan owned by review. Only Planning can inspect or mutate its world representation.
pub struct PlanReview {
    plan: Option<PlannedWorld>,
    proposals: crate::components::planning::proposals::ProposalCatalog,
    rejections: Vec<crate::components::planning::proposals::RejectionRecord>,
    previous_rejections: usize,
    turn: usize,
}
impl PlanReview {
    pub fn new(plan: Option<PlannedWorld>, turn: usize) -> Self {
        let drama = plan.as_ref().and_then(|p| p.snapshot.drama.as_ref());
        let proposals = crate::components::planning::proposals::ProposalCatalog::new(
            drama
                .map(|s| crate::components::planning::proposals::catalog(s, turn))
                .unwrap_or_default(),
        );
        let rejections = drama
            .map(|s| s.creative.proposal_rejections.clone())
            .unwrap_or_default();
        let previous_rejections = rejections.len();
        Self {
            plan,
            proposals,
            rejections,
            previous_rejections,
            turn,
        }
    }
    pub fn into_parts(
        mut self,
    ) -> (
        Option<PlannedWorld>,
        Vec<crate::components::planning::proposals::RejectionRecord>,
    ) {
        self.refresh();
        self.rejections.drain(..self.previous_rejections);
        (self.plan, self.rejections)
    }
    pub fn proposals(&self) -> &crate::components::planning::proposals::ProposalCatalog {
        &self.proposals
    }
    pub fn rejections(&self) -> &[crate::components::planning::proposals::RejectionRecord] {
        &self.rejections
    }
    pub fn new_rejections(&self) -> &[crate::components::planning::proposals::RejectionRecord] {
        &self.rejections[self.previous_rejections..]
    }
    pub fn merge_feedback(
        &mut self,
        source: &str,
        rejections: &crate::components::planning::proposals::Rejections<
            crate::components::planning::proposals::RejectionsChecked,
        >,
    ) -> crate::components::error::Result<()> {
        if !rejections.belongs_to(&self.proposals) {
            return Err(crate::components::error::Error::InvalidModelOutput(
                "feedback belongs to a different proposal catalog".into(),
            ));
        }
        rejections.merge_into(&mut self.rejections, source, self.turn);
        Ok(())
    }
    pub fn refresh(&mut self) {
        if let Some(state) = self.plan.as_mut().and_then(|p| p.snapshot.drama.as_mut()) {
            crate::components::planning::proposals::apply(
                state,
                &self.rejections[self.previous_rejections..],
            );
        }
    }
    pub fn inputs(&self) -> Option<&WorldInputs> {
        self.plan.as_ref().map(|p| &p.inputs)
    }
    pub fn writing_view(&self) -> Option<WritingView<'_>> {
        self.plan
            .as_ref()
            .map(|p| p.inputs.writing_view(Some(&p.snapshot), self.turn))
    }
    pub fn repetition_view(&self) -> Option<crate::components::planning::RepetitionView<'_>> {
        self.writing_view()
            .map(|writing| crate::components::planning::RepetitionView {
                writing,
                proposals: &self.proposals,
            })
    }
    pub fn review_view(&self) -> Option<ReviewView<'_>> {
        self.plan
            .as_ref()
            .map(|p| p.snapshot.review_view(self.turn))
    }
}

/// Planning's prepared persistence payload; consumers use its timeline contract and codec.
#[derive(Debug, Clone)]
pub struct PlanningCommit {
    snapshot: crate::components::planning::state::PlanningState,
}
impl PlanningCommit {
    pub fn settled_time(&self) -> Option<&str> {
        self.snapshot.through_time.as_deref()
    }
    pub(crate) fn into_document(
        self,
    ) -> Result<crate::contracts::persistence::Document, crate::contracts::persistence::DocumentError>
    {
        crate::contracts::persistence::Document::encode(
            crate::components::planning::persistence::PLANNING,
            self.snapshot.version,
            &self.snapshot,
        )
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
        (assessment, foreground, context, snapshot, checks.reviews)
    }
}

impl WorldPlanningSession<'_> {
    fn apply_prepared(
        &self,
        world: &mut PlanningState,
        value: &mut WorldPlanningUpdate,
        next: crate::components::planning::background::BackgroundState,
        checks: AdvanceChecks,
    ) -> Result<(Option<String>, super::super::drama::RoundDecision)> {
        let mut decision = super::super::drama::RoundDecision::default();
        let mut characterization_seed = None;
        if let Some(c) = self.config {
            let v = c.intervention();
            let a = value
                .drama
                .as_mut()
                .ok_or_else(|| invalid("missing independent drama assessment"))?;
            // Recognition ran concurrently against committed facts. Final endpoint
            // membership is enforced locally, never inferred from the other call.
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
                    player: &self.context.session.player_character,
                    seed: &seed,
                    turn: self.context.transcript.len() + 1,
                    at: &value.background.target_time,
                    minutes,
                    window_turns: &turns,
                },
                snapshot: state,
                checks,
            }
            .advance()?;
            world.drama = Some(advanced);
            decision = round_decision;
            characterization_seed = Some(seed);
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
        Ok((characterization_seed, decision))
    }
}

struct RelationshipPending {
    origin: PlanningBoundaryId,
    input: RelationshipInputReady,
}

struct RelationshipInputReady {
    opportunities: Vec<crate::components::planning::relationship::Opportunity>,
    block_new_reason: Option<String>,
}

fn ordinary_relationship_group_is_assigned(
    group: &crate::components::planning::relationship::Group,
    selections: &[&crate::components::planning::drama::Selection],
) -> bool {
    selections.iter().any(|selection| {
        selection.actor == group.actor
            && selection.realization.counterpart() == Some(&group.counterpart)
            && selection
                .characterization
                .as_ref()
                .is_some_and(|chosen| group.candidate_ids.contains(&chosen.id))
    })
}

#[cfg(test)]
#[path = "relationship_tests.rs"]
mod relationship_tests;

pub struct WorldPlanningSession<'cfg> {
    state: PlanningState,
    boundary: PlanningBoundaryId,
    characters: Vec<String>,
    input_windows: std::collections::BTreeMap<PlanningTask, usize>,
    pub(super) instructions: crate::components::planning::config::PlanningInstructions,
    config: Option<
        &'cfg crate::components::planning::drama::DramaConfig<
            crate::components::planning::drama::ConfigChecked,
        >,
    >,
    context: StoryContext,
    input: String,
    seed_material: String,
    characterization_seed: Option<String>,
    pub(super) relationships: &'cfg crate::components::planning::relationship::Config,
    relationship_pending: Option<RelationshipPending>,
    relationship_finalized: bool,
    decision: super::super::drama::RoundDecision,
    drama_start_time: String,
    output: Option<WorldPlanningUpdate>,
}
impl<'cfg> WorldPlanningSession<'cfg> {
    pub(in crate::components::planning) fn drama_config(
        &self,
    ) -> Result<
        &crate::components::planning::drama::DramaConfig<
            crate::components::planning::drama::ConfigChecked,
        >,
    > {
        self.config.ok_or_else(|| invalid("drama is disabled"))
    }
    pub(in crate::components::planning) fn boundary_id(&self) -> PlanningBoundaryId {
        self.boundary
    }
    pub fn state(&self) -> &PlanningState {
        &self.state
    }
    pub(super) fn characters(&self) -> &[String] {
        &self.characters
    }
    pub(in crate::components::planning) fn input(&self) -> &str {
        &self.input
    }
    pub(super) fn input_window(&self, task: PlanningTask) -> usize {
        self.input_windows[&task]
    }
    pub(super) fn drama_enabled(&self) -> bool {
        self.config.is_some()
    }
    /// Diagnostic serialization does not expose the mutable state representation to workflow.
    pub(crate) fn draw_diagnostic(&self) -> Result<String> {
        Ok(serde_json::to_string(&self.state.drama)?)
    }
    /// A current-turn policy trace for workflow diagnostics; it never drives scheduling.
    pub fn relationship_diagnostic(&self) -> Result<Option<serde_json::Value>> {
        if !self.relationships.enabled
            || !self.relationship_finalized
            || self.state.relationships.last_advanced_turn != self.context.transcript.len() + 1
        {
            return Ok(None);
        }
        self.state
            .relationships
            .trace
            .as_ref()
            .map(serde_json::to_value)
            .transpose()
            .map_err(Into::into)
    }
    pub fn context(&self) -> &StoryContext {
        &self.context
    }
    pub(crate) fn apply_creative_state(
        &mut self,
        creative: crate::components::planning::creative::CreativeUpdate,
    ) -> crate::Result<()> {
        self.state.drama = Some(creative.into_state(self.boundary)?);
        self.decision = super::super::drama::RoundDecision::default();
        self.boundary = PlanningBoundaryId::new();
        Ok(())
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
        mut state: PlanningState,
        settings: &'cfg crate::components::planning::config::CheckedPlanningConfig,
        context: StoryContext,
        input: String,
        seed_material: String,
    ) -> Result<Self> {
        let planning = settings.planner();
        let config = settings.drama();
        if state.version != 19
            || state
                .through_time
                .as_ref()
                .map(|t| timestamp(t))
                .transpose()?
                .is_some_and(|t| timestamp(&context.current_time).is_ok_and(|now| t > now))
        {
            return Err(ComponentError::IncompatiblePlanningState.into());
        }
        timestamp(&context.current_time)?;
        if config.is_some() && state.drama.is_none() {
            return Err(ComponentError::IncompatiblePlanningState.into());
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
            boundary: PlanningBoundaryId::new(),
            characters: planning.characters.clone(),
            input_windows: planning.input_windows.clone(),
            instructions: planning
                .instructions
                .iter()
                .map(|(task, text)| {
                    (
                        *task,
                        crate::components::prompt::render_player_character(
                            text,
                            &context.session.player_character,
                        ),
                    )
                })
                .collect(),
            config,
            context,
            input,
            seed_material,
            characterization_seed: None,
            relationships: settings.relationships(),
            relationship_pending: None,
            relationship_finalized: false,
            decision: super::super::drama::RoundDecision::default(),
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

    /// Consume checked opportunities once, after ordinary characterization assignment.
    pub fn finalize_relationship_characterization(&mut self) -> Result<()> {
        if !self.relationships.enabled {
            return Ok(());
        }
        let pending = self
            .relationship_pending
            .as_ref()
            .ok_or_else(|| invalid("relationship recognition has not been accepted"))?;
        if pending.origin != self.boundary {
            return Err(invalid(
                "relationship recognition belongs to an obsolete planning boundary",
            ));
        }
        let prohibited = pending.input.block_new_reason.is_some();
        let jumped = self
            .output
            .as_ref()
            .ok_or_else(|| invalid("planning endpoint has not been accepted"))?
            .background
            .advances_time_from(&self.context.current_time)?;
        let ordinary = self.drawn_characterization_selections();
        let opportunities: Vec<_> = pending
            .input
            .opportunities
            .iter()
            .filter(|opportunity| {
                if prohibited || jumped {
                    return false;
                }
                self.relationships.groups.iter().any(|group| {
                    group.id == opportunity.group_id
                        && self.state.background.foreground.contains(&group.actor)
                        && (group.counterpart == self.context.session.player_character
                            || self
                                .state
                                .background
                                .foreground
                                .contains(&group.counterpart))
                        && !ordinary_relationship_group_is_assigned(group, &ordinary)
                })
            })
            .cloned()
            .collect();
        let seed = crate::components::planning::drama::projection::sampling_seed(
            &format!("{}:relationship-characterizations", self.seed_material),
            self.context.session.last_turn_id.as_deref(),
            &self.input,
        )?;
        let mut next = self.state.relationships.clone();
        next.advance(
            self.relationships,
            &self.relationships.candidates,
            &opportunities,
            self.context.transcript.len() + 1,
            &seed,
        )?;
        self.state.relationships = next;
        self.relationship_pending = None;
        self.relationship_finalized = true;
        self.boundary = PlanningBoundaryId::new();
        Ok(())
    }

    pub(crate) fn apply_draw_characterizations(
        &mut self,
        verdicts: crate::components::planning::recognition::DrawVerdicts<
            crate::components::planning::recognition::DrawChecked,
        >,
    ) -> Result<()> {
        if self.relationships.enabled && self.relationship_finalized {
            return Err(invalid(
                "ordinary characterization must precede relationship finalization",
            ));
        }
        if self
            .relationship_pending
            .as_ref()
            .is_some_and(|pending| pending.origin != self.boundary)
        {
            return Err(invalid(
                "relationship recognition belongs to an obsolete planning boundary",
            ));
        }
        let verdicts = verdicts.into_values_for(self.boundary)?.characterizations;
        let config = self.config.ok_or_else(|| invalid("drama is disabled"))?;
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
            .collect();
        let realizations = serde_json::to_value(realizations)?;
        if let Some(trace) = &mut state.last_trace {
            trace["characterizations"] = serde_json::json!(traces);
            if trace.get("realizations").is_some() {
                trace["realizations"] = serde_json::json!(realizations);
            }
        }
        self.boundary = PlanningBoundaryId::new();
        if let Some(pending) = &mut self.relationship_pending {
            pending.origin = self.boundary;
        }
        Ok(())
    }

    pub(super) fn characterization_candidates(
        &self,
    ) -> Vec<&crate::components::planning::characterization::Candidate> {
        let Some(config) = self.config else {
            return vec![];
        };
        config.characterizations().offered(
            &self.state.background.foreground,
            &self.context.session.player_character,
        )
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::context::StoryContext;
    use crate::components::planning::proposals::{ProposalRejection, RejectionScope, Rejections};
    use crate::components::planning::{
        background::BackgroundUpdate, drama::events::*, state::PlanningState,
    };
    use crate::components::turns::PreparedTurn;
    use crate::components::writing::TurnDraft;
    use crate::contracts::persistence::Session;

    const NOW: &str = "2026-10-20T12:00:00Z";

    fn plan(at: &str) -> PlannedWorld {
        PlannedWorld {
            snapshot: PlanningState {
                through_time: Some(at.into()),
                ..PlanningState::default()
            },
            inputs: WorldInputs::from_background(BackgroundUpdate {
                target_time: at.into(),
                foreground: vec!["a".into()],
                updates: vec![],
                visible: vec![],
            })
            .with_timing(NOW, at),
        }
    }

    #[test]
    fn feedback_updates_views_and_commit_without_modifying_original_plan_or_facts() {
        let mut plan = plan(NOW);
        let drama = plan.snapshot.drama.as_mut().unwrap();
        drama.creative.events.push(ActualEvent {
            id: "event".into(),
            source_direction: None,
            actors: vec!["a".into()],
            cause: "established cause".into(),
            matter: "established fact".into(),
            changes: vec![],
            unresolved: vec![],
            player_dependency: None,
            status: EventStatus::Completed,
            evidence: vec![Citation { turn: 1 }],
        });
        drama.creative.hooks.push(Hook {
            id: "hook".into(),
            event_id: "event".into(),
            proposal: HookCandidate {
                detail: "established detail".into(),
                existing_evidence: None,
                future_direction: "future opportunity".into(),
                earliest_time: None,
                required_conditions: vec![],
                invalidating_conditions: vec![],
            },
            status: HookStatus::Ready,
            evidence: vec![Citation { turn: 2 }],
            ready_since: Some(3),
            created_turn: 2,
            reason: "ready".into(),
        });
        drama.creative.selected_payoff = Some(SelectedPayoff {
            hook_id: "hook".into(),
            opening: Opening {
                beginning: "rejected opening".into(),
                new_details: vec![],
                actors: vec!["a".into()],
                selection_actors: vec!["a".into()],
                unresolved: "next".into(),
            },
        });
        let original = plan.snapshot.clone();
        let mut review = PlanReview::new(Some(plan.clone()), 3);
        let mut another_review = PlanReview::new(Some(plan.clone()), 3);
        let checked = Rejections::new(vec![ProposalRejection {
            proposal_ref: "payoff:hook:turn-3".into(),
            scope: RejectionScope::CurrentProposal,
            faulty_premise: "incorrect premise".into(),
            basis: "established evidence".into(),
        }])
        .check(review.proposals(), true)
        .unwrap();
        assert!(another_review.merge_feedback("audit", &checked).is_err());
        assert!(another_review.rejections().is_empty());
        review.merge_feedback("audit", &checked).unwrap();
        review.refresh();
        review.refresh();
        for view in [
            serde_json::to_string(&review.writing_view()).unwrap(),
            serde_json::to_string(&review.review_view()).unwrap(),
        ] {
            assert!(!view.contains("rejected opening"));
        }
        assert_eq!(plan.snapshot, original);
        let (reviewed, records) = review.into_parts();
        assert_eq!(records.len(), 1);
        let document = reviewed.unwrap().into_commit().into_document().unwrap();
        let committed: PlanningState = document.decode(19).unwrap();
        let creative = &committed.drama.unwrap().creative;
        let before = &original.drama.unwrap().creative;
        assert_eq!(creative.events, before.events);
        assert_eq!(creative.hooks, before.hooks);
        assert!(creative.selected_payoff.is_none());
        assert_eq!(creative.proposal_rejections.len(), 1);
    }

    #[test]
    fn turn_completion_checks_timeline_and_preserves_planning_document() {
        let context = StoryContext {
            session: Session {
                id: "session".into(),
                player_character: "player".into(),
                scene_id: None,
                fork_origin: None,
                last_turn_id: None,
                context_revision: 0,
            },
            current_time: NOW.into(),
            scene_context: String::new(),
            transcript: vec![],
        };
        let draft = TurnDraft {
            elapsed_minutes: 2,
            narrative: "a: hello".into(),
            options: vec![],
        };
        for at in ["2026-10-20T11:59:00Z", "invalid"] {
            assert!(PreparedTurn::new(&context, draft.clone(), Some(plan(at))).is_err());
        }
        for (planned, expected_end) in [
            (None, "2026-10-20T12:02:00Z"),
            (Some(plan(NOW)), "2026-10-20T12:02:00Z"),
            (Some(plan("2026-10-20T12:10:00Z")), "2026-10-20T12:12:00Z"),
        ] {
            let original = planned.as_ref().map(|p| p.snapshot.clone());
            let (world, end, result) = PreparedTurn::new(&context, draft.clone(), planned)
                .unwrap()
                .into_parts();
            assert_eq!(end, expected_end);
            assert_eq!(result, draft);
            let decoded = world.map(|p| {
                p.into_document()
                    .unwrap()
                    .decode::<PlanningState>(19)
                    .unwrap()
            });
            assert_eq!(decoded, original);
        }
    }
}
