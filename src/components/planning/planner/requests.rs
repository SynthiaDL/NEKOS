//! Each function selects typed business inputs before rendering a transport request.
use super::{
    EventsResult, InputConstraintsResult, InteractionResult, PersonaResult, PlanningRequest,
    PlanningTask, Result, StructuredRequest, WorldPlanningSession, invalid,
};
use crate::components::context::TranscriptTurn;
use crate::components::planning::characterization::Candidate;
use crate::components::planning::drama::Facet;
use crate::components::planning::drama::brief::{DirectionBrief, SlimDirectionBrief};
use nekos_inference::types::CallOptions;
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Serialize)]
pub(crate) struct CommittedTurn<'a> {
    pub turn: u64,
    user_input: &'a str,
    narrative: &'a str,
}
impl<'a> From<&'a TranscriptTurn> for CommittedTurn<'a> {
    fn from(t: &'a TranscriptTurn) -> Self {
        Self {
            turn: t.turn.turn_sequence,
            user_input: &t.turn.user_input,
            narrative: &t.narrative,
        }
    }
}
#[derive(Serialize)]
struct CommonInput<'a, D> {
    scene: &'a str,
    drama: D,
    committed_turns: Vec<CommittedTurn<'a>>,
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
    contract: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    directions: Vec<SlimDirectionBrief<'a>>,
    committed_time: &'a str,
    current_input: &'a str,
    background: crate::components::planning::background::BackgroundStateView<'a>,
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
    trigger_window: Option<&'a str>,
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
    scene: &'a str,
    committed_turns: Vec<CommittedTurn<'a>>,
    current_input: &'a str,
}
#[derive(Serialize)]
struct ReactiveGateInput<'a> {
    scene: &'a str,
    foreground: &'a [String],
    committed_turns: Vec<CommittedTurn<'a>>,
    current_time: &'a str,
    current_input: &'a str,
}
#[derive(Serialize)]
struct EnvironmentGateInput<'a> {
    scene: &'a str,
    foreground: &'a [String],
    committed_turns: Vec<CommittedTurn<'a>>,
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
    scene: &'a str,
    foreground: &'a [String],
    committed_turns: Vec<CommittedTurn<'a>>,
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
    scene: &'a str,
    current_time: &'a str,
    committed_turns: Vec<CommittedTurn<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    active_hooks: Vec<&'a str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    recent_wishes: Vec<RecentWishView<'a>>,
    target: WishSeedTargetView<'a>,
}
#[derive(Serialize)]
struct SetupActiveHookView<'a> {
    detail: &'a str,
    trigger_window: &'a str,
}
#[derive(Serialize)]
struct SetupGenerationInput<'a> {
    scene: &'a str,
    current_time: &'a str,
    foreground: &'a [String],
    target_turns: &'a [usize],
    committed_turns: Vec<CommittedTurn<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    active_hooks: Vec<SetupActiveHookView<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    proposal_rejections: Vec<crate::components::planning::proposals::ReviewFeedbackView<'a>>,
}
#[derive(Debug, Clone)]
pub struct ReadySetup {
    pub scanned_turn: usize,
    pub scanned_at: String,
    pub hook: Option<crate::components::planning::drama::events::HookCandidate>,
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
        let proposals: crate::components::planning::drama::events::HookProposals =
            checked.decode()?;
        let hook = proposals.sample(
            &self.target_turns,
            self.target_turns.iter().copied(),
            self.candidate_count,
            &self.seed,
            self.scanned_turn,
        )?;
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
            events::{CharacterWish, WishGenerationOutput, WishStatus},
            wish::ReadyWish,
        };
        let generated: WishGenerationOutput = self.request.request.check_output(value)?.decode()?;
        Ok(ReadyWish {
            seed_trace: self.seed_trace,
            wish: CharacterWish {
                id: self.wish_id,
                owner: self.target.owner,
                facet_id: self.target.facet.id,
                preferred_partner: self.target.preferred_partner,
                wish: generated.wish,
                origin_turn: self.origin_turn,
                status: WishStatus::Dormant,
                surfaced_turn: None,
                unperformed_attempts: 0,
                closed_reason: None,
            },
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
    scene: &'a str,
    foreground: &'a [String],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pending_hooks: Vec<PendingHookView<'a>>,
    committed_turns: Vec<CommittedTurn<'a>>,
    committed_time: &'a str,
    current_input: &'a str,
}
/// The committed evidence and world projections needed after the draw, captured by value.
pub(crate) struct CharacterizationSnapshot {
    instructions: String,
    committed_time: String,
    scene: String,
    committed_turns: Vec<CharacterizationTurn>,
    foreground: Vec<String>,
    metric_window: Vec<u64>,
    directions: Vec<crate::components::planning::drama::Direction>,
}
struct CharacterizationTurn {
    turn: u64,
    user_input: String,
    narrative: String,
}
impl CharacterizationSnapshot {
    pub(crate) fn request(self, candidates: &[&Candidate]) -> Result<PlanningRequest> {
        let input = RecognitionInput {
            common: CommonInput {
                committed_time: &self.committed_time,
                scene: &self.scene,
                current_input: None,
                committed_turns: self
                    .committed_turns
                    .iter()
                    .map(|t| CommittedTurn {
                        turn: t.turn,
                        user_input: &t.user_input,
                        narrative: &t.narrative,
                    })
                    .collect(),
                drama: CharacterizationInput {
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
            self.metric_window.clone(),
        ))
    }
}
impl WorldPlanningSession<'_> {
    pub(super) fn recent_committed_turns(&self, limit: usize) -> Vec<CommittedTurn<'_>> {
        crate::components::context::recent_slice(&self.context().transcript, limit)
            .iter()
            .map(CommittedTurn::from)
            .collect()
    }
    fn common<'a, D>(
        &'a self,
        drama: D,
        turns: &BTreeSet<u64>,
        include_input: bool,
    ) -> CommonInput<'a, D> {
        CommonInput {
            committed_time: &self.context().current_time,
            scene: &self.context().scene_context,
            current_input: include_input.then_some(self.input()),
            committed_turns: self
                .context()
                .transcript
                .iter()
                .filter(|t| turns.contains(&t.turn.turn_sequence))
                .map(CommittedTurn::from)
                .collect(),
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
            background: self.state().background.view(),
            contract: "仅写离屏变化与跳时终态，不为前台建条目，不重演跳时中间经过。",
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
                scene: &self.context().scene_context,
                current_input: self.input(),
                committed_turns: self
                    .recent_committed_turns(self.input_window(PlanningTask::Coupling)),
            },
        )?;
        Ok(Some(request))
    }
    pub fn reactive_gate_request(&self) -> Result<Option<StructuredRequest>> {
        if !self.drama_enabled() {
            return Ok(None);
        }
        let config = self.drama_config()?;
        if !config.event_designer().reactive_comedy.enabled {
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
            crate::components::planning::drama::events::ReactiveGateVerdict,
        >(
            PlanningTask::ReactiveGate,
            &self.instructions[&PlanningTask::ReactiveGate],
            &ReactiveGateInput {
                scene: &self.context().scene_context,
                current_time: &self.context().current_time,
                foreground: &self.state().background.foreground,
                current_input: self.input(),
                committed_turns: self
                    .recent_committed_turns(self.input_window(PlanningTask::ReactiveGate)),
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
                scene: &self.context().scene_context,
                committed_turns: self
                    .recent_committed_turns(self.input_window(PlanningTask::EnvironmentGate)),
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
        if dormant_wishes.is_empty() {
            return Ok(None);
        }
        let request =
            Self::request_for::<_, crate::components::planning::drama::events::WishGateVerdict>(
                PlanningTask::WishGate,
                &self.instructions[&PlanningTask::WishGate],
                &WishGateInput {
                    scene: &self.context().scene_context,
                    foreground: &self.state().background.foreground,
                    committed_turns: self
                        .recent_committed_turns(self.input_window(PlanningTask::WishGate)),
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
        let committed_turns_slice = crate::components::context::recent_slice(
            &self.context().transcript,
            wish_cfg.history_window,
        );
        let turn_numbers: Vec<u64> = committed_turns_slice
            .iter()
            .map(|t| t.turn.turn_sequence)
            .collect();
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
        let structured = Self::request_for::<
            _,
            crate::components::planning::drama::events::WishGenerationOutput,
        >(
            PlanningTask::WishGeneration,
            &instructions,
            &WishGenerationInput {
                scene: &self.context().scene_context,
                current_time: &self.context().current_time,
                committed_turns: committed_turns_slice
                    .iter()
                    .map(CommittedTurn::from)
                    .collect(),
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
        )?;
        let wish_id = format!("wish_{turn}_{}", drama.creative.wishes.len() + 1);
        Ok(Some(WishGenerationPlan {
            request: PlanningRequest::new(PlanningTask::WishGeneration, structured, turn_numbers),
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
        if !drama.creative.has_setup_capacity(setups_cfg) {
            return Ok(None);
        }
        let Some(latest) = self.context().transcript.last() else {
            return Ok(None);
        };
        let scanned_turn = latest.turn.turn_number()?;
        if drama
            .creative
            .last_setup_turn
            .is_some_and(|last| scanned_turn <= last)
        {
            return Ok(None);
        }
        let target_turns = vec![scanned_turn];
        let committed_turns_slice = crate::components::context::recent_slice(
            &self.context().transcript,
            setups_cfg.history_window,
        );
        let turn_numbers: Vec<u64> = committed_turns_slice
            .iter()
            .map(|t| t.turn.turn_sequence)
            .collect();
        let active_hooks = drama
            .creative
            .hooks
            .iter()
            .filter(|h| h.status.is_open())
            .map(|h| SetupActiveHookView {
                detail: &h.proposal.detail,
                trigger_window: &h.proposal.trigger_window,
            })
            .collect();
        let mut instructions = crate::components::prompt::render_player_character(
            &setups_cfg.instructions,
            &self.context().session.player_character,
        );
        append_candidate_count(&mut instructions, setups_cfg.candidate_count);
        let schema = crate::components::planning::drama::events::HookProposals::schema(
            &target_turns,
            setups_cfg.candidate_count,
        )?;
        let structured = Self::request_with_schema(
            PlanningTask::Setups,
            &instructions,
            &SetupGenerationInput {
                scene: &self.context().scene_context,
                current_time: &latest.turn.end_time,
                foreground: &self.state().background.foreground,
                target_turns: &target_turns,
                committed_turns: committed_turns_slice
                    .iter()
                    .map(CommittedTurn::from)
                    .collect(),
                active_hooks,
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
            request: PlanningRequest::new(PlanningTask::Setups, structured, turn_numbers),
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
        let turns = self.recent_turns(PlanningTask::InputConstraints);
        let committed_turns = self
            .context()
            .transcript
            .iter()
            .filter(|t| turns.contains(&t.turn.turn_sequence))
            .map(CommittedTurn::from)
            .collect();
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
                scene: &self.context().scene_context,
                committed_time: &self.context().current_time,
                foreground: &self.state().background.foreground,
                committed_turns,
                current_input: self.input(),
                pending_hooks,
            },
        )?;
        Ok(Some(PlanningRequest::new(
            PlanningTask::InputConstraints,
            request,
            turns,
        )))
    }
    fn recognition_request<D: Serialize, O: schemars::JsonSchema>(
        &self,
        task: PlanningTask,
        drama: D,
        turns: BTreeSet<u64>,
        rules: &str,
    ) -> Result<PlanningRequest> {
        self.recognition_request_with_schema(
            task,
            drama,
            turns,
            rules,
            serde_json::to_value(schemars::schema_for!(O))?,
        )
    }
    fn recognition_request_with_schema<D: Serialize>(
        &self,
        task: PlanningTask,
        drama: D,
        turns: BTreeSet<u64>,
        rules: &str,
        schema: serde_json::Value,
    ) -> Result<PlanningRequest> {
        let input = RecognitionInput {
            common: self.common(drama, &turns, false),
            foreground: &self.state().background.foreground,
        };
        Ok(PlanningRequest::new(
            task,
            Self::request_with_schema(task, rules, &input, schema)?,
            turns.into_iter().collect(),
        ))
    }
    pub(crate) fn characterization_snapshot(&self) -> Result<CharacterizationSnapshot> {
        let state = self
            .state()
            .drama
            .as_ref()
            .ok_or_else(|| invalid("missing drama state"))?;
        let context = self.context();
        let recent = crate::components::context::recent_slice(
            &context.transcript,
            self.input_window(PlanningTask::Characterizations),
        );
        Ok(CharacterizationSnapshot {
            instructions: self.instructions[&PlanningTask::Characterizations].clone(),
            committed_time: context.current_time.clone(),
            scene: context.scene_context.clone(),
            committed_turns: recent
                .iter()
                .map(|t| CharacterizationTurn {
                    turn: t.turn.turn_sequence,
                    user_input: t.turn.user_input.clone(),
                    narrative: t.narrative.clone(),
                })
                .collect(),
            foreground: self.state().background.foreground.clone(),
            metric_window: recent
                .iter()
                .map(|entry| entry.turn.turn_sequence)
                .collect(),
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
        let mut turns: BTreeSet<_> = self
            .recent_turns(PlanningTask::Persona)
            .into_iter()
            .collect();
        let appearances: Vec<_> = self
            .context()
            .transcript
            .iter()
            .filter(|t| t.turn.turn_sequence > state.appearances_through_turn as u64)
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
                metric_window: self.recent_turns(PlanningTask::Persona),
                appearance_turns: appearances,
            },
            turns,
            &instructions,
        )
    }
    fn interaction_request(
        &self,
        state: &crate::components::planning::drama::DramaState,
        rules: &str,
    ) -> Result<PlanningRequest> {
        let activities: Vec<_> = self
            .context()
            .transcript
            .iter()
            .filter(|t| t.turn.turn_sequence > state.activities.recognized_through_turn as u64)
            .map(|t| t.turn.turn_sequence)
            .collect();
        let mut turns: BTreeSet<_> = self
            .recent_turns(PlanningTask::Interaction)
            .into_iter()
            .collect();
        turns.extend(&activities);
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
                    .position(|t| &t.turn.id == id)
                    .ok_or_else(|| invalid("event observation boundary outside committed branch"))?
                    + 1
            }
            None => 0,
        };
        let event_turns: Vec<_> = self.context().transcript[event_start..]
            .iter()
            .map(|t| t.turn.turn_sequence)
            .collect();
        let mut turns: BTreeSet<_> = self
            .recent_turns(PlanningTask::Events)
            .into_iter()
            .collect();
        turns.extend(&event_turns);
        let hooks = state
            .creative
            .hooks
            .iter()
            .filter(|h| h.status.is_open())
            .map(|h| {
                let blocked = state.creative.hook_plan_blocked(&h.id);
                EventHookView {
                    id: &h.id,
                    status: h.status,
                    created_at: &h.created_at,
                    detail: &h.proposal.detail,
                    trigger_window: (!blocked).then_some(h.proposal.trigger_window.as_str()),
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
        let schema = EventsResult::schema(
            pending_gag.map(|g| g.id.as_str()),
            state.creative.pending_reactive_review,
            pending_environment.is_some(),
            pending_wish.is_some(),
        )?;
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
            rules,
            schema,
        )
    }
    fn relationships_request(&self) -> Result<PlanningRequest> {
        let opportunity_turns = self.recent_turns(PlanningTask::Relationships);
        let through = u64::try_from(self.state().relationships.through)
            .map_err(|_| invalid("relationship observation boundary exceeds turn range"))?;
        let realization_turns: Vec<_> = self
            .context()
            .transcript
            .iter()
            .filter(|t| t.turn.turn_sequence > through)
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
    use crate::components::context::StoryContext;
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
            world,
            &config,
            context,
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
        let request = snapshot.request(&selected).unwrap();
        let after: serde_json::Value = serde_json::from_str(&request.request.input.text()).unwrap();
        assert_eq!(request.committed_turns, [1]);
        assert_eq!(after["committed_time"], "2026-10-20T12:00:00Z");
        assert_eq!(after["foreground"], serde_json::json!(["巧克力", "香草"]));
        assert_eq!(
            after["drama"]["characterization_candidates"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            after["committed_turns"][0]["narrative"],
            "committed narrative"
        );
        assert!(after.get("current_input").is_none());
        assert!(after.get("player_character").is_none());
        assert!(after.get("characters").is_none());
        assert!(request.request.instructions.contains("固定 NPC 名单（characters）"));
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
                trigger_window: "稍后".into(),
                earliest_time: None,
            },
            status: HookStatus::Established,
            evidence: vec![Citation { turn: 1 }, Citation { turn: 2 }],
            ready_since: None,
            payoff_backoff_until_turn: None,
            created_turn: 1,
            created_at: "2026-10-20T12:00:00Z".into(),
        });
        drama.creative.hooks.push(Hook {
            id: "hook-without-evidence".into(),
            proposal: HookCandidate {
                detail: "无证据伏笔".into(),
                existing_evidence: None,
                trigger_window: "稍后".into(),
                earliest_time: None,
            },
            status: HookStatus::Proposed,
            evidence: vec![],
            ready_since: None,
            payoff_backoff_until_turn: None,
            created_turn: 2,
            created_at: "2026-10-20T12:05:00Z".into(),
        });
        let planner = WorldPlanningSession::new(
            world,
            &config,
            context,
            "uncommitted input".into(),
            "seed".into(),
        )
        .unwrap();
        let persisted = serde_json::to_value(planner.state()).unwrap();
        assert_eq!(
            persisted["drama"]["creative"]["hooks"][0]["evidence"],
            serde_json::json!([{"turn": 1}, {"turn": 2}])
        );
        for task in planner.recognition_tasks().unwrap() {
            let input: serde_json::Value =
                serde_json::from_str(&task.request.input.text()).unwrap();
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
