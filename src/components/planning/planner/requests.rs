//! Each function selects typed business inputs before rendering a transport request.
use super::{
    EventsResult, InputConstraintsResult, InteractionResult, PersonaResult, PlanningRequest,
    PlanningTask, Result, StructuredRequest, WorldPlanningSession, invalid,
};
use crate::components::context::HistoryPolicy;
use crate::components::planning::characterization::Candidate;
use crate::components::planning::drama::Facet;
use crate::components::planning::drama::brief::{DirectionBrief, SlimDirectionBrief};
use nekos_inference::types::CallOptions;
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Serialize)]
struct CommonInput<'a, D> {
    drama: D,
    committed_time: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    current_input: Option<&'a str>,
}
#[derive(Serialize)]
struct RecognitionInput<'a, D> {
    #[serde(flatten)]
    common: CommonInput<'a, D>,
    foreground: &'a [String],
}
#[derive(Serialize)]
struct BackgroundInput<'a> {
    contract: &'a str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    directions: Vec<SlimDirectionBrief<'a>>,
    committed_time: &'a str,
    current_input: &'a str,
    background: crate::components::planning::background::BackgroundPlanningView<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    previously_settled_at: Option<&'a str>,
}
#[derive(Serialize)]
struct RecognitionState<'a, C> {
    directions: Vec<DirectionBrief<'a>>,
    creative: C,
}
#[derive(Serialize)]
struct EventHookView<'a> {
    id: &'a str,
    status: crate::components::planning::drama::events::HookStatus,
    created_at: &'a str,
    detail: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    earliest_time: Option<&'a str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    evidence: Vec<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    future_plan_disabled: Option<bool>,
}
#[derive(Serialize)]
struct PendingRunningGagView<'a> {
    id: &'a str,
    premise: &'a str,
    actors: &'a [String],
    prior_beats: &'a [String],
    pending_resolution: bool,
}
#[derive(Serialize)]
struct PendingEnvironmentView<'a> {
    trigger_kind: crate::components::planning::drama::events::EnvironmentTriggerKind,
    condition: &'a str,
}
#[derive(Serialize)]
struct PendingWishView<'a> {
    owner: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    preferred_partner: Option<&'a str>,
    surface_mode: crate::components::planning::drama::events::WishSurfaceMode,
    wish: &'a str,
}
#[derive(Serialize)]
struct EventCreative<'a> {
    hooks: Vec<EventHookView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pending_running_gag: Option<PendingRunningGagView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pending_reactive_beat: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pending_environment_beat: Option<PendingEnvironmentView<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pending_wish_beat: Option<PendingWishView<'a>>,
}
#[derive(Serialize)]
struct PreviousScene<'a> {
    index: usize,
    matter: &'a str,
    participants: &'a [String],
}
#[derive(Serialize)]
struct PreviousScenes<'a> {
    turn: usize,
    scenes: Vec<PreviousScene<'a>>,
    activities: Vec<PreviousScene<'a>>,
}
#[derive(Serialize)]
struct CatalogFacetView<'a> {
    id: &'a str,
    characters: &'a [String],
    description: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    boundary: Option<&'a str>,
}
impl<'a> From<&'a Facet> for CatalogFacetView<'a> {
    fn from(f: &'a Facet) -> Self {
        Self {
            id: &f.id,
            characters: &f.characters,
            description: &f.description,
            boundary: f.boundary.as_deref(),
        }
    }
}
#[derive(Serialize)]
struct PersonaInput {
    metric_window: Vec<u64>,
    appearance_turns: Vec<u64>,
}
#[derive(Serialize)]
struct InteractionInput<'a> {
    activity_turns: Vec<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous_scenes: Option<PreviousScenes<'a>>,
}
#[derive(Serialize)]
struct EventInput<'a> {
    event_turns: Vec<u64>,
    state: RecognitionState<'a, EventCreative<'a>>,
}
#[derive(Serialize)]
struct CharacterizationContext<'a> {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    directions: Vec<SlimDirectionBrief<'a>>,
}
#[derive(Serialize)]
struct CandidateView<'a> {
    id: &'a str,
    actor: &'a str,
    facet_id: &'a str,
    counterpart: &'a str,
    characterization: &'a str,
    prerequisite: &'a str,
}
impl<'a> From<&'a Candidate> for CandidateView<'a> {
    fn from(c: &'a Candidate) -> Self {
        Self {
            id: &c.id,
            actor: &c.actor,
            facet_id: &c.facet_id,
            counterpart: &c.counterpart,
            characterization: &c.characterization,
            prerequisite: &c.prerequisite,
        }
    }
}
#[derive(Serialize)]
struct CharacterizationInput<'a> {
    metric_window: &'a [u64],
    characterization_candidates: Vec<CandidateView<'a>>,
    characterization_context: CharacterizationContext<'a>,
}
#[derive(Serialize)]
struct RelationshipGroupView<'a> {
    id: &'a str,
    actor: &'a str,
    counterpart: &'a str,
    definition: &'a str,
    candidates: Vec<CandidateView<'a>>,
}
#[derive(Serialize)]
struct RelationshipsInput {
    opportunity_turns: Vec<u64>,
    realization_turns: Vec<u64>,
}
#[derive(Serialize)]
struct CouplingInput<'a> {
    current_input: &'a str,
}
#[derive(Serialize)]
struct TurnToneInput<'a> {
    foreground: &'a [String],
    current_time: &'a str,
    current_input: &'a str,
}
#[derive(Serialize)]
struct EnvironmentGateInput<'a> {
    foreground: &'a [String],
    current_time: &'a str,
    current_input: &'a str,
}
#[derive(Serialize)]
struct DormantWishGateView<'a> {
    id: &'a str,
    owner: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    preferred_partner: Option<&'a str>,
    wish: &'a str,
}
#[derive(Serialize)]
struct WishGateInput<'a> {
    foreground: &'a [String],
    current_time: &'a str,
    current_input: &'a str,
    dormant_wishes: Vec<DormantWishGateView<'a>>,
}
#[derive(Serialize)]
struct RecentWishView<'a> {
    owner: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    preferred_partner: Option<&'a str>,
    wish: &'a str,
}
#[derive(Serialize)]
struct WishSeedFacetView<'a> {
    description: &'a str,
}
#[derive(Serialize)]
struct WishSeedTargetView<'a> {
    owner: &'a str,
    facet: WishSeedFacetView<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    preferred_partner: Option<&'a str>,
}
#[derive(Serialize)]
struct WishGenerationInput<'a> {
    current_time: &'a str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    active_hooks: Vec<&'a str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    recent_wishes: Vec<RecentWishView<'a>>,
    target: WishSeedTargetView<'a>,
}
#[derive(Serialize)]
struct SetupHookSummary<'a> {
    detail: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    earliest_time: Option<&'a str>,
}
#[derive(Serialize)]
struct SetupGenerationInput<'a> {
    current_time: &'a str,
    foreground: &'a [String],
    target_turns: &'a [usize],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    active_hooks: Vec<SetupHookSummary<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    scheduled_hooks: Vec<SetupHookSummary<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    proposal_rejections: Vec<crate::components::planning::proposals::ReviewFeedbackView<'a>>,
}
#[derive(Debug, Clone)]
pub struct ReadySetup {
    pub scanned_turn: usize,
    pub scanned_at: String,
    pub hook: Option<crate::components::planning::drama::events::HookCandidate>,
}
impl ReadySetup {
    /// True when setup scanning found no usable hook candidate for `scanned_turn`.
    pub fn is_empty(&self) -> bool {
        self.hook.is_none()
    }
}
pub struct SetupGenerationPlan {
    pub request: PlanningRequest,
    target_turns: Vec<usize>,
    scanned_turn: usize,
    scanned_at: String,
    candidate_count: usize,
    seed: String,
    pub timeout_seconds: u64,
}
impl SetupGenerationPlan {
    pub fn accept_checked(
        &self,
        checked: nekos_inference::types::SchemaValue<nekos_inference::types::SchemaChecked>,
    ) -> Result<ReadySetup> {
        let proposals = checked
            .decode::<crate::components::planning::drama::events::HookProposals>()?
            .check(
                &self.target_turns,
                self.target_turns.iter().copied(),
                self.candidate_count,
            )?;
        let hook = proposals.sample(&self.seed, self.scanned_turn);
        Ok(ReadySetup {
            scanned_turn: self.scanned_turn,
            scanned_at: self.scanned_at.clone(),
            hook,
        })
    }
    pub fn accept(&self, raw: serde_json::Value) -> Result<ReadySetup> {
        self.accept_checked(self.request.request.check_output(raw)?)
    }
}
pub struct WishGenerationPlan {
    pub request: PlanningRequest,
    pub target: crate::components::planning::drama::wish::WishSeedTarget,
    pub seed_trace: crate::components::planning::drama::wish::WishSeedTrace,
    origin_turn: usize,
    pub timeout_seconds: u64,
    wish_id: String,
}

