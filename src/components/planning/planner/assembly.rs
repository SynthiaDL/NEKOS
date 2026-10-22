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
use crate::components::planning::tasks::CharacterizationsResult;
use crate::components::turns::time::timestamp;
use crate::storage::Error as StorageError;
use std::collections::BTreeSet;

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
    world: PlanningState,
    output: WorldPlanningUpdate,
    characterization_seed: Option<String>,
}
impl WorldUpdate<UpdateReady> {
    pub fn apply(self, planner: &mut WorldPlanningSession) -> Result<()> {
        if !Arc::ptr_eq(&self.state.origin, &planner.boundary) {
            return Err(invalid(
                "prepared world belongs to a different planning boundary",
            ));
        }
        planner.state = self.state.world;
        planner.output = Some(self.state.output);
        planner.characterization_seed = self.state.characterization_seed;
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
    pub(crate) fn characterization_template(
        &self,
        task: PlanningRequest,
    ) -> Result<CharacterizationTemplate> {
        Ok(CharacterizationTemplate::new(
            task,
            self.characterization_snapshot()?,
            self.characterization_candidates()
                .into_iter()
                .cloned()
                .collect(),
        ))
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
                let (appearances, through) = state.prepare_appearances(
                    self.drama_config()?,
                    &value.appearances,
                    &committed,
                    player,
                )?;
                CheckedRecognition::Persona {
                    value,
                    protected,
                    appearances,
                    through,
                }
            }
            RecognitionResult::Interaction(value) => {
                let topology = state.topology.clone();
                let mut characters = self.characters.clone();
                characters.push(player.clone());
                let topology =
                    topology.refreshed(&value.topology_turns, &committed, &characters)?;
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
        let mut next = self.state.clone();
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
        let (mut output, coupling) = batch.output(background.value, self.config.is_some())?;
        if let Some(coupling) = coupling {
            next.drama
                .as_mut()
                .ok_or_else(|| invalid("missing drama state"))?
                .activity_coupling = Some(coupling);
        }
        let characterization_seed = self.apply_prepared(
            &mut next,
            &mut output,
            background.state.next,
            AdvanceChecks {
                protected_actors: protected,
                required_actors: required,
                reviews,
            },
        )?;
        Ok(WorldUpdate {
            state: UpdateReady {
                origin: self.boundary.clone(),
                world: next,
                output,
                characterization_seed,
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
    pub(crate) fn into_plan(mut self) -> Result<(StoryContext, PlannedWorld)> {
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
    pub fn review_view(&self) -> Option<ReviewView<'_>> {
        self.plan.as_ref().map(|p| p.snapshot.review_view())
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

/// Assessment acceptance is a one-way transition; only checked values can advance drama.
pub struct Assessment<'a, State = crate::contracts::state::Unchecked> {
    assessment: &'a InterventionAssessment,
    state: State,
}
pub struct AssessmentChecked<'a> {
    context: DramaAdvanceContext<'a>,
    snapshot: DramaState,
    checks: AdvanceChecks,
}
struct AdvanceChecks {
    protected_actors: BTreeSet<String>,
    required_actors: BTreeSet<String>,
    reviews: Vec<
        crate::components::planning::drama::DirectionReview<
            crate::components::planning::drama::ReviewChecked,
        >,
    >,
}
impl<'a> Assessment<'a> {
    pub fn new(assessment: &'a InterventionAssessment) -> Self {
        Self {
            assessment,
            state: crate::contracts::state::Unchecked,
        }
    }
    pub fn check(
        self,
        state: &DramaState,
        ctx: DramaAdvanceContext<'a>,
    ) -> crate::components::error::Result<Assessment<'a, AssessmentChecked<'a>>> {
        let invalid = |message: &str| {
            crate::components::error::Error::InvalidModelOutput(format!(
                "drama designer: {message}"
            ))
        };
        let mut snapshot = state.clone();
        snapshot.expire_single_beat(ctx.turn);
        let state = &snapshot;
        let a = self.assessment;
        let protected_actors = crate::components::planning::drama::validate::validate_persona(
            ctx.config,
            &a.eligibility,
            ctx.player,
            ctx.turn,
        )?;
        let required_actors =
            crate::components::planning::drama::validate::validate_required_actors(
                &a.required_actors,
                ctx.config.characters(),
                ctx.player,
            )?;
        if let Some(metrics) = &a.metrics {
            metrics.validate(ctx.config, ctx.player, ctx.window_turns)?;
        }
        if a.reviews.len() != state.directions().count()
            || state.directions().any(|d| {
                a.reviews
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
        if a.block_new_reason
            .as_ref()
            .is_some_and(|r| r.trim().is_empty())
        {
            return Err(invalid("empty block reason"));
        }
        let reviews = state
            .directions()
            .map(|d| {
                let review = a
                    .reviews
                    .iter()
                    .find(|r| r.episode_id == d.core.id)
                    .expect("checked review coverage");
                crate::components::planning::drama::DirectionReview::new(review.clone())
                    .check(&d.core, ctx.turn)
            })
            .collect::<crate::components::error::Result<_>>()?;
        Ok(Assessment {
            assessment: a,
            state: AssessmentChecked {
                context: ctx,
                snapshot,
                checks: AdvanceChecks {
                    protected_actors,
                    required_actors,
                    reviews,
                },
            },
        })
    }
}

type AssessmentAdvanceParts<'a> = (
    &'a InterventionAssessment,
    DramaAdvanceContext<'a>,
    DramaState,
    BTreeSet<String>,
    BTreeSet<String>,
    Vec<
        crate::components::planning::drama::DirectionReview<
            crate::components::planning::drama::ReviewChecked,
        >,
    >,
);
impl<'a> Assessment<'a, AssessmentChecked<'a>> {
    /// Consuming the proof exposes its bound inputs without permitting reassembly.
    pub(in crate::components::planning) fn into_advance_parts(self) -> AssessmentAdvanceParts<'a> {
        let AssessmentChecked {
            context,
            snapshot,
            checks,
        } = self.state;
        (
            self.assessment,
            context,
            snapshot,
            checks.protected_actors,
            checks.required_actors,
            checks.reviews,
        )
    }
}

impl WorldPlanningSession {
    fn apply_prepared(
        &self,
        world: &mut PlanningState,
        value: &mut WorldPlanningUpdate,
        next: crate::components::planning::background::BackgroundState,
        checks: AdvanceChecks,
    ) -> Result<Option<String>> {
        let mut characterization_seed = None;
        if let Some(c) = self.config.as_ref() {
            let v = c.intervention();
            let a = value
                .drama
                .as_mut()
                .ok_or_else(|| invalid("missing independent drama assessment"))?;
            // Recognition ran concurrently against committed facts. Final endpoint
            // membership is enforced locally, never inferred from the other call.
            let original_eligibility = a.eligibility.clone();
            for e in &mut a.eligibility {
                e.present = value.background.foreground.contains(&e.actor);
                e.available &= e.present;
            }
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
            world.drama = Some(
                Assessment {
                    assessment: a,
                    state: AssessmentChecked {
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
                    },
                }
                .advance()?,
            );
            a.eligibility = original_eligibility;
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
        Ok(characterization_seed)
    }
}

#[derive(Clone)]
pub struct WorldPlanningSession {
    state: PlanningState,
    boundary: std::sync::Arc<()>,
    characters: Vec<String>,
    input_windows: std::collections::BTreeMap<PlanningTask, usize>,
    pub(super) instructions: crate::components::planning::config::PlanningInstructions,
    config: Option<
        crate::components::planning::drama::DramaConfig<
            crate::components::planning::drama::ConfigChecked,
        >,
    >,
    context: StoryContext,
    input: String,
    seed_material: String,
    characterization_seed: Option<String>,
    drama_start_time: String,
    output: Option<WorldPlanningUpdate>,
}
impl WorldPlanningSession {
    pub(super) fn drama_config(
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
    pub(in crate::components::planning) fn boundary_id(&self) -> std::sync::Arc<()> {
        self.boundary.clone()
    }
    pub fn state(&self) -> &PlanningState {
        &self.state
    }
    pub(super) fn characters(&self) -> &[String] {
        &self.characters
    }
    pub(super) fn input(&self) -> &str {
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
    pub fn context(&self) -> &StoryContext {
        &self.context
    }
    pub(crate) fn apply_creative_state(
        &mut self,
        creative: crate::components::planning::creative::CreativeUpdate,
    ) {
        self.state.drama = Some(creative.into_state());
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
        mut state: PlanningState,
        settings: &crate::components::planning::config::CheckedPlanningConfig,
        context: StoryContext,
        input: String,
        seed_material: String,
    ) -> Result<Self> {
        let planning = settings.planner();
        let config = settings.drama().cloned();
        if state.version != 16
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
            boundary: std::sync::Arc::new(()),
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
        verdicts: crate::components::planning::recognition::DrawVerdicts<
            crate::components::planning::recognition::DrawChecked,
        >,
    ) -> Result<()> {
        let verdicts = verdicts.into_values_for(&self.boundary)?.characterizations;
        let config = self
            .config
            .as_ref()
            .ok_or_else(|| invalid("drama is disabled"))?;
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
        self.boundary = std::sync::Arc::new(());
        Ok(())
    }

    pub(super) fn characterization_candidates(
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
        let committed: PlanningState = document.decode(16).unwrap();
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
                    .decode::<PlanningState>(16)
                    .unwrap()
            });
            assert_eq!(decoded, original);
        }
    }
}
