//! Actual events and provisional setups are not creative-direction slots or world facts.
use crate::components::error::Error;
use crate::components::error::Result;
use crate::components::planning::drama::pick;
use crate::components::turns::time::timestamp;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

fn invalid(s: &str) -> Error {
    Error::InvalidModelOutput(format!("drama events: {s}"))
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CreativeTaskConfig {
    pub candidate_count: usize,
    pub recent_events: usize,
    pub history_window: usize,
    pub timeout_seconds: u64,
    pub instructions: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PayoffConfig {
    pub candidate_count: usize,
    pub recent_events: usize,
    pub history_window: usize,
    pub timeout_seconds: u64,
    pub empty_backoff_turns: usize,
    pub ordinary_priority_pressure: f64,
    pub instructions: String,
}
impl PayoffConfig {
    pub(crate) fn validate(&self) -> Result<()> {
        if self.candidate_count == 0 || self.candidate_count > 20 {
            return Err(invalid("payoff.candidate_count must be in 1..=20"));
        }
        if self.recent_events == 0 || self.recent_events > 1000 {
            return Err(invalid("payoff.recent_events must be in 1..=1000"));
        }
        if self.history_window == 0 || self.history_window > 1000 {
            return Err(invalid("payoff.history_window must be in 1..=1000"));
        }
        if self.timeout_seconds == 0 {
            return Err(invalid("payoff.timeout_seconds must be >= 1"));
        }
        if !self.ordinary_priority_pressure.is_finite() || self.ordinary_priority_pressure <= 0.0 {
            return Err(invalid(
                "payoff.ordinary_priority_pressure must be finite and > 0",
            ));
        }
        if self.instructions.trim().is_empty() {
            return Err(invalid("payoff.instructions must not be empty"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ComedyStepConfig {
    pub recent_events: usize,
    pub history_window: usize,
    pub timeout_seconds: u64,
    pub instructions: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FacetComedyConfig {
    pub enabled: bool,
    pub probability: f64,
}
impl FacetComedyConfig {
    pub(crate) fn validate(&self) -> Result<()> {
        if !self.probability.is_finite() || !(0.0..=1.0).contains(&self.probability) {
            return Err(invalid(
                "facet_comedy.probability must be finite and in [0, 1]",
            ));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ReactiveComedyConfig {
    pub enabled: bool,
    pub probability: f64,
    pub candidate_count: usize,
    pub recent_events: usize,
    pub history_window: usize,
    pub timeout_seconds: u64,
    pub instructions: String,
}
impl ReactiveComedyConfig {
    pub(crate) fn validate(&self) -> Result<()> {
        if !self.probability.is_finite() || !(0.0..=1.0).contains(&self.probability) {
            return Err(invalid(
                "reactive_comedy.probability must be finite and in [0, 1]",
            ));
        }
        if self.candidate_count == 0 {
            return Err(invalid("reactive_comedy.candidate_count must be >= 1"));
        }
        if self.timeout_seconds == 0 {
            return Err(invalid("reactive_comedy.timeout_seconds must be >= 1"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ComedyEscalationConfig {
    pub enabled: bool,
    pub soft_beats: usize,
    pub hard_max_beats: usize,
    pub recent_events: usize,
    pub history_window: usize,
    pub timeout_seconds: u64,
    pub instructions: String,
}
impl ComedyEscalationConfig {
    pub(crate) fn validate(&self) -> Result<()> {
        if self.soft_beats < 2 {
            return Err(invalid("comedy_escalation.soft_beats must be >= 2"));
        }
        if self.hard_max_beats < self.soft_beats {
            return Err(invalid(
                "comedy_escalation.hard_max_beats must be >= soft_beats",
            ));
        }
        if self.timeout_seconds == 0 {
            return Err(invalid("comedy_escalation.timeout_seconds must be >= 1"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentConfig {
    pub enabled: bool,
    pub entry_probability: f64,
    pub offbeat_probability: f64,
    pub turn_pressure: f64,
    pub minute_cap: f64,
    pub minutes_per_pressure: f64,
    pub probability_divisor: f64,
    pub cooldown_turns: usize,
    pub dedup_window: usize,
    pub candidate_count: usize,
    pub recent_events: usize,
    pub history_window: usize,
    pub timeout_seconds: u64,
    pub instructions: String,
}
impl EnvironmentConfig {
    pub(crate) fn validate(&self) -> Result<()> {
        if !self.entry_probability.is_finite() || !(0.0..=1.0).contains(&self.entry_probability) {
            return Err(invalid(
                "environment.entry_probability must be finite and in [0, 1]",
            ));
        }
        if !self.offbeat_probability.is_finite() || !(0.0..=1.0).contains(&self.offbeat_probability)
        {
            return Err(invalid(
                "environment.offbeat_probability must be finite and in [0, 1]",
            ));
        }
        if !self.turn_pressure.is_finite() || self.turn_pressure < 0.0 {
            return Err(invalid(
                "environment.turn_pressure must be finite and >= 0.0",
            ));
        }
        if !self.minute_cap.is_finite() || self.minute_cap < 0.0 {
            return Err(invalid("environment.minute_cap must be finite and >= 0.0"));
        }
        if !self.minutes_per_pressure.is_finite() || self.minutes_per_pressure <= 0.0 {
            return Err(invalid(
                "environment.minutes_per_pressure must be finite and > 0.0",
            ));
        }
        if !self.probability_divisor.is_finite() || self.probability_divisor <= 0.0 {
            return Err(invalid(
                "environment.probability_divisor must be finite and > 0.0",
            ));
        }
        if self.dedup_window == 0 {
            return Err(invalid("environment.dedup_window must be >= 1"));
        }
        if self.candidate_count == 0 {
            return Err(invalid("environment.candidate_count must be >= 1"));
        }
        if self.timeout_seconds == 0 {
            return Err(invalid("environment.timeout_seconds must be >= 1"));
        }
        if self.instructions.trim().is_empty() {
            return Err(invalid("environment.instructions must not be empty"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WishConfig {
    pub enabled: bool,
    pub target_pool_size: usize,
    pub max_dormant_wishes: usize,
    pub max_dormant_turns: usize,
    pub max_unperformed_attempts: usize,
    pub generation_cooldown_turns: usize,
    pub surface_cooldown_turns: usize,
    pub dedup_window: usize,
    pub turn_pressure: f64,
    pub minute_cap: f64,
    pub minutes_per_pressure: f64,
    pub probability_divisor: f64,
    pub recent_events: usize,
    pub history_window: usize,
    pub timeout_seconds: u64,
    pub instructions: String,
    pub partner_selection: crate::components::planning::drama::WishPartnerSelectionConfig,
}
impl WishConfig {
    pub(crate) fn validate(&self) -> Result<()> {
        if self.target_pool_size == 0 {
            return Err(invalid("wish.target_pool_size must be >= 1"));
        }
        if self.max_dormant_wishes < self.target_pool_size {
            return Err(invalid(
                "wish.max_dormant_wishes must be >= target_pool_size",
            ));
        }
        if self.max_dormant_turns == 0 {
            return Err(invalid("wish.max_dormant_turns must be >= 1"));
        }
        if self.max_unperformed_attempts == 0 {
            return Err(invalid("wish.max_unperformed_attempts must be >= 1"));
        }
        if self.dedup_window == 0 {
            return Err(invalid("wish.dedup_window must be >= 1"));
        }
        if !self.turn_pressure.is_finite() || self.turn_pressure < 0.0 {
            return Err(invalid("wish.turn_pressure must be finite and >= 0.0"));
        }
        if !self.minute_cap.is_finite() || self.minute_cap < 0.0 {
            return Err(invalid("wish.minute_cap must be finite and >= 0.0"));
        }
        if !self.minutes_per_pressure.is_finite() || self.minutes_per_pressure <= 0.0 {
            return Err(invalid(
                "wish.minutes_per_pressure must be finite and > 0.0",
            ));
        }
        if !self.probability_divisor.is_finite() || self.probability_divisor <= 0.0 {
            return Err(invalid("wish.probability_divisor must be finite and > 0.0"));
        }
        if self.recent_events == 0 || self.recent_events > 1000 {
            return Err(invalid("wish.recent_events must be in 1..=1000"));
        }
        if self.history_window == 0 || self.history_window > 1000 {
            return Err(invalid("wish.history_window must be in 1..=1000"));
        }
        if self.timeout_seconds == 0 {
            return Err(invalid("wish.timeout_seconds must be >= 1"));
        }
        if self.instructions.trim().is_empty() {
            return Err(invalid("wish.instructions must not be empty"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CreativePlanningConfig {
    pub comedy_review_enabled: bool,
    pub facet_comedy: FacetComedyConfig,
    pub comedy: CreativeTaskConfig,
    pub setups: CreativeTaskConfig,
    pub payoff: PayoffConfig,
    pub comedy_review: ComedyStepConfig,
    pub comedy_revision: ComedyStepConfig,
    pub reactive_comedy: ReactiveComedyConfig,
    pub comedy_escalation: ComedyEscalationConfig,
    pub environment: EnvironmentConfig,
    pub wish: WishConfig,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Citation {
    pub turn: usize,
}
impl Citation {
    pub fn validate(&self, committed: &[(usize, &str)]) -> Result<()> {
        if !committed.iter().any(|(n, _)| *n == self.turn) {
            return Err(invalid("evidence needs a committed turn on this branch"));
        }
        Ok(())
    }
}
#[derive(
    strum::VariantArray, Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq,
)]
#[serde(rename_all = "snake_case")]
pub enum EventStatus {
    Active,
    Paused,
    Waiting,
    Completed,
    Interrupted,
    Invalidated,
}
impl EventStatus {
    pub fn is_open(self) -> bool {
        matches!(self, Self::Active | Self::Paused | Self::Waiting)
    }

    pub fn allows_setup_generation(self) -> bool {
        matches!(self, Self::Completed | Self::Interrupted)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ActualEvent {
    pub id: String,
    pub source_direction: Option<String>,
    pub actors: Vec<String>,
    pub cause: String,
    pub matter: String,
    pub changes: Vec<String>,
    /// Concrete unanswered requests, intentions or commitments, not unfinished activity labels.
    /// An active or paused activity may have no outstanding request.
    pub unresolved: Vec<String>,
    pub player_dependency: Option<String>,
    pub status: EventStatus,
    pub evidence: Vec<Citation>,
}
#[derive(
    strum::VariantArray, Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq,
)]
#[serde(rename_all = "snake_case")]
pub enum HookStatus {
    Proposed,
    Established,
    Ready,
    Recovered,
    Invalidated,
}
impl HookStatus {
    pub fn is_open(self) -> bool {
        matches!(self, Self::Proposed | Self::Established | Self::Ready)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HookReview {
    pub id: String,
    pub status: HookStatus,
    pub evidence: Vec<Citation>,
    pub reason: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EventUpdate {
    pub id: String,
    pub status: EventStatus,
    pub changes: Vec<String>,
    pub unresolved: Vec<String>,
    pub player_dependency: Option<String>,
    pub evidence: Vec<Citation>,
}
impl From<ActualEvent> for EventUpdate {
    fn from(e: ActualEvent) -> Self {
        Self {
            id: e.id,
            status: e.status,
            changes: e.changes,
            unresolved: e.unresolved,
            player_dependency: e.player_dependency,
            evidence: e.evidence,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RunningGagReview {
    pub id: String,
    pub performed: bool,
    pub beat_summary: Option<String>,
    pub closed_in_narrative: bool,
    pub evidence: Vec<Citation>,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct FactReview {
    /// Newly created actual events only.
    pub events: Vec<ActualEvent>,
    pub event_updates: Vec<EventUpdate>,
    pub hooks: Vec<HookReview>,
    pub running_gag: Option<RunningGagReview>,
    pub reactive_performed: Option<bool>,
    pub environment_performed: Option<bool>,
    pub wish_performed: Option<bool>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Opening {
    pub beginning: String,
    pub new_details: Vec<String>,
    pub actors: Vec<String>,
    pub selection_actors: Vec<String>,
    pub unresolved: String,
}
impl Opening {
    /// A payoff has no newly drawn facets; selection actors identify its initiators.
    pub(crate) fn validate_payoff(&self, foreground: &[String]) -> bool {
        !self.beginning.trim().is_empty()
            && !self.unresolved.trim().is_empty()
            && !self.actors.is_empty()
            && self.actors.iter().all(|a| foreground.contains(a))
            && self
                .selection_actors
                .iter()
                .all(|a| self.actors.contains(a))
            && crate::components::has_unique_elements(&self.selection_actors)
            && crate::components::has_unique_elements(&self.actors)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Openings {
    pub candidates: Vec<Opening>,
}

impl Openings {
    pub fn schema(max_candidate_count: usize) -> Result<serde_json::Value> {
        let mut schema = serde_json::to_value(schemars::schema_for!(Self))?;
        schema["properties"]["candidates"]["maxItems"] = max_candidate_count.into();
        Ok(schema)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ComedyBeatMode {
    Closing,
    Volley,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(try_from = "ComedyOpeningWire")]
#[schemars(with = "ComedyOpeningWire")]
pub struct ComedyOpening {
    pub mode: ComedyBeatMode,
    pub setup: String,
    pub comic_mechanism: String,
    pub foil_or_ally: Option<String>,
    pub key_line: String,
    pub new_details: Vec<String>,
    pub actors: Vec<String>,
    pub selection_actors: Vec<String>,
    pub unresolved: String,
    pub gag_premise: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "ComedyOpening")]
struct ComedyOpeningWire {
    mode: ComedyBeatMode,
    setup: String,
    comic_mechanism: String,
    foil_or_ally: Option<String>,
    key_line: String,
    new_details: Vec<String>,
    actors: Vec<String>,
    selection_actors: Vec<String>,
    unresolved: String,
    gag_premise: Option<String>,
}

impl TryFrom<ComedyOpeningWire> for ComedyOpening {
    type Error = String;
    fn try_from(w: ComedyOpeningWire) -> std::result::Result<Self, String> {
        if w.setup.trim().is_empty()
            || w.comic_mechanism.trim().is_empty()
            || w.foil_or_ally.as_ref().is_some_and(|s| s.trim().is_empty())
            || w.key_line.trim().is_empty()
            || w.new_details.iter().any(|d| d.trim().is_empty())
            || w.unresolved.trim().is_empty()
            || w.gag_premise.as_ref().is_some_and(|p| p.trim().is_empty())
        {
            return Err("comedy opening fields must not be blank".into());
        }
        Ok(Self {
            mode: w.mode,
            setup: w.setup,
            comic_mechanism: w.comic_mechanism,
            foil_or_ally: w.foil_or_ally,
            key_line: w.key_line,
            new_details: w.new_details,
            actors: w.actors,
            selection_actors: w.selection_actors,
            unresolved: w.unresolved,
            gag_premise: w.gag_premise,
        })
    }
}

impl ComedyOpening {
    fn validate_core(&self, foreground: &[String]) -> bool {
        !self.setup.trim().is_empty()
            && !self.comic_mechanism.trim().is_empty()
            && self
                .foil_or_ally
                .as_ref()
                .is_none_or(|s| !s.trim().is_empty())
            && !self.key_line.trim().is_empty()
            && self.new_details.iter().all(|d| !d.trim().is_empty())
            && !self.unresolved.trim().is_empty()
            && self
                .gag_premise
                .as_ref()
                .is_none_or(|p| !p.trim().is_empty())
            && !self.actors.is_empty()
            && self.actors.iter().all(|a| foreground.contains(a))
            && crate::components::has_unique_elements(&self.actors)
    }

    pub(crate) fn validate(&self, foreground: &[String], required: &[String]) -> bool {
        self.validate_core(foreground)
            && self
                .selection_actors
                .iter()
                .all(|a| self.actors.contains(a) && required.contains(a))
            && required
                .iter()
                .all(|a| self.selection_actors.contains(a) && self.actors.contains(a))
            && crate::components::has_unique_elements(&self.selection_actors)
    }

    pub(crate) fn validate_standalone(&self, foreground: &[String], player: &str) -> bool {
        self.validate_core(foreground)
            && self.selection_actors.is_empty()
            && self.actors.iter().any(|a| a != player)
    }
}

#[derive(
    strum::VariantArray, Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq,
)]
#[serde(rename_all = "snake_case")]
pub enum ReactiveToneCategory {
    Riffable,
    RomanticIntimacy,
    QuietComfort,
    SeriousCoordination,
    RoutineNeutral,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(try_from = "ReactiveGateWire")]
#[schemars(with = "ReactiveGateWire")]
pub struct ReactiveGateVerdict {
    pub should_trigger: bool,
    pub tone_category: ReactiveToneCategory,
    pub hook_summary: Option<String>,
    pub prohibition_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "ReactiveGateVerdict")]
struct ReactiveGateWire {
    should_trigger: bool,
    tone_category: ReactiveToneCategory,
    hook_summary: Option<String>,
    prohibition_reason: Option<String>,
}

impl TryFrom<ReactiveGateWire> for ReactiveGateVerdict {
    type Error = String;
    fn try_from(w: ReactiveGateWire) -> std::result::Result<Self, String> {
        if w.should_trigger != (w.tone_category == ReactiveToneCategory::Riffable) {
            return Err("reactive_gate should_trigger must match tone_category == riffable".into());
        }
        if w.should_trigger {
            if w.hook_summary.as_ref().is_none_or(|s| s.trim().is_empty())
                || w.prohibition_reason.is_some()
            {
                return Err(
                    "reactive_gate trigger requires non-empty hook_summary and null prohibition_reason"
                        .into(),
                );
            }
        } else if w.hook_summary.is_some()
            || w.prohibition_reason
                .as_ref()
                .is_none_or(|s| s.trim().is_empty())
        {
            return Err(
                "reactive_gate silence requires null hook_summary and non-empty prohibition_reason"
                    .into(),
            );
        }
        Ok(Self {
            should_trigger: w.should_trigger,
            tone_category: w.tone_category,
            hook_summary: w.hook_summary,
            prohibition_reason: w.prohibition_reason,
        })
    }
}

impl Serialize for ReactiveGateVerdict {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        ReactiveGateWire {
            should_trigger: self.should_trigger,
            tone_category: self.tone_category,
            hook_summary: self.hook_summary.clone(),
            prohibition_reason: self.prohibition_reason.clone(),
        }
        .serialize(serializer)
    }
}

#[derive(
    strum::VariantArray, Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq,
)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentTriggerKind {
    Entry,
    MidScene,
    None,
}

#[derive(
    strum::VariantArray, Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq,
)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentTier {
    Everyday,
    Offbeat,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(try_from = "EnvironmentGateWire")]
#[schemars(with = "EnvironmentGateWire")]
pub struct EnvironmentGateVerdict {
    pub trigger_kind: EnvironmentTriggerKind,
    pub stage_context: Option<String>,
    pub prohibition_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "EnvironmentGateVerdict")]
struct EnvironmentGateWire {
    trigger_kind: EnvironmentTriggerKind,
    stage_context: Option<String>,
    prohibition_reason: Option<String>,
}

impl TryFrom<EnvironmentGateWire> for EnvironmentGateVerdict {
    type Error = String;
    fn try_from(w: EnvironmentGateWire) -> std::result::Result<Self, String> {
        match w.trigger_kind {
            EnvironmentTriggerKind::None => {
                if w.stage_context.is_some()
                    || w.prohibition_reason
                        .as_ref()
                        .is_none_or(|s| s.trim().is_empty())
                {
                    return Err(
                        "environment_gate none requires null stage_context and non-empty prohibition_reason"
                            .into(),
                    );
                }
            }
            EnvironmentTriggerKind::Entry | EnvironmentTriggerKind::MidScene => {
                if w.stage_context.as_ref().is_none_or(|s| s.trim().is_empty())
                    || w.prohibition_reason.is_some()
                {
                    return Err(
                        "environment_gate trigger requires non-empty stage_context and null prohibition_reason"
                            .into(),
                    );
                }
            }
        }
        Ok(Self {
            trigger_kind: w.trigger_kind,
            stage_context: w.stage_context,
            prohibition_reason: w.prohibition_reason,
        })
    }
}

impl Serialize for EnvironmentGateVerdict {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        EnvironmentGateWire {
            trigger_kind: self.trigger_kind,
            stage_context: self.stage_context.clone(),
            prohibition_reason: self.prohibition_reason.clone(),
        }
        .serialize(serializer)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentCandidate {
    pub condition: String,
    pub sensory_details: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentCandidates {
    pub candidates: Vec<EnvironmentCandidate>,
}

impl EnvironmentCandidates {
    pub fn schema(candidate_count: usize) -> Result<serde_json::Value> {
        let mut schema = serde_json::to_value(schemars::schema_for!(Self))?;
        schema["properties"]["candidates"]["maxItems"] = candidate_count.into();
        if let Some(details) =
            schema["$defs"]["EnvironmentCandidate"]["properties"].get_mut("sensory_details")
        {
            details["minItems"] = 1.into();
            details["maxItems"] = 2.into();
        }
        Ok(schema)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SelectedEnvironmentProposal {
    pub id: String,
    pub trigger_kind: EnvironmentTriggerKind,
    pub departure_tier: EnvironmentTier,
    pub condition: String,
    pub sensory_details: Vec<String>,
    pub source_turn: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PendingEnvironmentReview {
    pub id: String,
    pub trigger_kind: EnvironmentTriggerKind,
    pub departure_tier: EnvironmentTier,
    pub condition: String,
    pub turn: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RealizedEnvironment {
    pub turn: usize,
    pub trigger_kind: EnvironmentTriggerKind,
    pub departure_tier: EnvironmentTier,
    pub condition: String,
}

#[derive(
    strum::VariantArray, Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq,
)]
#[serde(rename_all = "snake_case")]
pub enum WishStatus {
    Dormant,
    Surfaced,
    Realized,
    Expired,
}

#[derive(
    strum::VariantArray, Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq,
)]
#[serde(rename_all = "snake_case")]
pub enum WishSurfaceMode {
    ActNow,
    MentionAhead,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CharacterWish {
    pub id: String,
    pub owner: String,
    pub facet_id: String,
    pub preferred_partner: Option<String>,
    pub wish: String,
    pub why_now: String,
    pub origin_turn: usize,
    pub status: WishStatus,
    pub surfaced_turn: Option<usize>,
    pub unperformed_attempts: usize,
    pub closed_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SelectedWish {
    pub wish_id: String,
    pub surface_mode: WishSurfaceMode,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EligibleWish {
    pub id: String,
    pub surface_mode: WishSurfaceMode,
    pub reason: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(try_from = "WishGateWire")]
#[schemars(with = "WishGateWire")]
pub struct WishGateVerdict {
    pub eligible_wishes: Vec<EligibleWish>,
    pub expired_wish_ids: Vec<String>,
    pub prohibition_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "WishGateVerdict")]
struct WishGateWire {
    eligible_wishes: Vec<EligibleWish>,
    expired_wish_ids: Vec<String>,
    prohibition_reason: Option<String>,
}

impl TryFrom<WishGateWire> for WishGateVerdict {
    type Error = String;
    fn try_from(w: WishGateWire) -> std::result::Result<Self, String> {
        let mut eligible_ids = BTreeSet::new();
        for item in &w.eligible_wishes {
            if item.id.trim().is_empty() || item.reason.trim().is_empty() {
                return Err("wish_gate eligible_wishes entries require non-empty id and reason".into());
            }
            if !eligible_ids.insert(item.id.as_str()) {
                return Err("wish_gate eligible_wishes must have unique ids".into());
            }
        }
        let mut expired_ids = BTreeSet::new();
        for id in &w.expired_wish_ids {
            if id.trim().is_empty() {
                return Err("wish_gate expired_wish_ids must not contain blank ids".into());
            }
            if !expired_ids.insert(id.as_str()) {
                return Err("wish_gate expired_wish_ids must have unique ids".into());
            }
            if eligible_ids.contains(id.as_str()) {
                return Err("wish_gate eligible_wishes and expired_wish_ids must not overlap".into());
            }
        }
        if w.eligible_wishes.is_empty() {
            if w.prohibition_reason
                .as_ref()
                .is_none_or(|s| s.trim().is_empty())
            {
                return Err(
                    "wish_gate without eligible wishes requires non-empty prohibition_reason".into(),
                );
            }
        } else if w.prohibition_reason.is_some() {
            return Err("wish_gate with eligible wishes must have null prohibition_reason".into());
        }
        Ok(Self {
            eligible_wishes: w.eligible_wishes,
            expired_wish_ids: w.expired_wish_ids,
            prohibition_reason: w.prohibition_reason,
        })
    }
}

impl Serialize for WishGateVerdict {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        WishGateWire {
            eligible_wishes: self.eligible_wishes.clone(),
            expired_wish_ids: self.expired_wish_ids.clone(),
            prohibition_reason: self.prohibition_reason.clone(),
        }
        .serialize(serializer)
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(try_from = "WishGenerationOutputWire")]
#[schemars(with = "WishGenerationOutputWire")]
pub struct WishGenerationOutput {
    pub wish: String,
    pub why_now: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "WishGenerationOutput")]
struct WishGenerationOutputWire {
    wish: String,
    why_now: String,
}

impl TryFrom<WishGenerationOutputWire> for WishGenerationOutput {
    type Error = String;
    fn try_from(w: WishGenerationOutputWire) -> std::result::Result<Self, String> {
        let trimmed_wish = w.wish.trim();
        if trimmed_wish.is_empty() || w.why_now.trim().is_empty() {
            return Err("wish_generation requires non-empty wish and why_now".into());
        }
        if trimmed_wish.chars().count() > 55 {
            return Err("wish_generation wish must be at most 55 characters".into());
        }
        Ok(Self {
            wish: trimmed_wish.to_owned(),
            why_now: w.why_now.trim().to_owned(),
        })
    }
}

impl Serialize for WishGenerationOutput {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        WishGenerationOutputWire {
            wish: self.wish.clone(),
            why_now: self.why_now.clone(),
        }
        .serialize(serializer)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ComedyOpenings {
    pub candidates: Vec<ComedyOpening>,
}

impl ComedyOpenings {
    pub fn schema(candidate_count: usize) -> Result<serde_json::Value> {
        let mut schema = serde_json::to_value(schemars::schema_for!(Self))?;
        schema["properties"]["candidates"]["maxItems"] = candidate_count.into();
        Ok(schema)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ComedyReviewIssue {
    pub actor: String,
    pub issue: String,
    pub required_change: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(try_from = "ComedyReviewWire")]
#[schemars(with = "ComedyReviewWire")]
pub struct ComedyReview {
    pub issues: Vec<ComedyReviewIssue>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "ComedyReview")]
struct ComedyReviewWire {
    requires_revision: bool,
    issues: Vec<ComedyReviewIssue>,
}
impl TryFrom<ComedyReviewWire> for ComedyReview {
    type Error = String;
    fn try_from(w: ComedyReviewWire) -> std::result::Result<Self, String> {
        if w.requires_revision == w.issues.is_empty() {
            return Err("opening review verdict contradicts issues".into());
        }
        let review = Self { issues: w.issues };
        review.validate().map_err(|e| e.to_string())?;
        Ok(review)
    }
}

impl ComedyReview {
    pub fn requires_revision(&self) -> bool {
        !self.issues.is_empty()
    }
    fn validate(&self) -> Result<()> {
        if self.issues.iter().any(|i| {
            i.actor.trim().is_empty()
                || i.issue.trim().is_empty()
                || i.required_change.trim().is_empty()
        }) {
            return Err(invalid("opening review needs substantive issues"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HookCandidate {
    pub detail: String,
    pub existing_evidence: Option<Citation>,
    pub future_direction: String,
    pub earliest_time: Option<String>,
    pub required_conditions: Vec<String>,
    pub invalidating_conditions: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EventHooks {
    pub event_id: String,
    pub candidates: Vec<HookCandidate>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HookProposals {
    pub events: Vec<EventHooks>,
}

impl HookProposals {
    /// Bind output IDs and cardinality to the exact setup batch, not recent reference events.
    pub fn schema(event_ids: &[&str], candidate_count: usize) -> Result<serde_json::Value> {
        let mut schema = serde_json::to_value(schemars::schema_for!(Self))?;
        schema["properties"]["events"]["minItems"] = event_ids.len().into();
        schema["properties"]["events"]["maxItems"] = event_ids.len().into();
        if !event_ids.is_empty() {
            schema["$defs"]["EventHooks"]["properties"]["event_id"]["enum"] =
                serde_json::json!(event_ids);
        }
        schema["$defs"]["EventHooks"]["properties"]["candidates"]["maxItems"] =
            candidate_count.into();
        Ok(schema)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Hook {
    pub id: String,
    pub event_id: String,
    pub proposal: HookCandidate,
    pub status: HookStatus,
    pub evidence: Vec<Citation>,
    pub ready_since: Option<usize>,
    pub payoff_backoff_until_turn: Option<usize>,
    pub created_turn: usize,
    pub reason: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SelectedPayoff {
    pub hook_id: String,
    pub opening: Opening,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StandaloneComedyKind {
    Reactive,
    Escalation { gag_id: String },
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(try_from = "SelectedComedyBeatWire")]
pub struct SelectedComedyBeat {
    pub id: String,
    pub kind: StandaloneComedyKind,
    pub opening: ComedyOpening,
}

impl SelectedComedyBeat {
    pub fn is_closing(&self) -> bool {
        self.opening.mode == ComedyBeatMode::Closing
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum SelectedComedyBeatWire {
    Reactive {
        id: String,
        opening: ComedyOpening,
    },
    Escalation {
        id: String,
        gag_id: String,
        opening: ComedyOpening,
    },
}

impl Serialize for SelectedComedyBeat {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let wire = match &self.kind {
            StandaloneComedyKind::Reactive => SelectedComedyBeatWire::Reactive {
                id: self.id.clone(),
                opening: self.opening.clone(),
            },
            StandaloneComedyKind::Escalation { gag_id } => SelectedComedyBeatWire::Escalation {
                id: self.id.clone(),
                gag_id: gag_id.clone(),
                opening: self.opening.clone(),
            },
        };
        wire.serialize(serializer)
    }
}

impl TryFrom<SelectedComedyBeatWire> for SelectedComedyBeat {
    type Error = String;
    fn try_from(w: SelectedComedyBeatWire) -> std::result::Result<Self, String> {
        let (id, kind, opening) = match w {
            SelectedComedyBeatWire::Reactive { id, opening } => {
                (id, StandaloneComedyKind::Reactive, opening)
            }
            SelectedComedyBeatWire::Escalation {
                id,
                gag_id,
                opening,
            } => {
                if gag_id.trim().is_empty() {
                    return Err("selected_comedy_beat escalation requires non-empty gag_id".into());
                }
                (id, StandaloneComedyKind::Escalation { gag_id }, opening)
            }
        };
        if id.trim().is_empty() || !opening.selection_actors.is_empty() {
            return Err("invalid selected_comedy_beat".into());
        }
        Ok(Self { id, kind, opening })
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RunningGagOrigin {
    FacetComedy,
    ReactiveComedy,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RunningGagStatus {
    Proposed,
    Active,
    Resolved,
    Dropped,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(try_from = "RunningGagWire")]
pub struct RunningGag {
    pub id: String,
    pub origin: RunningGagOrigin,
    pub premise: String,
    pub actors: Vec<String>,
    pub current_beat: usize,
    pub prior_beats: Vec<String>,
    pub pending_beat_review: bool,
    pub pending_resolution: bool,
    pub status: RunningGagStatus,
    pub end_reason: Option<String>,
    pub source_turn: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RunningGagWire {
    id: String,
    origin: RunningGagOrigin,
    premise: String,
    actors: Vec<String>,
    current_beat: usize,
    prior_beats: Vec<String>,
    pending_beat_review: bool,
    pending_resolution: bool,
    status: RunningGagStatus,
    end_reason: Option<String>,
    source_turn: usize,
}

impl TryFrom<RunningGagWire> for RunningGag {
    type Error = String;
    fn try_from(w: RunningGagWire) -> std::result::Result<Self, String> {
        if w.id.trim().is_empty()
            || w.premise.trim().is_empty()
            || w.actors.is_empty()
            || !crate::components::has_unique_elements(&w.actors)
            || w.prior_beats.iter().any(|b| b.trim().is_empty())
            || w.prior_beats.len() != w.current_beat
        {
            return Err("invalid running_gag fields or beat history".into());
        }
        match w.status {
            RunningGagStatus::Proposed => {
                if w.current_beat != 0 || !w.pending_beat_review || w.end_reason.is_some() {
                    return Err(
                        "proposed running_gag requires current_beat=0, pending_beat_review=true, end_reason=null"
                            .into(),
                    );
                }
            }
            RunningGagStatus::Active => {
                if w.current_beat == 0 || w.end_reason.is_some() {
                    return Err(
                        "active running_gag requires current_beat>=1 and end_reason=null".into(),
                    );
                }
            }
            RunningGagStatus::Resolved | RunningGagStatus::Dropped => {
                if w.pending_beat_review
                    || w.end_reason.as_ref().is_none_or(|r| r.trim().is_empty())
                {
                    return Err(
                        "ended running_gag requires pending_beat_review=false and non-empty end_reason"
                            .into(),
                    );
                }
            }
        }
        Ok(Self {
            id: w.id,
            origin: w.origin,
            premise: w.premise,
            actors: w.actors,
            current_beat: w.current_beat,
            prior_beats: w.prior_beats,
            pending_beat_review: w.pending_beat_review,
            pending_resolution: w.pending_resolution,
            status: w.status,
            end_reason: w.end_reason,
            source_turn: w.source_turn,
        })
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq, Default)]
#[serde(try_from = "CreativeStateWire")]
pub struct CreativeState {
    pub proposal_rejections: Vec<crate::components::planning::proposals::RejectionRecord>,
    pub events: Vec<ActualEvent>,
    pub hooks: Vec<Hook>,
    pub setup_attempted_event_ids: Vec<String>,
    pub selected_payoff: Option<SelectedPayoff>,
    pub opening_trace: Option<serde_json::Value>,
    pub selected_comedy_beat: Option<SelectedComedyBeat>,
    pub pending_reactive_review: bool,
    pub running_gag: Option<RunningGag>,
    pub ended_running_gags: Vec<RunningGag>,
    pub environment_pressure: f64,
    pub environment_cooldown_remaining: usize,
    pub selected_environment: Option<SelectedEnvironmentProposal>,
    pub pending_environment_review: Option<PendingEnvironmentReview>,
    pub recent_realized_environments: Vec<RealizedEnvironment>,
    pub wishes: Vec<CharacterWish>,
    pub selected_wish: Option<SelectedWish>,
    pub wish_pressure: f64,
    pub wish_cooldown_remaining: usize,
    pub last_wish_generation_turn: Option<usize>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreativeStateWire {
    proposal_rejections: Vec<crate::components::planning::proposals::RejectionRecord>,
    events: Vec<ActualEvent>,
    hooks: Vec<Hook>,
    #[serde(rename = "setup_attempted")]
    setup_attempted_event_ids: Vec<String>,
    selected_payoff: Option<String>,
    payoff_opening: Option<Opening>,
    opening_trace: Option<serde_json::Value>,
    selected_comedy_beat: Option<SelectedComedyBeat>,
    pending_reactive_review: bool,
    running_gag: Option<RunningGag>,
    ended_running_gags: Vec<RunningGag>,
    environment_pressure: f64,
    environment_cooldown_remaining: usize,
    selected_environment: Option<SelectedEnvironmentProposal>,
    pending_environment_review: Option<PendingEnvironmentReview>,
    recent_realized_environments: Vec<RealizedEnvironment>,
    wishes: Vec<CharacterWish>,
    selected_wish: Option<SelectedWish>,
    wish_pressure: f64,
    wish_cooldown_remaining: usize,
    last_wish_generation_turn: Option<usize>,
}
impl TryFrom<CreativeStateWire> for CreativeState {
    type Error = String;
    fn try_from(w: CreativeStateWire) -> std::result::Result<Self, String> {
        let selected_payoff = match (w.selected_payoff, w.payoff_opening) {
            (None, None) => None,
            (Some(hook_id), Some(opening)) => Some(SelectedPayoff { hook_id, opening }),
            _ => return Err("selected payoff requires both hook id and opening".into()),
        };
        if let Some(beat) = &w.selected_comedy_beat
            && (beat.id.trim().is_empty()
                || !beat.opening.selection_actors.is_empty()
                || matches!(&beat.kind, StandaloneComedyKind::Escalation { gag_id } if gag_id.trim().is_empty()))
        {
            return Err("invalid selected_comedy_beat".into());
        }
        if let Some(gag) = &w.running_gag
            && !matches!(
                gag.status,
                RunningGagStatus::Proposed | RunningGagStatus::Active
            )
        {
            return Err("active running_gag cannot have ended status".into());
        }
        if w.ended_running_gags.iter().any(|g| {
            !matches!(
                g.status,
                RunningGagStatus::Resolved | RunningGagStatus::Dropped
            )
        }) {
            return Err("ended_running_gags must have resolved or dropped status".into());
        }
        if !w.environment_pressure.is_finite() || w.environment_pressure < 0.0 {
            return Err("environment_pressure must be finite and non-negative".into());
        }
        if let Some(env) = &w.selected_environment
            && (env.id.trim().is_empty()
                || env.trigger_kind == EnvironmentTriggerKind::None
                || env.condition.trim().is_empty()
                || !(1..=2).contains(&env.sensory_details.len())
                || env.sensory_details.iter().any(|d| d.trim().is_empty())
                || env.source_turn == 0)
        {
            return Err("invalid selected_environment".into());
        }
        if let Some(pending) = &w.pending_environment_review
            && (pending.id.trim().is_empty()
                || pending.trigger_kind == EnvironmentTriggerKind::None
                || pending.condition.trim().is_empty()
                || pending.turn == 0)
        {
            return Err("invalid pending_environment_review".into());
        }
        if w.recent_realized_environments.iter().any(|e| {
            e.turn == 0
                || e.trigger_kind == EnvironmentTriggerKind::None
                || e.condition.trim().is_empty()
        }) {
            return Err("invalid recent_realized_environments entry".into());
        }
        if !w.wish_pressure.is_finite() || w.wish_pressure < 0.0 {
            return Err("wish_pressure must be finite and non-negative".into());
        }
        let mut wish_ids = BTreeSet::new();
        for wish in &w.wishes {
            if wish.id.trim().is_empty()
                || !wish_ids.insert(wish.id.as_str())
                || wish.owner.trim().is_empty()
                || wish.facet_id.trim().is_empty()
                || wish
                    .preferred_partner
                    .as_ref()
                    .is_some_and(|p| p.trim().is_empty())
                || wish.wish.trim().is_empty()
                || wish.why_now.trim().is_empty()
                || wish.origin_turn == 0
            {
                return Err("invalid character wish fields".into());
            }
            match wish.status {
                WishStatus::Dormant => {
                    if wish.surfaced_turn.is_some() || wish.closed_reason.is_some() {
                        return Err("dormant wish cannot have surfaced_turn or closed_reason".into());
                    }
                }
                WishStatus::Surfaced => {
                    if wish.surfaced_turn.is_none() || wish.closed_reason.is_some() {
                        return Err("surfaced wish requires surfaced_turn and null closed_reason".into());
                    }
                }
                WishStatus::Realized => {
                    if wish.surfaced_turn.is_none() {
                        return Err("realized wish requires surfaced_turn".into());
                    }
                }
                WishStatus::Expired => {
                    if wish
                        .closed_reason
                        .as_ref()
                        .is_none_or(|r| r.trim().is_empty())
                    {
                        return Err("expired wish requires non-empty closed_reason".into());
                    }
                }
            }
        }
        match &w.selected_wish {
            Some(selected) => {
                if !w.wishes.iter().any(|wish| {
                    wish.id == selected.wish_id && wish.status == WishStatus::Surfaced
                }) {
                    return Err("selected_wish must reference a surfaced wish".into());
                }
                if w.wishes
                    .iter()
                    .filter(|wish| wish.status == WishStatus::Surfaced)
                    .count()
                    != 1
                {
                    return Err("exactly one wish may be surfaced when selected_wish is set".into());
                }
            }
            None => {
                if w.wishes
                    .iter()
                    .any(|wish| wish.status == WishStatus::Surfaced)
                {
                    return Err("surfaced wish requires selected_wish".into());
                }
            }
        }
        Ok(Self {
            proposal_rejections: w.proposal_rejections,
            events: w.events,
            hooks: w.hooks,
            setup_attempted_event_ids: w.setup_attempted_event_ids,
            selected_payoff,
            opening_trace: w.opening_trace,
            selected_comedy_beat: w.selected_comedy_beat,
            pending_reactive_review: w.pending_reactive_review,
            running_gag: w.running_gag,
            ended_running_gags: w.ended_running_gags,
            environment_pressure: w.environment_pressure,
            environment_cooldown_remaining: w.environment_cooldown_remaining,
            selected_environment: w.selected_environment,
            pending_environment_review: w.pending_environment_review,
            recent_realized_environments: w.recent_realized_environments,
            wishes: w.wishes,
            selected_wish: w.selected_wish,
            wish_pressure: w.wish_pressure,
            wish_cooldown_remaining: w.wish_cooldown_remaining,
            last_wish_generation_turn: w.last_wish_generation_turn,
        })
    }
}

impl CreativeState {
    pub(crate) fn has_wish_capacity(&self, config: &WishConfig) -> bool {
        let dormant = self
            .wishes
            .iter()
            .filter(|wish| wish.status == WishStatus::Dormant)
            .count();
        let reserved = usize::from(self.selected_wish.is_some());
        dormant < config.target_pool_size && dormant + reserved < config.max_dormant_wishes
    }

    pub fn reconcile(
        &mut self,
        review: &FactReview,
        committed: &[(usize, &str)],
        characters: &[String],
        at: &str,
        turn: usize,
    ) -> Result<()> {
        self.reconcile_with(review, committed, characters, at, turn, 5, 2, 8)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn reconcile_with(
        &mut self,
        review: &FactReview,
        committed: &[(usize, &str)],
        characters: &[String],
        at: &str,
        turn: usize,
        hard_max_beats: usize,
        environment_cooldown_turns: usize,
        environment_dedup_window: usize,
    ) -> Result<()> {
        *self = self.clone().reconciled(
            review,
            committed,
            characters,
            at,
            turn,
            hard_max_beats,
            environment_cooldown_turns,
            environment_dedup_window,
            2,
            2,
        )?;
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn reconciled(
        mut self,
        review: &FactReview,
        committed: &[(usize, &str)],
        characters: &[String],
        at: &str,
        turn: usize,
        hard_max_beats: usize,
        environment_cooldown_turns: usize,
        environment_dedup_window: usize,
        wish_surface_cooldown_turns: usize,
        wish_max_unperformed_attempts: usize,
    ) -> Result<Self> {
        self.update_event_ledger(review, committed, characters)?;
        self.update_hooks(review, committed, at, turn)?;
        self.update_comedy_state(review, committed, hard_max_beats)?;
        self.update_environment_state(
            review,
            environment_cooldown_turns,
            environment_dedup_window,
        )?;
        self.update_wish_state(
            review,
            wish_surface_cooldown_turns,
            wish_max_unperformed_attempts,
        )?;
        self.clear_turn_selection();
        Ok(self)
    }
    fn update_event_ledger(
        &mut self,
        review: &FactReview,
        committed: &[(usize, &str)],
        characters: &[String],
    ) -> Result<()> {
        let ids: BTreeSet<_> = review
            .events
            .iter()
            .map(|e| &e.id)
            .chain(review.event_updates.iter().map(|e| &e.id))
            .collect();
        if ids.len() != review.events.len() + review.event_updates.len() {
            return Err(invalid("duplicate actual event creation/update"));
        }
        for e in &review.events {
            if e.id.trim().is_empty()
                || e.cause.trim().is_empty()
                || e.matter.trim().is_empty()
                || e.evidence.is_empty()
                || e.actors.is_empty()
                || !crate::components::has_unique_elements(&e.actors)
                || e.actors.iter().any(|a| !characters.contains(a))
                || (e.status == EventStatus::Waiting && e.unresolved.is_empty())
                || (e.status == EventStatus::Waiting
                    && e.player_dependency
                        .as_ref()
                        .is_none_or(|s| s.trim().is_empty()))
            {
                return Err(invalid(
                    "actual event needs actors, cause, concrete matter and evidence; waiting needs a concrete player dependency",
                ));
            }
            if !e.status.is_open() && e.player_dependency.is_some() {
                return Err(invalid("closed actual event cannot have player_dependency"));
            }
            for cite in &e.evidence {
                cite.validate(committed)?;
            }
            if self.events.iter().any(|old| old.id == e.id) {
                return Err(invalid("existing actual event needs an incremental update"));
            }
            self.events.push(e.clone());
        }
        for update in &review.event_updates {
            let old = self
                .events
                .iter_mut()
                .find(|e| e.id == update.id)
                .ok_or_else(|| invalid("update references unknown actual event"))?;
            let mut merged = old.clone();
            merged.status = update.status;
            merged.unresolved.clone_from(&update.unresolved);
            merged
                .player_dependency
                .clone_from(&update.player_dependency);
            for change in &update.changes {
                if change.trim().is_empty() {
                    return Err(invalid("empty event change"));
                }
                if !merged.changes.contains(change) {
                    merged.changes.push(change.clone());
                }
            }
            for citation in &update.evidence {
                citation.validate(committed)?;
                if !merged.evidence.contains(citation) {
                    merged.evidence.push(citation.clone());
                }
            }
            if !old.status.is_open() && old != &merged {
                return Err(invalid("cannot reopen or rewrite a closed actual event"));
            }
            if old != &merged && update.evidence.is_empty() {
                return Err(invalid("changed actual event needs committed evidence"));
            }
            if !merged.status.is_open() && merged.player_dependency.is_some() {
                return Err(invalid("closed actual event cannot have player_dependency"));
            }
            if merged.status == EventStatus::Waiting
                && (merged.unresolved.is_empty()
                    || merged
                        .player_dependency
                        .as_ref()
                        .is_none_or(|s| s.trim().is_empty()))
            {
                return Err(invalid(
                    "waiting event needs a concrete unresolved player dependency",
                ));
            }
            *old = merged;
        }
        Ok(())
    }
    fn update_hooks(
        &mut self,
        review: &FactReview,
        committed: &[(usize, &str)],
        at: &str,
        turn: usize,
    ) -> Result<()> {
        let hook_ids: BTreeSet<_> = review.hooks.iter().map(|r| &r.id).collect();
        if hook_ids.len() != review.hooks.len() {
            return Err(invalid("duplicate hook update"));
        }
        for r in &review.hooks {
            let h = self
                .hooks
                .iter_mut()
                .find(|h| h.id == r.id)
                .ok_or_else(|| invalid("update references unknown hook"))?;
            if !h.status.is_open() {
                return Err(invalid("closed hook cannot be reviewed again"));
            }
            if r.reason.trim().is_empty() {
                return Err(invalid("hook review needs qualification reason"));
            }
            if r.status == HookStatus::Invalidated && r.evidence.is_empty() {
                return Err(invalid("hook invalidation needs committed evidence"));
            }
            for c in &r.evidence {
                c.validate(committed)?;
            }
            if h.status != HookStatus::Proposed && r.status == HookStatus::Proposed {
                return Err(invalid("hook establishment evidence cannot be reset"));
            }
            if matches!(
                r.status,
                HookStatus::Established | HookStatus::Ready | HookStatus::Recovered
            ) && h.evidence.is_empty()
                && r.evidence.is_empty()
            {
                return Err(invalid(
                    "unperformed setup cannot be established or recovered",
                ));
            }
            if h.status == HookStatus::Proposed
                && r.evidence.iter().any(|c| c.turn < h.created_turn)
                && h.proposal.existing_evidence.is_none()
            {
                return Err(invalid(
                    "new setup detail cannot retroactively alter committed history",
                ));
            }
            if r.status == HookStatus::Recovered
                && !r.evidence.iter().any(|c| !h.evidence.contains(c))
            {
                return Err(invalid(
                    "payoff needs newly committed unfolding, not readiness alone",
                ));
            }
            if r.status == HookStatus::Ready
                && h.proposal.earliest_time.as_ref().is_some_and(|t| {
                    timestamp(t).is_ok_and(|t| timestamp(at).is_ok_and(|now| now < t))
                })
            {
                return Err(invalid("hook cannot be ready before its earliest time"));
            }
            h.status = r.status;
            for citation in &r.evidence {
                if !h.evidence.contains(citation) {
                    h.evidence.push(citation.clone());
                }
            }
            h.reason.clone_from(&r.reason);
            if r.status == HookStatus::Ready {
                h.ready_since.get_or_insert(turn);
            }
        }
        Ok(())
    }
    fn update_comedy_state(
        &mut self,
        review: &FactReview,
        committed: &[(usize, &str)],
        hard_max_beats: usize,
    ) -> Result<()> {
        match (self.pending_reactive_review, review.reactive_performed) {
            (true, Some(_)) | (false, None) => {}
            _ => {
                return Err(invalid(
                    "reactive_performed must be present iff a reactive comedy beat is pending review",
                ));
            }
        }
        let pending_gag = self
            .running_gag
            .as_ref()
            .is_some_and(|g| g.pending_beat_review);
        match (pending_gag, &review.running_gag) {
            (true, Some(r)) => {
                let mut gag = self.running_gag.take().expect("checked");
                if r.id != gag.id || r.reason.trim().is_empty() {
                    return Err(invalid("running_gag review id mismatch or empty reason"));
                }
                if r.performed {
                    let Some(summary) = r
                        .beat_summary
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    else {
                        return Err(invalid(
                            "performed running_gag review requires non-empty beat_summary",
                        ));
                    };
                    if r.evidence.is_empty() {
                        return Err(invalid("performed running_gag review needs evidence"));
                    }
                    for c in &r.evidence {
                        c.validate(committed)?;
                    }
                    gag.current_beat += 1;
                    gag.prior_beats.push(summary.to_owned());
                    gag.pending_beat_review = false;
                    if r.closed_in_narrative
                        || gag.pending_resolution
                        || gag.current_beat >= hard_max_beats
                    {
                        gag.pending_resolution = false;
                        gag.status = RunningGagStatus::Resolved;
                        gag.end_reason = Some(r.reason.clone());
                        self.ended_running_gags.push(gag);
                    } else {
                        gag.status = RunningGagStatus::Active;
                        self.running_gag = Some(gag);
                    }
                } else {
                    if r.beat_summary.is_some() {
                        return Err(invalid(
                            "unperformed running_gag review must have null beat_summary",
                        ));
                    }
                    if gag.status == RunningGagStatus::Active {
                        gag.pending_beat_review = false;
                        gag.pending_resolution = false;
                        gag.status = RunningGagStatus::Dropped;
                        gag.end_reason = Some(r.reason.clone());
                        self.ended_running_gags.push(gag);
                    }
                }
            }
            (false, None) => {}
            _ => {
                return Err(invalid(
                    "running_gag review must be present iff a running_gag beat is pending review",
                ));
            }
        }
        Ok(())
    }
    fn update_environment_state(
        &mut self,
        review: &FactReview,
        environment_cooldown_turns: usize,
        environment_dedup_window: usize,
    ) -> Result<()> {
        self.environment_cooldown_remaining = self.environment_cooldown_remaining.saturating_sub(1);
        match (
            self.pending_environment_review.take(),
            review.environment_performed,
        ) {
            (Some(pending), Some(performed)) => {
                if performed {
                    self.recent_realized_environments.push(RealizedEnvironment {
                        turn: pending.turn,
                        trigger_kind: pending.trigger_kind,
                        departure_tier: pending.departure_tier,
                        condition: pending.condition,
                    });
                    if self.recent_realized_environments.len() > environment_dedup_window {
                        let excess =
                            self.recent_realized_environments.len() - environment_dedup_window;
                        self.recent_realized_environments.drain(..excess);
                    }
                    self.environment_cooldown_remaining = environment_cooldown_turns;
                }
            }
            (None, None) => {}
            _ => {
                return Err(invalid(
                    "environment_performed must be present iff an environment proposal is pending review",
                ));
            }
        }
        Ok(())
    }
    fn update_wish_state(
        &mut self,
        review: &FactReview,
        wish_surface_cooldown_turns: usize,
        wish_max_unperformed_attempts: usize,
    ) -> Result<()> {
        match (self.selected_wish.take(), review.wish_performed) {
            (Some(selected), Some(performed)) => {
                let wish = self
                    .wishes
                    .iter_mut()
                    .find(|w| w.id == selected.wish_id)
                    .ok_or_else(|| invalid("selected_wish references unknown wish"))?;
                if wish.status != WishStatus::Surfaced {
                    return Err(invalid("selected_wish must have surfaced status"));
                }
                if performed {
                    wish.status = WishStatus::Realized;
                    wish.closed_reason = None;
                    self.wish_pressure = 0.0;
                    self.wish_cooldown_remaining = wish_surface_cooldown_turns;
                } else {
                    wish.surfaced_turn = None;
                    wish.unperformed_attempts += 1;
                    if wish.unperformed_attempts >= wish_max_unperformed_attempts {
                        wish.status = WishStatus::Expired;
                        wish.closed_reason =
                            Some("多次浮现均未在正文中采纳，自动过期".into());
                    } else {
                        wish.status = WishStatus::Dormant;
                    }
                }
            }
            (None, None) => {}
            _ => {
                return Err(invalid(
                    "wish_performed must be present iff a wish proposal is pending review",
                ));
            }
        }
        Ok(())
    }
    fn clear_turn_selection(&mut self) {
        self.selected_payoff = None;
        self.selected_comedy_beat = None;
        self.pending_reactive_review = false;
        self.selected_environment = None;
        self.selected_wish = None;
    }
    pub fn proposed_setups_at(&self, turn: usize) -> impl Iterator<Item = &Hook> {
        self.hooks.iter().filter(move |h| {
            h.status == HookStatus::Proposed
                && h.created_turn == turn
                && !self.hook_plan_blocked(&h.id)
        })
    }
    pub fn ready_hook(&self, turn: usize) -> Option<&Hook> {
        self.hooks
            .iter()
            .filter(|h| {
                h.status == HookStatus::Ready
                    && !self.hook_plan_blocked(&h.id)
                    && h.payoff_backoff_until_turn
                        .is_none_or(|until| turn >= until)
            })
            .min_by_key(|h| (h.ready_since, h.created_turn, &h.id))
    }
    pub fn record_empty_payoff(&mut self, hook_id: &str, turn: usize, backoff_turns: usize) {
        if backoff_turns == 0 {
            return;
        }
        if let Some(hook) = self.hooks.iter_mut().find(|h| h.id == hook_id) {
            hook.payoff_backoff_until_turn = Some(turn.saturating_add(backoff_turns));
        }
    }
    pub fn closed_unattempted(&self) -> Vec<&ActualEvent> {
        self.events
            .iter()
            .filter(|e| {
                e.status.allows_setup_generation()
                    && !self.setup_attempted_event_ids.contains(&e.id)
            })
            .collect()
    }
    pub fn recent(&self, limit: usize) -> Vec<&ActualEvent> {
        let mut events: Vec<_> = self.events.iter().collect();
        events.sort_by_key(|e| e.evidence.iter().map(|c| c.turn).min());
        events.into_iter().rev().take(limit).collect()
    }
    pub fn accept_hooks(
        &mut self,
        proposals: &HookProposals,
        committed: &[(usize, &str)],
        count: usize,
        seed: &str,
        turn: usize,
    ) -> Result<()> {
        let expected: BTreeSet<_> = self
            .closed_unattempted()
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        let actual: BTreeSet<_> = proposals
            .events
            .iter()
            .map(|e| e.event_id.as_str())
            .collect();
        if actual != expected || actual.len() != proposals.events.len() {
            let mut observed_ids = BTreeSet::new();
            let duplicates: BTreeSet<_> = proposals
                .events
                .iter()
                .filter_map(|e| {
                    (!observed_ids.insert(e.event_id.as_str())).then_some(e.event_id.as_str())
                })
                .collect();
            return Err(invalid(&format!(
                "setup event coverage mismatch: expected={expected:?}; missing={:?}; unexpected={:?}; duplicates={duplicates:?}. Return one entry per task event, with candidates=[] when no useful setup exists; recent_events is reference only",
                expected.difference(&actual).collect::<Vec<_>>(),
                actual.difference(&expected).collect::<Vec<_>>()
            )));
        }
        let excessive: Vec<_> = proposals
            .events
            .iter()
            .filter(|e| e.candidates.len() > count)
            .map(|e| (e.event_id.as_str(), e.candidates.len()))
            .collect();
        if !excessive.is_empty() {
            return Err(invalid(&format!(
                "setup candidate limit exceeded: maximum={count}; event candidate counts={excessive:?}"
            )));
        }
        for p in &proposals.events {
            let mut details = BTreeSet::new();
            let valid: Vec<_> = p
                .candidates
                .iter()
                .filter(|c| {
                    details.insert(c.detail.trim())
                        && !c.detail.trim().is_empty()
                        && !c.future_direction.trim().is_empty()
                        && c.required_conditions.iter().all(|s| !s.trim().is_empty())
                        && c.earliest_time
                            .as_ref()
                            .is_none_or(|t| timestamp(t).is_ok())
                        && c.existing_evidence
                            .as_ref()
                            .is_none_or(|c| c.validate(committed).is_ok())
                })
                .collect();
            if !valid.is_empty() {
                let (index, _) = pick(
                    seed,
                    &format!("setup-{}", p.event_id),
                    &vec![1; valid.len()],
                );
                let proposal = valid[index].clone();
                let evidence: Vec<_> = proposal.existing_evidence.clone().into_iter().collect();
                self.hooks.push(Hook {
                    id: format!("hook-{}-{turn}", p.event_id),
                    event_id: p.event_id.clone(),
                    status: if evidence.is_empty() {
                        HookStatus::Proposed
                    } else {
                        HookStatus::Established
                    },
                    evidence,
                    proposal,
                    ready_since: None,
                    payoff_backoff_until_turn: None,
                    created_turn: turn,
                    reason: "optional authored setup, not future fact".into(),
                });
            }
            self.setup_attempted_event_ids.push(p.event_id.clone());
        }
        Ok(())
    }
}

impl Serialize for ComedyReview {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("ComedyReviewWire", 2)?;
        state.serialize_field("requires_revision", &self.requires_revision())?;
        state.serialize_field("issues", &self.issues)?;
        state.end()
    }
}

impl Serialize for CreativeState {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("CreativeStateWire", 21)?;
        state.serialize_field("proposal_rejections", &self.proposal_rejections)?;
        state.serialize_field("events", &self.events)?;
        state.serialize_field("hooks", &self.hooks)?;
        state.serialize_field("setup_attempted", &self.setup_attempted_event_ids)?;
        state.serialize_field(
            "selected_payoff",
            &self.selected_payoff.as_ref().map(|p| &p.hook_id),
        )?;
        state.serialize_field(
            "payoff_opening",
            &self.selected_payoff.as_ref().map(|p| &p.opening),
        )?;
        state.serialize_field("opening_trace", &self.opening_trace)?;
        state.serialize_field("selected_comedy_beat", &self.selected_comedy_beat)?;
        state.serialize_field("pending_reactive_review", &self.pending_reactive_review)?;
        state.serialize_field("running_gag", &self.running_gag)?;
        state.serialize_field("ended_running_gags", &self.ended_running_gags)?;
        state.serialize_field("environment_pressure", &self.environment_pressure)?;
        state.serialize_field(
            "environment_cooldown_remaining",
            &self.environment_cooldown_remaining,
        )?;
        state.serialize_field("selected_environment", &self.selected_environment)?;
        state.serialize_field(
            "pending_environment_review",
            &self.pending_environment_review,
        )?;
        state.serialize_field(
            "recent_realized_environments",
            &self.recent_realized_environments,
        )?;
        state.serialize_field("wishes", &self.wishes)?;
        state.serialize_field("selected_wish", &self.selected_wish)?;
        state.serialize_field("wish_pressure", &self.wish_pressure)?;
        state.serialize_field("wish_cooldown_remaining", &self.wish_cooldown_remaining)?;
        state.serialize_field("last_wish_generation_turn", &self.last_wish_generation_turn)?;
        state.end()
    }
}

#[cfg(test)]
mod wire_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn comedy_review_checks_wire_verdict_before_deriving_it_from_issues() {
        let accepted = json!({"requires_revision":false,"issues":[]});
        let review: ComedyReview = serde_json::from_value(accepted.clone()).unwrap();
        assert!(!review.requires_revision());
        assert_eq!(serde_json::to_value(review).unwrap(), accepted);
        assert!(
            serde_json::from_value::<ComedyReview>(json!({"requires_revision":true,"issues":[]}))
                .is_err()
        );
        let revised = json!({"requires_revision":true,"issues":[{"actor":"a","issue":"contradiction","required_change":"repair"}]});
        let review: ComedyReview = serde_json::from_value(revised.clone()).unwrap();
        assert!(review.requires_revision());
        assert_eq!(serde_json::to_value(review).unwrap(), revised);
    }

    #[test]
    fn payoff_wire_preserves_pair_and_rejects_partial_selection() {
        let mut wire = serde_json::to_value(CreativeState::default()).unwrap();
        wire["selected_payoff"] = json!("hook");
        assert!(serde_json::from_value::<CreativeState>(wire.clone()).is_err());
        wire["payoff_opening"] = json!({"beginning":"begin","new_details":[],"actors":["a"],"selection_actors":["a"],"unresolved":"next"});
        let state: CreativeState = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(state.selected_payoff.as_ref().unwrap().hook_id, "hook");
        assert_eq!(serde_json::to_value(state).unwrap(), wire);
        wire["selected_payoff"] = json!(null);
        assert!(serde_json::from_value::<CreativeState>(wire).is_err());
    }

    #[test]
    fn reactive_gate_verdict_enforces_tone_and_reason_invariants() {
        let valid_trigger = json!({
            "should_trigger": true,
            "tone_category": "riffable",
            "hook_summary": "misheard order",
            "prohibition_reason": null
        });
        let verdict: ReactiveGateVerdict = serde_json::from_value(valid_trigger).unwrap();
        assert!(verdict.should_trigger);
        assert_eq!(verdict.tone_category, ReactiveToneCategory::Riffable);
        assert_eq!(verdict.hook_summary.as_deref(), Some("misheard order"));

        let valid_block = json!({
            "should_trigger": false,
            "tone_category": "romantic_intimacy",
            "hook_summary": null,
            "prohibition_reason": "tender moment"
        });
        assert!(serde_json::from_value::<ReactiveGateVerdict>(valid_block).is_ok());

        for invalid in [
            json!({"should_trigger": true, "tone_category": "quiet_comfort", "hook_summary": "x", "prohibition_reason": null}),
            json!({"should_trigger": true, "tone_category": "riffable", "hook_summary": "  ", "prohibition_reason": null}),
            json!({"should_trigger": true, "tone_category": "riffable", "hook_summary": "x", "prohibition_reason": "extra"}),
            json!({"should_trigger": false, "tone_category": "riffable", "hook_summary": null, "prohibition_reason": "x"}),
            json!({"should_trigger": false, "tone_category": "routine_neutral", "hook_summary": "x", "prohibition_reason": "x"}),
            json!({"should_trigger": false, "tone_category": "routine_neutral", "hook_summary": null, "prohibition_reason": ""}),
        ] {
            assert!(
                serde_json::from_value::<ReactiveGateVerdict>(invalid).is_err(),
                "invalid ReactiveGateVerdict must fail"
            );
        }
    }

    #[test]
    fn reconcile_with_clears_reactive_review_and_discards_unperformed_proposed_gag() {
        let chars = vec!["a".to_owned(), "b".to_owned()];
        let mut state = CreativeState {
            pending_reactive_review: true,
            ..Default::default()
        };
        let review = FactReview {
            reactive_performed: Some(true),
            ..Default::default()
        };
        state
            .reconcile_with(&review, &[], &chars, "2026-01-01T00:00:00Z", 1, 5, 2, 8)
            .unwrap();
        assert!(!state.pending_reactive_review);

        state
            .reconcile_with(
                &FactReview::default(),
                &[],
                &chars,
                "2026-01-01T00:01:00Z",
                2,
                5,
                2,
                8,
            )
            .unwrap();

        state.running_gag = Some(RunningGag {
            id: "gag-1".into(),
            origin: RunningGagOrigin::FacetComedy,
            premise: "p".into(),
            actors: vec!["a".into()],
            current_beat: 0,
            prior_beats: vec![],
            pending_beat_review: true,
            pending_resolution: false,
            status: RunningGagStatus::Proposed,
            end_reason: None,
            source_turn: 3,
        });
        let review_fail = FactReview {
            running_gag: Some(RunningGagReview {
                id: "gag-1".into(),
                performed: false,
                beat_summary: None,
                closed_in_narrative: false,
                evidence: vec![],
                reason: "not written".into(),
            }),
            ..Default::default()
        };
        state
            .reconcile_with(
                &review_fail,
                &[],
                &chars,
                "2026-01-01T00:02:00Z",
                3,
                5,
                2,
                8,
            )
            .unwrap();
        assert!(state.running_gag.is_none());
        assert!(state.ended_running_gags.is_empty());
    }

    #[test]
    fn reconcile_with_advances_and_resolves_running_gag() {
        let chars = vec!["a".to_owned(), "b".to_owned()];
        let mut state = CreativeState {
            running_gag: Some(RunningGag {
                id: "gag-2".into(),
                origin: RunningGagOrigin::ReactiveComedy,
                premise: "p".into(),
                actors: vec!["a".into()],
                current_beat: 0,
                prior_beats: vec![],
                pending_beat_review: true,
                pending_resolution: false,
                status: RunningGagStatus::Proposed,
                end_reason: None,
                source_turn: 3,
            }),
            ..Default::default()
        };
        let beat1 = FactReview {
            running_gag: Some(RunningGagReview {
                id: "gag-2".into(),
                performed: true,
                beat_summary: Some("beat 1".into()),
                closed_in_narrative: false,
                evidence: vec![Citation { turn: 4 }],
                reason: "performed".into(),
            }),
            ..Default::default()
        };
        state
            .reconcile_with(
                &beat1,
                &[(4, "she delivered quoted beat 1")],
                &chars,
                "2026-01-01T00:03:00Z",
                4,
                5,
                2,
                8,
            )
            .unwrap();
        let active = state.running_gag.as_ref().unwrap();
        assert_eq!(active.status, RunningGagStatus::Active);
        assert_eq!(active.current_beat, 1);
        assert!(!active.pending_beat_review);

        state.running_gag.as_mut().unwrap().pending_beat_review = true;
        let beat2_close = FactReview {
            running_gag: Some(RunningGagReview {
                id: "gag-2".into(),
                performed: true,
                beat_summary: Some("beat 2".into()),
                closed_in_narrative: true,
                evidence: vec![Citation { turn: 5 }],
                reason: "closed".into(),
            }),
            ..Default::default()
        };
        state
            .reconcile_with(
                &beat2_close,
                &[(5, "she delivered quoted beat 2")],
                &chars,
                "2026-01-01T00:04:00Z",
                5,
                5,
                2,
                8,
            )
            .unwrap();
        assert!(state.running_gag.is_none());
        assert_eq!(state.ended_running_gags.len(), 1);
        assert_eq!(
            state.ended_running_gags[0].status,
            RunningGagStatus::Resolved
        );
    }

    fn sample_wire_comedy_opening() -> ComedyOpening {
        ComedyOpening {
            mode: ComedyBeatMode::Closing,
            setup: "巧克力把菜单看反了".into(),
            comic_mechanism: "一本正经地照着反面点单".into(),
            foil_or_ally: Some("香草默默指正".into()),
            key_line: "“我要一份热冰沙！”".into(),
            new_details: vec!["菜单拿倒了".into()],
            actors: vec!["巧克力".into(), "香草".into()],
            selection_actors: vec![],
            unresolved: "香草怎么接话".into(),
            gag_premise: None,
        }
    }

    #[test]
    fn selected_comedy_beat_reactive_wire_and_unknown_field_rejection() {
        use crate::components::planning::state::PlanningState;

        let opening = sample_wire_comedy_opening();
        let beat_wire = json!({
            "id": "reactive-turn-73",
            "kind": "reactive",
            "opening": opening,
        });
        let parsed_beat: SelectedComedyBeat = serde_json::from_value(beat_wire.clone()).unwrap();
        assert_eq!(parsed_beat.id, "reactive-turn-73");
        assert_eq!(parsed_beat.kind, StandaloneComedyKind::Reactive);
        assert!(parsed_beat.is_closing());
        assert_eq!(serde_json::to_value(&parsed_beat).unwrap(), beat_wire);

        // Unknown fields inside selected_comedy_beat must fail deserialization.
        let mut with_unknown = beat_wire.clone();
        with_unknown["unexpected"] = json!(123);
        assert!(serde_json::from_value::<SelectedComedyBeat>(with_unknown).is_err());

        // Legacy closing_beat field on current SelectedComedyBeat must fail deserialization.
        let mut with_legacy_closing = beat_wire.clone();
        with_legacy_closing["closing_beat"] = json!(true);
        assert!(serde_json::from_value::<SelectedComedyBeat>(with_legacy_closing).is_err());

        // Invalid reactive beat with gag_id must fail.
        let mut reactive_with_gag_id = beat_wire;
        reactive_with_gag_id["gag_id"] = json!("gag-1");
        assert!(serde_json::from_value::<SelectedComedyBeat>(reactive_with_gag_id).is_err());

        let mut ps = PlanningState::default();
        let drama = ps.drama.as_mut().unwrap();
        drama.creative.selected_comedy_beat = Some(parsed_beat);
        drama.creative.pending_reactive_review = true;
        drama.creative.running_gag = Some(RunningGag {
            id: "gag-reactive-turn-73".into(),
            origin: RunningGagOrigin::ReactiveComedy,
            premise: "热冰沙点单乌龙".into(),
            actors: vec!["巧克力".into(), "香草".into()],
            current_beat: 0,
            prior_beats: vec![],
            pending_beat_review: true,
            pending_resolution: false,
            status: RunningGagStatus::Proposed,
            end_reason: None,
            source_turn: 73,
        });
        let raw = serde_json::to_string(&ps).unwrap();
        assert_eq!(PlanningState::decode(&raw).unwrap(), ps);
    }

    #[test]
    fn planning_state_comedy_escalation_running_gags_and_rejections_round_trip() {
        use crate::components::planning::proposals::{
            Proposal, ProposalContent, ProposalRejection, RejectionRecord, RejectionScope,
        };
        use crate::components::planning::state::PlanningState;

        let mut opening = sample_wire_comedy_opening();
        opening.mode = ComedyBeatMode::Volley;
        let mut ps = PlanningState::default();
        let drama = ps.drama.as_mut().unwrap();
        drama.creative.selected_comedy_beat = Some(SelectedComedyBeat {
            id: "escalation-gag-1-turn-74".into(),
            kind: StandaloneComedyKind::Escalation {
                gag_id: "gag-1".into(),
            },
            opening: opening.clone(),
        });
        assert!(
            !drama
                .creative
                .selected_comedy_beat
                .as_ref()
                .unwrap()
                .is_closing()
        );
        drama.creative.running_gag = Some(RunningGag {
            id: "gag-1".into(),
            origin: RunningGagOrigin::FacetComedy,
            premise: "把小物当宝贝".into(),
            actors: vec!["巧克力".into(), "香草".into()],
            current_beat: 1,
            prior_beats: vec!["第一拍".into()],
            pending_beat_review: true,
            pending_resolution: false,
            status: RunningGagStatus::Active,
            end_reason: None,
            source_turn: 70,
        });
        drama.creative.ended_running_gags = vec![
            RunningGag {
                id: "gag-resolved".into(),
                origin: RunningGagOrigin::ReactiveComedy,
                premise: "已收尾的梗".into(),
                actors: vec!["巧克力".into()],
                current_beat: 2,
                prior_beats: vec!["一".into(), "二".into()],
                pending_beat_review: false,
                pending_resolution: false,
                status: RunningGagStatus::Resolved,
                end_reason: Some("自然收尾".into()),
                source_turn: 60,
            },
            RunningGag {
                id: "gag-dropped".into(),
                origin: RunningGagOrigin::FacetComedy,
                premise: "被放弃的梗".into(),
                actors: vec!["香草".into()],
                current_beat: 1,
                prior_beats: vec!["一".into()],
                pending_beat_review: false,
                pending_resolution: false,
                status: RunningGagStatus::Dropped,
                end_reason: Some("气氛不合".into()),
                source_turn: 50,
            },
        ];
        drama.creative.proposal_rejections = vec![
            RejectionRecord {
                turn: 72,
                sources: vec!["audit".into()],
                rejection: ProposalRejection {
                    proposal_ref: "reactive:reactive-turn-72".into(),
                    scope: RejectionScope::CurrentProposal,
                    faulty_premise: "设定冲突".into(),
                    basis: "原文未提及".into(),
                },
                original: Proposal {
                    reference: "reactive:reactive-turn-72".into(),
                    content: ProposalContent::ReactiveComedy {
                        beat_id: "reactive-turn-72".into(),
                        opening: opening.clone(),
                    },
                },
            },
            RejectionRecord {
                turn: 73,
                sources: vec!["verify".into()],
                rejection: ProposalRejection {
                    proposal_ref: "escalation:gag-1:turn-73".into(),
                    scope: RejectionScope::FuturePlan {
                        impact: "后续不再沿用该道具".into(),
                    },
                    faulty_premise: "道具已损坏".into(),
                    basis: "第72轮已损坏".into(),
                },
                original: Proposal {
                    reference: "escalation:gag-1:turn-73".into(),
                    content: ProposalContent::ComedyEscalation {
                        gag_id: "gag-1".into(),
                        opening,
                    },
                },
            },
        ];
        let creative_raw = serde_json::to_string(&drama.creative).unwrap();
        let creative_decoded: CreativeState = serde_json::from_str(&creative_raw).unwrap();
        assert_eq!(creative_decoded, drama.creative);

        let raw = serde_json::to_string(&ps).unwrap();
        assert_eq!(PlanningState::decode(&raw).unwrap(), ps);
    }

    #[test]
    fn payoff_accepts_tea_care_initiator_without_a_facet_draw_and_checks_participants() {
        let foreground = vec!["红豆".into(), "嘉祥".into()];
        let mut opening = Opening {
            beginning: "红豆拿起煎茶壶，询问嘉祥要不要续杯。".into(),
            new_details: vec![],
            actors: foreground.clone(),
            selection_actors: vec!["红豆".into()],
            unresolved: "嘉祥是否需要续茶".into(),
        };
        assert!(opening.validate_payoff(&foreground));
        opening.selection_actors.push("红豆".into());
        assert!(!opening.validate_payoff(&foreground));
        opening.selection_actors = vec!["时雨".into()];
        assert!(!opening.validate_payoff(&foreground));
        opening.actors.push("时雨".into());
        assert!(!opening.validate_payoff(&foreground));
        opening.actors = foreground.clone();
        opening.selection_actors.clear();
        assert!(opening.validate_payoff(&foreground));
        opening.unresolved.clear();
        assert!(!opening.validate_payoff(&foreground));
    }
}