impl WishGenerationPlan {
    pub(crate) fn accept(
        self,
        value: serde_json::Value,
    ) -> Result<crate::components::planning::drama::wish::ReadyWish> {
        use crate::components::planning::drama::{
            events::WishGenerationOutput,
            wish::ReadyWish,
        };
        let generated = self
            .request
            .request
            .check_output(value)?
            .decode::<WishGenerationOutput>()?
            .check()?;
        let wish = generated.into_character_wish(self.wish_id, self.target, self.origin_turn)?;
        Ok(ReadyWish {
            seed_trace: self.seed_trace,
            wish,
        })
    }
}
pub(in crate::components::planning) fn task_uses_characters_in_instructions(
    task: PlanningTask,
) -> bool {
    matches!(
        task,
        PlanningTask::Background
            | PlanningTask::Persona
            | PlanningTask::Interaction
            | PlanningTask::Events
            | PlanningTask::Characterizations
            | PlanningTask::Relationships
            | PlanningTask::InputConstraints
    )
}

pub(crate) fn render_instructions_with_characters(
    base: &str,
    player_character: &str,
    characters: &[String],
) -> Result<String> {
    let mut rendered = crate::components::prompt::render_player_character(base, player_character);
    append_static_json_section(&mut rendered, "固定 NPC 名单（characters）", characters)?;
    Ok(rendered)
}

pub(in crate::components::planning) fn append_candidate_count(
    instructions: &mut String,
    candidate_count: usize,
) {
    use std::fmt::Write as _;
    let _ = write!(
        instructions,
        "\n\n## 候选数量上限（candidate_count）\n{candidate_count}"
    );
}

fn append_static_json_section<T: Serialize + ?Sized>(
    instructions: &mut String,
    heading: &str,
    value: &T,
) -> Result<()> {
    instructions.push_str("\n\n## ");
    instructions.push_str(heading);
    instructions.push('\n');
    instructions.push_str(&serde_json::to_string(value)?);
    Ok(())
}

#[derive(Serialize)]
struct PendingHookView<'a> {
    id: &'a str,
    detail: &'a str,
}
#[derive(Serialize)]
struct InputConstraintsInput<'a> {
    foreground: &'a [String],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pending_hooks: Vec<PendingHookView<'a>>,
    committed_time: &'a str,
    current_input: &'a str,
}
/// The committed evidence and world projections needed after the draw, captured by value.
pub(crate) struct CharacterizationSnapshot {
    instructions: String,
    committed_time: String,
    foreground: Vec<String>,
    metric_window: Vec<u64>,
    history: HistoryPolicy,
    directions: Vec<crate::components::planning::drama::Direction>,
}
impl CharacterizationSnapshot {
    pub(crate) fn request(self, candidates: &[&Candidate]) -> Result<PlanningRequest> {
        let input = RecognitionInput {
            common: CommonInput {
                committed_time: &self.committed_time,
                current_input: None,
                drama: CharacterizationInput {
                    metric_window: &self.metric_window,
                    characterization_candidates: candidates
                        .iter()
                        .map(|c| CandidateView::from(*c))
                        .collect(),
                    characterization_context: CharacterizationContext {
                        directions: self.directions.iter().map(|d| d.slim_projection()).collect(),
                    },
                },
            },
            foreground: &self.foreground,
        };
        Ok(PlanningRequest::new(
            PlanningTask::Characterizations,
            WorldPlanningSession::request_for::<_, super::super::tasks::CharacterizationsResult>(
                PlanningTask::Characterizations,
                &self.instructions,
                &input,
            )?,
            self.metric_window,
            self.history,
        ))
    }
}
impl WorldPlanningSession<'_> {
    fn common<D>(&self, drama: D, include_input: bool) -> CommonInput<'_, D> {
        CommonInput {
            committed_time: &self.context().current_time,
            current_input: include_input.then_some(self.input()),
            drama,
        }
    }
    fn request_for<T: Serialize, O: schemars::JsonSchema>(
        task: PlanningTask,
        instructions: &str,
        input: &T,
    ) -> Result<StructuredRequest> {
        Self::request_with_schema(
            task,
            instructions,
            input,
            serde_json::to_value(schemars::schema_for!(O))?,
        )
    }
    fn request_with_schema<T: Serialize>(
        task: PlanningTask,
        instructions: &str,
        input: &T,
        schema: serde_json::Value,
    ) -> Result<StructuredRequest> {
        Ok(StructuredRequest {
            logical_context: None,
            name: task.label().into(),
            instructions: instructions.into(),
            input: serde_json::to_string(input)?.into(),
            schema,
            options: CallOptions::default(),
        })
    }
    pub(super) fn background_request(&self) -> Result<StructuredRequest> {
        let state = self.state().drama.as_ref().filter(|_| self.drama_enabled());
        let directions = state
            .map(|s| s.directions.iter().map(|d| d.slim_projection()).collect())
            .unwrap_or_default();
        let input = BackgroundInput {
            directions,
            committed_time: &self.context().current_time,
            current_input: self.input(),
            previously_settled_at: self.state().through_time.as_deref(),
            background: self.state().background.planning_view(),
            contract: &self.background.contract,
        };
        Self::request_for::<_, crate::components::planning::background::BackgroundUpdate>(
            PlanningTask::Background,
            &self.instructions[&PlanningTask::Background],
            &input,
        )
    }
    pub fn coupling_request(&self) -> Result<Option<StructuredRequest>> {
        if !self.drama_enabled() {
            return Ok(None);
        }
        let config = self.drama_config()?;
        let gate = &config.intervention().activity_coupling;
        if !gate.enabled {
            return Ok(None);
        }
        let instructions = crate::components::prompt::render_player_character(
            &gate.instructions,
            &self.context().session.player_character,
        );
        let request = Self::request_for::<_, crate::components::planning::drama::ActivityCoupling>(
            PlanningTask::Coupling,
            &instructions,
            &CouplingInput {
                current_input: self.input(),
            },
        )?;
        Ok(Some(request))
    }
    pub fn turn_tone_request(&self) -> Result<Option<StructuredRequest>> {
        if !self.drama_enabled() {
            return Ok(None);
        }
        let designer = self.drama_config()?.event_designer();
        if !designer.facet_comedy.enabled
            && !designer.reactive_comedy.enabled
            && !designer.environment.enabled
            && !designer.wish.enabled
        {
            return Ok(None);
        }
        let creative = &self
            .state()
            .drama
            .as_ref()
            .ok_or_else(|| invalid("missing drama state"))?
            .creative;
        if creative.running_gag.is_some() {
            return Ok(None);
        }
        let request =
            Self::request_for::<_, crate::components::planning::drama::events::TurnToneVerdict>(
                PlanningTask::TurnTone,
                &self.instructions[&PlanningTask::TurnTone],
                &TurnToneInput {
                    current_time: &self.context().current_time,
                    foreground: &self.state().background.foreground,
                    current_input: self.input(),
                },
            )?;
        Ok(Some(request))
    }
    pub fn environment_gate_request(&self) -> Result<Option<StructuredRequest>> {
        if !self.drama_enabled() {
            return Ok(None);
        }
        let config = self.drama_config()?;
        if !config.event_designer().environment.enabled {
            return Ok(None);
        }
        let creative = &self
            .state()
            .drama
            .as_ref()
            .ok_or_else(|| invalid("missing drama state"))?
            .creative;
        if creative.running_gag.is_some() {
            return Ok(None);
        }
        let request = Self::request_for::<
            _,
            crate::components::planning::drama::events::EnvironmentGateVerdict,
        >(
            PlanningTask::EnvironmentGate,
            &self.instructions[&PlanningTask::EnvironmentGate],
            &EnvironmentGateInput {
                current_time: &self.context().current_time,
                foreground: &self.state().background.foreground,
                current_input: self.input(),
            },
        )?;
        Ok(Some(request))
    }
    pub fn wish_gate_request(&self) -> Result<Option<StructuredRequest>> {
        if !self.drama_enabled() {
            return Ok(None);
        }
        let config = self.drama_config()?;
        if !config.event_designer().wish.enabled {
            return Ok(None);
        }
        let creative = &self
            .state()
            .drama
            .as_ref()
            .ok_or_else(|| invalid("missing drama state"))?
            .creative;
        if creative.running_gag.is_some() || creative.wish_cooldown_remaining > 0 {
            return Ok(None);
        }
        let foreground = &self.state().background.foreground;
        let dormant_wishes: Vec<_> = creative
            .wishes
            .iter()
            .filter(|w| w.status == crate::components::planning::drama::events::WishStatus::Dormant)
            .map(|w| DormantWishGateView {
                id: &w.id,
                owner: &w.owner,
                preferred_partner: w.preferred_partner.as_deref(),
                wish: &w.wish,
            })
            .collect();
        if dormant_wishes.is_empty()
            || !dormant_wishes
                .iter()
                .any(|w| foreground.iter().any(|actor| actor == w.owner))
        {
            return Ok(None);
        }
        let request =
            Self::request_for::<_, crate::components::planning::drama::events::WishGateVerdict>(
                PlanningTask::WishGate,
                &self.instructions[&PlanningTask::WishGate],
                &WishGateInput {
                    foreground,
                    current_time: &self.context().current_time,
                    current_input: self.input(),
                    dormant_wishes,
                },
            )?;
        Ok(Some(request))
    }
    pub fn wish_generation_plan(&self) -> Result<Option<WishGenerationPlan>> {
        if !self.drama_enabled() {
            return Ok(None);
        }
        let config = self.drama_config()?;
        let wish_cfg = &config.event_designer().wish;
        if !wish_cfg.enabled {
            return Ok(None);
        }
        let drama = self
            .state()
            .drama
            .as_ref()
            .ok_or_else(|| invalid("missing drama state"))?;
        if !drama.creative.has_wish_capacity(wish_cfg) {
            return Ok(None);
        }
        let turn = self.context().next_turn_number();
        if let Some(last) = drama.creative.last_wish_generation_turn
            && turn.saturating_sub(last) < wish_cfg.generation_cooldown_turns
        {
            return Ok(None);
        }
        let root = config
            .intervention()
            .sampling_seed
            .as_deref()
            .unwrap_or(&self.seed_material);
        let seed = crate::components::planning::drama::projection::sampling_seed(
            root,
            self.context().session.last_turn_id.as_deref(),
            &format!(
                "wish-seed-v1:turn-{turn}:count-{}",
                drama.creative.wishes.len()
            ),
        )?;
        let Some((target, seed_trace)) = crate::components::planning::drama::wish::sample_wish_seed(
            config,
            drama,
            &self.context().session.player_character,
            &seed,
            turn,
        ) else {
            return Ok(None);
        };
        let active_hooks = drama
            .creative
            .hooks
            .iter()
            .filter(|h| h.status.is_open())
            .map(|h| h.proposal.detail.as_str())
            .collect();
        let recent_wishes = drama
            .creative
            .wishes
            .iter()
            .rev()
            .take(wish_cfg.dedup_window)
            .map(|w| RecentWishView {
                owner: &w.owner,
                preferred_partner: w.preferred_partner.as_deref(),
                wish: &w.wish,
            })
            .collect();
        let instructions = crate::components::prompt::render_player_character(
            &wish_cfg.instructions,
            &self.context().session.player_character,
        );
        let schema = crate::components::planning::drama::events::WishGenerationOutput::schema()?;
        let structured = Self::request_with_schema(
            PlanningTask::WishGeneration,
            &instructions,
            &WishGenerationInput {
                current_time: &self.context().current_time,
                active_hooks,
                recent_wishes,
                target: WishSeedTargetView {
                    owner: &target.owner,
                    facet: WishSeedFacetView {
                        description: &target.facet.description,
                    },
                    preferred_partner: target.preferred_partner.as_deref(),
                },
            },
            schema,
        )?;
        let wish_id = format!("wish_{turn}_{}", drama.creative.wishes.len() + 1);
        Ok(Some(WishGenerationPlan {
            request: PlanningRequest::new(
                PlanningTask::WishGeneration,
                structured,
                vec![],
                wish_cfg.history,
            ),
            target,
            seed_trace,
            origin_turn: turn,
            timeout_seconds: wish_cfg.timeout_seconds,
            wish_id,
        }))
    }
    pub fn setup_generation_plan(&self) -> Result<Option<SetupGenerationPlan>> {
        if !self.drama_enabled() {
            return Ok(None);
        }
        let config = self.drama_config()?;
        let setups_cfg = &config.event_designer().setups;
        let drama = self
            .state()
            .drama
            .as_ref()
            .ok_or_else(|| invalid("missing drama state"))?;
        let Some(latest) = self.context().transcript.last() else {
            return Ok(None);
        };
        if !drama
            .creative
            .has_setup_capacity(setups_cfg, &latest.turn.end_time)
        {
            return Ok(None);
        }
        let scanned_turn = latest.turn.turn_number()?;
        if drama
            .creative
            .last_setup_turn
            .is_some_and(|last| scanned_turn <= last)
        {
            return Ok(None);
        }
        let target_turns = vec![scanned_turn];
        let required_turns = vec![latest.turn.turn_sequence];
        let mut active_hooks = Vec::new();
        let mut scheduled_hooks = Vec::new();
        for h in drama.creative.hooks.iter().filter(|h| h.status.is_open()) {
            let summary = SetupHookSummary {
                detail: &h.proposal.detail,
                earliest_time: h.proposal.earliest_time.as_deref(),
            };
            if h.is_time_dormant(&latest.turn.end_time) {
                scheduled_hooks.push(summary);
            } else {
                active_hooks.push(summary);
            }
        }
        let mut instructions = crate::components::prompt::render_player_character(
            &setups_cfg.instructions,
            &self.context().session.player_character,
        );
        append_candidate_count(&mut instructions, setups_cfg.candidate_count);
        let schema = crate::components::planning::drama::events::HookProposals::schema(
            setups_cfg.candidate_count,
        )?;
        let structured = Self::request_with_schema(
            PlanningTask::Setups,
            &instructions,
            &SetupGenerationInput {
                current_time: &latest.turn.end_time,
                foreground: &self.state().background.foreground,
                target_turns: &target_turns,
                active_hooks,
                scheduled_hooks,
                proposal_rejections:
                    crate::components::planning::proposals::scoped_planning_feedback_input(
                        &drama.creative.proposal_rejections,
                        drama,
                        scanned_turn,
                    ),
            },
            schema,
        )?;
        let root = config
            .intervention()
            .sampling_seed
            .as_deref()
            .unwrap_or(&self.seed_material);
        let seed = crate::components::planning::drama::projection::sampling_seed(
            root,
            self.context().session.last_turn_id.as_deref(),
            &format!("setup-prewarm-v1:turn-{scanned_turn}"),
        )?;
        Ok(Some(SetupGenerationPlan {
            request: PlanningRequest::new(
                PlanningTask::Setups,
                structured,
                required_turns,
                setups_cfg.history,
            ),
            target_turns,
            scanned_turn,
            scanned_at: latest.turn.end_time.clone(),
            candidate_count: setups_cfg.candidate_count,
            seed,
            timeout_seconds: setups_cfg.timeout_seconds,
        }))
    }
    pub fn input_constraints_task(&self) -> Result<Option<PlanningRequest>> {
        if !self.drama_enabled() && !self.relationships.enabled {
            return Ok(None);
        }
        let pending_hooks = if self.drama_enabled() {
            self.state()
                .drama
                .as_ref()
                .map(|d| {
                    d.creative
                        .hooks
                        .iter()
                        .filter(|h| {
                            h.status == crate::components::planning::drama::events::HookStatus::Ready
                        })
                        .map(|h| PendingHookView {
                            id: &h.id,
                            detail: &h.proposal.detail,
                        })
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let request = Self::request_for::<_, InputConstraintsResult>(
            PlanningTask::InputConstraints,
            &self.instructions[&PlanningTask::InputConstraints],
            &InputConstraintsInput {
                committed_time: &self.context().current_time,
                foreground: &self.state().background.foreground,
                current_input: self.input(),
                pending_hooks,
            },
        )?;
        Ok(Some(PlanningRequest::new(
            PlanningTask::InputConstraints,
            request,
            vec![],
            self.histories.input_constraints,
        )))
    }
    fn recognition_request<D: Serialize, O: schemars::JsonSchema>(
        &self,
        task: PlanningTask,
        drama: D,
        turns: BTreeSet<u64>,
        history: HistoryPolicy,
        rules: &str,
    ) -> Result<PlanningRequest> {
        self.recognition_request_with_schema(
            task,
            drama,
            turns,
            history,
            rules,
            serde_json::to_value(schemars::schema_for!(O))?,
        )
    }
    fn recognition_request_with_schema<D: Serialize>(
        &self,
        task: PlanningTask,
        drama: D,
        turns: BTreeSet<u64>,
        history: HistoryPolicy,
        rules: &str,
        schema: serde_json::Value,
    ) -> Result<PlanningRequest> {
        let input = RecognitionInput {
            common: self.common(drama, false),
            foreground: &self.state().background.foreground,
        };
        Ok(PlanningRequest::new(
            task,
            Self::request_with_schema(task, rules, &input, schema)?,
            turns.into_iter().collect(),
            history,
        ))
    }
    pub(crate) fn characterization_snapshot(&self) -> Result<CharacterizationSnapshot> {
        let state = self
            .state()
            .drama
            .as_ref()
            .ok_or_else(|| invalid("missing drama state"))?;
        let context = self.context();
        let metric_window = self.recent_turns_window(self.characterizations_metric_window);
        Ok(CharacterizationSnapshot {
            instructions: self.instructions[&PlanningTask::Characterizations].clone(),
            committed_time: context.current_time.clone(),
            foreground: self.state().background.foreground.clone(),
            metric_window,
            history: self.histories.characterizations,
            directions: state.directions.clone(),
        })
    }
    /// Render the offered pool for isolated probes. Runtime narrows a deferred template first.
    pub fn characterization_task(&self) -> Result<Option<PlanningRequest>> {
        if !self.drama_enabled() || !self.drama_config()?.characterizations().enabled {
            return Ok(None);
        }
        self.characterization_snapshot()?
            .request(&self.characterization_candidates())
            .map(Some)
    }
    fn persona_request(
        &self,
        state: &crate::components::planning::drama::DramaState,
        rules: &str,
    ) -> Result<PlanningRequest> {
        let metric_window = self.recent_turns_window(self.persona_metric_window);
        let mut turns: BTreeSet<_> = metric_window.iter().copied().collect();
        let through = u64::try_from(state.appearances_through_turn)
            .map_err(|_| invalid("appearance observation boundary exceeds turn range"))?;
        let transcript = &self.context().transcript;
        let start = transcript.partition_point(|t| t.turn.turn_sequence <= through);
        let appearances: Vec<_> = transcript[start..]
            .iter()
            .map(|t| t.turn.turn_sequence)
            .collect();
        turns.extend(&appearances);
        let catalog: Vec<_> = self
            .drama_config()?
            .facets()
            .iter()
            .map(CatalogFacetView::from)
            .collect();
        let mut instructions = rules.to_owned();
        append_static_json_section(&mut instructions, "侧面目录（catalog）", &catalog)?;
        self.recognition_request::<_, PersonaResult>(
            PlanningTask::Persona,
            PersonaInput {
                metric_window,
                appearance_turns: appearances,
            },
            turns,
            self.histories.persona,
            &instructions,
        )
    }
    fn interaction_request(
        &self,
        state: &crate::components::planning::drama::DramaState,
        rules: &str,
    ) -> Result<PlanningRequest> {
        let through = u64::try_from(state.activities.recognized_through_turn)
            .map_err(|_| invalid("activity observation boundary exceeds turn range"))?;
        let transcript = &self.context().transcript;
        let start = transcript.partition_point(|t| t.turn.turn_sequence <= through);
        let activities: Vec<_> = transcript[start..]
            .iter()
            .map(|t| t.turn.turn_sequence)
            .collect();
        let mut turns: BTreeSet<_> = activities.iter().copied().collect();
        if let Some(last) = self.context().transcript.last() {
            turns.insert(last.turn.turn_sequence);
        }
        self.recognition_request::<_, InteractionResult>(
            PlanningTask::Interaction,
            InteractionInput {
                activity_turns: activities,
                previous_scenes: state.activities.turns.last().map(|t| PreviousScenes {
                    turn: t.turn,
                    activities: t
                        .activities
                        .iter()
                        .enumerate()
                        .map(|(index, a)| PreviousScene {
                            index,
                            matter: &a.matter,
                            participants: &a.participants,
                        })
                        .collect(),
                    scenes: t
                        .scenes
                        .iter()
                        .enumerate()
                        .map(|(index, s)| PreviousScene {
                            index,
                            matter: &s.matter,
                            participants: &s.participants,
                        })
                        .collect(),
                }),
            },
            turns,
            self.histories.interaction,
            rules,
        )
    }
    fn event_request(
        &self,
        state: &crate::components::planning::drama::DramaState,
        rules: &str,
    ) -> Result<PlanningRequest> {
        let event_start = match &self.state().observed_through_turn_id {
            Some(id) => {
                self.context()
                    .transcript
                    .iter()
                    .rposition(|t| &t.turn.id == id)
                    .ok_or_else(|| invalid("event observation boundary outside committed branch"))?
                    + 1
            }
            None => 0,
        };
        let event_turns: Vec<_> = self.context().transcript[event_start..]
            .iter()
            .map(|t| t.turn.turn_sequence)
            .collect();
        let turns: BTreeSet<_> = event_turns.iter().copied().collect();
        let committed_time = self.context().current_time.as_str();
        let hooks = state
            .creative
            .hooks
            .iter()
            .filter(|h| h.status.is_open() && !h.is_time_dormant(committed_time))
            .map(|h| {
                let blocked = state.creative.hook_plan_blocked(&h.id);
                EventHookView {
                    id: &h.id,
                    status: h.status,
                    created_at: &h.created_at,
                    detail: &h.proposal.detail,
                    earliest_time: h.proposal.earliest_time.as_deref(),
                    evidence: h.evidence.iter().map(|c| c.turn).collect(),
                    future_plan_disabled: blocked.then_some(true),
                }
            })
            .collect();
        let pending_gag = state
            .creative
            .running_gag
            .as_ref()
            .filter(|g| g.pending_beat_review);
        let pending_wish = state.creative.selected_wish.as_ref().and_then(|sel| {
            state
                .creative
                .wishes
                .iter()
                .find(|w| w.id == sel.wish_id)
                .map(|w| PendingWishView {
                    owner: &w.owner,
                    preferred_partner: w.preferred_partner.as_deref(),
                    surface_mode: sel.surface_mode,
                    wish: &w.wish,
                })
        });
        let pending_environment = state
            .creative
            .pending_environment_review
            .as_ref()
            .map(|env| PendingEnvironmentView {
                trigger_kind: env.trigger_kind,
                condition: &env.condition,
            });
        let schema = EventsResult::schema()?;
        self.recognition_request_with_schema(
            PlanningTask::Events,
            EventInput {
                event_turns,
                state: RecognitionState {
                    directions: state.directions.iter().map(|d| d.projection()).collect(),
                    creative: EventCreative {
                        hooks,
                        pending_running_gag: pending_gag.map(|g| PendingRunningGagView {
                            id: &g.id,
                            premise: &g.premise,
                            actors: &g.actors,
                            prior_beats: &g.prior_beats,
                            pending_resolution: g.pending_resolution,
                        }),
                        pending_reactive_beat: state
                            .creative
                            .pending_reactive_review
                            .then_some(true),
                        pending_environment_beat: pending_environment,
                        pending_wish_beat: pending_wish,
                    },
                },
            },
            turns,
            self.histories.events,
            rules,
            schema,
        )
    }
    fn relationships_request(&self) -> Result<PlanningRequest> {
        let opportunity_turns = self.recent_turns_window(self.relationships_opportunity_window);
        let through = u64::try_from(self.state().relationships.through)
            .map_err(|_| invalid("relationship observation boundary exceeds turn range"))?;
        let transcript = &self.context().transcript;
        let start = transcript.partition_point(|t| t.turn.turn_sequence <= through);
        let realization_turns: Vec<_> = transcript[start..]
            .iter()
            .map(|t| t.turn.turn_sequence)
            .collect();
        let mut turns: BTreeSet<_> = opportunity_turns.iter().copied().collect();
        turns.extend(&realization_turns);
        let relationship_groups: Vec<_> = self
            .relationships
            .groups
            .iter()
            .map(|group| RelationshipGroupView {
                id: &group.id,
                actor: &group.actor,
                counterpart: &group.counterpart,
                definition: &group.definition,
                candidates: self
                    .relationships
                    .candidates
                    .iter()
                    .filter(|c| c.weight > 0 && group.candidate_ids.contains(&c.id))
                    .map(CandidateView::from)
                    .collect(),
            })
            .collect();
        let mut instructions = self.instructions[&PlanningTask::Relationships].clone();
        append_static_json_section(
            &mut instructions,
            "有向关系动机组（relationship_groups）",
            &relationship_groups,
        )?;
        self.recognition_request::<_, super::super::tasks::RelationshipsResult>(
            PlanningTask::Relationships,
            RelationshipsInput {
                opportunity_turns,
                realization_turns,
            },
            turns,
            self.histories.relationships,
            &instructions,
        )
    }
    /// Each schema and history selection belongs to its own function contract.
    pub fn recognition_tasks(&self) -> Result<Vec<PlanningRequest>> {
        let mut requests = Vec::new();
        if self.relationships.enabled {
            requests.push(self.relationships_request()?);
        }
        if !self.drama_enabled() {
            return Ok(requests);
        }
        let state = self
            .state()
            .drama
            .as_ref()
            .ok_or_else(|| invalid("missing drama state"))?;
        let rules = |task| &self.instructions[&task];
        requests.extend([
            self.persona_request(state, rules(PlanningTask::Persona))?,
            self.interaction_request(state, rules(PlanningTask::Interaction))?,
            self.event_request(state, rules(PlanningTask::Events))?,
        ]);
        Ok(requests)
    }
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;
    use crate::components::context::{StoryContext, TranscriptTurn};
    use crate::components::planning::state::PlanningState;
    use nekos_contracts::persistence::{ArchivedTurn, Session};

    #[test]
    fn characterization_snapshot_renders_the_original_committed_inputs() {
        let config = crate::components::planning::config::file::PlanningConfigFile::load(
            std::path::Path::new("planning.toml"),
        )
        .unwrap()
        .resolve_checked(std::path::Path::new("."))
        .unwrap()
        .unwrap();
        let context = StoryContext {
            session: Session {
                id: "snapshot-session".into(),
                player_character: "嘉祥".into(),
                scene_id: None,
                fork_origin: None,
                last_turn_id: Some("turn-1".into()),
                context_revision: 0,
            },
            current_time: "2026-10-20T12:00:00Z".into(),
            scene_context: "committed scene".into(),
            transcript: vec![TranscriptTurn {
                turn: ArchivedTurn {
                    id: "turn-1".into(),
                    session_id: "snapshot-session".into(),
                    parent_turn_id: None,
                    request_id: "request-1".into(),
                    turn_sequence: 1,
                    user_input: "committed user input".into(),
                    end_time: "2026-10-20T12:00:00Z".into(),
                },
                narrative: "committed narrative".into(),
            }],
        };
        let mut world = PlanningState::default();
        world.background.foreground = vec!["巧克力".into(), "香草".into()];
        let planner = WorldPlanningSession::new(
            crate::components::planning::state::StoredPlanningState::new(world)
                .check()
                .unwrap(),
            &config,
            context.clone(),
            "uncommitted input".into(),
            "seed".into(),
        )
        .unwrap();
        let candidates = planner
            .characterization_candidates()
            .into_iter()
            .take(1)
            .cloned()
            .collect::<Vec<_>>();
        let selected = candidates.iter().collect::<Vec<_>>();
        let snapshot = planner.characterization_snapshot().unwrap();
        drop(planner);
        let mut request = snapshot.request(&selected).unwrap();
        let after: serde_json::Value = serde_json::from_str(&request.request.input.text()).unwrap();
        assert_eq!(request.committed_turns, [1]);
        assert_eq!(after["committed_time"], "2026-10-20T12:00:00Z");
        assert_eq!(after["foreground"], serde_json::json!(["巧克力", "香草"]));
        assert_eq!(after["drama"]["metric_window"], serde_json::json!([1]));
        assert_eq!(
            after["drama"]["characterization_candidates"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert!(after.get("scene").is_none());
        assert!(after.get("committed_turns").is_none());
        assert!(after.get("current_input").is_none());
        assert!(after.get("player_character").is_none());
        assert!(after.get("characters").is_none());
        assert!(
            request
                .request
                .instructions
                .contains("固定 NPC 名单（characters）")
        );
        request.bind(&context, "att-1", "req-1").unwrap();
        let logical = request.request.logical_context.as_ref().unwrap();
        assert_eq!(logical.required_from_entry_id.as_deref(), Some("turn-1"));
        assert_eq!(logical.history.len(), 1);
        assert_eq!(logical.history[0].id, "turn-1");
        assert!(
            logical.fixed[0].parts[0]["text"]
                .as_str()
                .unwrap()
                .contains("committed scene")
        );
    }

    #[test]
    fn recognition_requests_flatten_turn_windows_and_hook_evidence() {
        use crate::components::planning::drama::events::{
            Citation, Hook, HookCandidate, HookStatus,
        };
        let config = crate::components::planning::config::file::PlanningConfigFile::load(
            std::path::Path::new("planning.toml"),
        )
        .unwrap()
        .resolve_checked(std::path::Path::new("."))
        .unwrap()
        .unwrap();
        let context = StoryContext {
            session: Session {
                id: "flatten-session".into(),
                player_character: "嘉祥".into(),
                scene_id: None,
                fork_origin: None,
                last_turn_id: Some("turn-2".into()),
                context_revision: 0,
            },
            current_time: "2026-10-20T12:10:00Z".into(),
            scene_context: "committed scene".into(),
            transcript: (1..=2)
                .map(|turn| TranscriptTurn {
                    turn: ArchivedTurn {
                        id: format!("turn-{turn}"),
                        session_id: "flatten-session".into(),
                        parent_turn_id: None,
                        request_id: format!("request-{turn}"),
                        turn_sequence: turn,
                        user_input: format!("input-{turn}"),
                        end_time: "2026-10-20T12:00:00Z".into(),
                    },
                    narrative: format!("narrative-{turn}"),
                })
                .collect(),
        };
        let mut world = PlanningState::default();
        world.background.foreground = vec!["巧克力".into()];
        let drama = world.drama.get_or_insert_with(Default::default);
        drama.creative.hooks.push(Hook {
            id: "hook-with-evidence".into(),
            proposal: HookCandidate {
                detail: "有证据伏笔".into(),
                existing_evidence: Some(Citation { turn: 1 }),
                earliest_time: None,
            },
            status: HookStatus::Established,
            evidence: vec![Citation { turn: 1 }, Citation { turn: 2 }],
            ready_since: None,
            payoff_backoff_until_turn: None,
            payoff_miss_count: 0,
            created_turn: 1,
            created_at: "2026-10-20T12:00:00Z".into(),
        });
        drama.creative.hooks.push(Hook {
            id: "hook-without-evidence".into(),
            proposal: HookCandidate {
                detail: "无证据伏笔".into(),
                existing_evidence: None,
                earliest_time: None,
            },
            status: HookStatus::Proposed,
            evidence: vec![],
            ready_since: None,
            payoff_backoff_until_turn: None,
            payoff_miss_count: 0,
            created_turn: 2,
            created_at: "2026-10-20T12:05:00Z".into(),
        });
        let planner = WorldPlanningSession::new(
            crate::components::planning::state::StoredPlanningState::new(world)
                .check()
                .unwrap(),
            &config,
            context.clone(),
            "uncommitted input".into(),
            "seed".into(),
        )
        .unwrap();
        let persisted = serde_json::to_value(planner.state()).unwrap();
        assert_eq!(
            persisted["drama"]["creative"]["hooks"][0]["evidence"],
            serde_json::json!([{"turn": 1}, {"turn": 2}])
        );
        for mut task in planner.recognition_tasks().unwrap() {
            let input: serde_json::Value =
                serde_json::from_str(&task.request.input.text()).unwrap();
            assert!(input.get("scene").is_none());
            assert!(input.get("committed_turns").is_none());
            task.bind(&context, "att-1", "req-1").unwrap();
            let logical = task.request.logical_context.as_ref().unwrap();
            assert_eq!(logical.history.len(), 2);
            assert_eq!(logical.required_from_entry_id.as_deref(), Some("turn-1"));
            match task.task {
                PlanningTask::Persona => {
                    assert_eq!(input["drama"]["metric_window"], serde_json::json!([1, 2]));
                    assert_eq!(
                        input["drama"]["appearance_turns"],
                        serde_json::json!([1, 2])
                    );
                }
                PlanningTask::Interaction => {
                    assert_eq!(input["drama"]["activity_turns"], serde_json::json!([1, 2]));
                }
                PlanningTask::Events => {
                    assert_eq!(input["drama"]["event_turns"], serde_json::json!([1, 2]));
                    let hooks = input["drama"]["state"]["creative"]["hooks"]
                        .as_array()
                        .unwrap();
                    assert_eq!(hooks[0]["evidence"], serde_json::json!([1, 2]));
                    assert!(hooks[1].get("evidence").is_none());
                }
                PlanningTask::Relationships => {
                    assert_eq!(
                        input["drama"]["opportunity_turns"],
                        serde_json::json!([1, 2])
                    );
                    assert_eq!(
                        input["drama"]["realization_turns"],
                        serde_json::json!([1, 2])
                    );
                }
                _ => unreachable!(),
            }
        }
    }
}
