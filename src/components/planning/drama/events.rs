//! Provisional setups, hooks, comedy beats, environment beats, and character wishes.
use crate::components::context::HistoryPolicy;
use crate::components::error::Error;
use crate::components::error::Result;
use crate::components::planning::drama::pick;
use crate::components::turns::time::timestamp;
use nekos_contracts::state::Unchecked;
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
    pub history: HistoryPolicy,
    pub timeout_seconds: u64,
    pub instructions: String,
}
impl CreativeTaskConfig {
    pub(crate) fn validate_static(&self, field: &str) -> Result<()> {
        if self.candidate_count == 0 || self.candidate_count > 20 {
            return Err(invalid(&format!("{field}.candidate_count must be in 1..=20")));
        }
        if self.timeout_seconds == 0 {
            return Err(invalid(&format!("{field}.timeout_seconds must be >= 1")));
        }
        Ok(())
    }
    pub(crate) fn validate(&self, field: &str, require_instructions: bool) -> Result<()> {
        self.validate_static(field)?;
        if require_instructions && self.instructions.trim().is_empty() {
            return Err(invalid(&format!("{field}.instructions must not be empty")));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SetupsConfig {
    pub candidate_count: usize,
    pub max_active_hooks: usize,
    pub max_scheduled_hooks: usize,
    pub history: HistoryPolicy,
    pub timeout_seconds: u64,
    pub instructions: String,
}
impl SetupsConfig {
    pub(crate) fn validate_static(&self) -> Result<()> {
        if self.candidate_count == 0 || self.candidate_count > 20 {
            return Err(invalid("setups.candidate_count must be in 1..=20"));
        }
        if self.max_active_hooks == 0 || self.max_active_hooks > 200 {
            return Err(invalid("setups.max_active_hooks must be in 1..=200"));
        }
        if self.max_scheduled_hooks == 0 || self.max_scheduled_hooks > 200 {
            return Err(invalid("setups.max_scheduled_hooks must be in 1..=200"));
        }
        if self.timeout_seconds == 0 {
            return Err(invalid("setups.timeout_seconds must be >= 1"));
        }
        Ok(())
    }
    pub(crate) fn validate(&self) -> Result<()> {
        self.validate_static()?;
        if self.instructions.trim().is_empty() {
            return Err(invalid("setups.instructions must not be empty"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PayoffConfig {
    pub candidate_count: usize,
    pub history: HistoryPolicy,
    pub timeout_seconds: u64,
    pub backoff_schedule_turns: Vec<usize>,
    pub player_reject_backoff_turns: Vec<usize>,
    pub ordinary_priority_pressure: f64,
    pub instructions: String,
}
impl PayoffConfig {
    pub(crate) fn validate_static(&self) -> Result<()> {
        if self.candidate_count == 0 || self.candidate_count > 20 {
            return Err(invalid("payoff.candidate_count must be in 1..=20"));
        }
        if self.timeout_seconds == 0 {
            return Err(invalid("payoff.timeout_seconds must be >= 1"));
        }
        validate_backoff_schedule("payoff.backoff_schedule_turns", &self.backoff_schedule_turns)?;
        validate_backoff_schedule(
            "payoff.player_reject_backoff_turns",
            &self.player_reject_backoff_turns,
        )?;
        if !self.ordinary_priority_pressure.is_finite() || self.ordinary_priority_pressure <= 0.0 {
            return Err(invalid(
                "payoff.ordinary_priority_pressure must be finite and > 0",
            ));
        }
        Ok(())
    }
    pub(crate) fn validate(&self) -> Result<()> {
        self.validate_static()?;
        if self.instructions.trim().is_empty() {
            return Err(invalid("payoff.instructions must not be empty"));
        }
        Ok(())
    }
}
fn validate_backoff_schedule(field: &str, schedule: &[usize]) -> Result<()> {
    if schedule.is_empty() || schedule.len() > 10 {
        return Err(invalid(&format!("{field} must contain 1..=10 steps")));
    }
    if schedule.iter().any(|&step| step == 0 || step > 200) {
        return Err(invalid(&format!("{field} steps must be in 1..=200")));
    }
    Ok(())
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ComedyStepConfig {
    pub history: HistoryPolicy,
    pub timeout_seconds: u64,
    pub instructions: String,
}
impl ComedyStepConfig {
    pub(crate) fn validate_static(&self, field: &str) -> Result<()> {
        if self.timeout_seconds == 0 {
            return Err(invalid(&format!("{field}.timeout_seconds must be >= 1")));
        }
        Ok(())
    }
    pub(crate) fn validate(&self, field: &str, require_instructions: bool) -> Result<()> {
        self.validate_static(field)?;
        if require_instructions && self.instructions.trim().is_empty() {
            return Err(invalid(&format!("{field}.instructions must not be empty")));
        }
        Ok(())
    }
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
    pub history: HistoryPolicy,
    pub timeout_seconds: u64,
    pub instructions: String,
}
impl ReactiveComedyConfig {
    pub(crate) fn validate_static(&self) -> Result<()> {
        if !self.probability.is_finite() || !(0.0..=1.0).contains(&self.probability) {
            return Err(invalid(
                "reactive_comedy.probability must be finite and in [0, 1]",
            ));
        }
        if self.candidate_count == 0 || self.candidate_count > 20 {
            return Err(invalid("reactive_comedy.candidate_count must be in 1..=20"));
        }
        if self.timeout_seconds == 0 {
            return Err(invalid("reactive_comedy.timeout_seconds must be >= 1"));
        }
        Ok(())
    }
    pub(crate) fn validate(&self) -> Result<()> {
        self.validate_static()?;
        if self.enabled && self.instructions.trim().is_empty() {
            return Err(invalid("reactive_comedy.instructions must not be empty"));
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
    pub history: HistoryPolicy,
    pub timeout_seconds: u64,
    pub instructions: String,
}
impl ComedyEscalationConfig {
    pub(crate) fn validate_static(&self) -> Result<()> {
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
    pub(crate) fn validate(&self) -> Result<()> {
        self.validate_static()?;
        if self.enabled && self.instructions.trim().is_empty() {
            return Err(invalid("comedy_escalation.instructions must not be empty"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WishWriterContracts {
    pub act_now: String,
    pub mention_ahead: String,
}
impl WishWriterContracts {
    pub(crate) fn validate(&self) -> Result<()> {
        if self.act_now.trim().is_empty() {
            return Err(Error::InvalidConfiguration(
                "wish writer_contracts.act_now must not be empty".into(),
            ));
        }
        if self.mention_ahead.trim().is_empty() {
            return Err(Error::InvalidConfiguration(
                "wish writer_contracts.mention_ahead must not be empty".into(),
            ));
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
    pub history: HistoryPolicy,
    pub timeout_seconds: u64,
    pub instructions: String,
    pub writer_contract: String,
}
impl EnvironmentConfig {
    pub(crate) fn validate_static(&self) -> Result<()> {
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
        if self.candidate_count == 0 || self.candidate_count > 20 {
            return Err(invalid("environment.candidate_count must be in 1..=20"));
        }
        if self.timeout_seconds == 0 {
            return Err(invalid("environment.timeout_seconds must be >= 1"));
        }
        Ok(())
    }
    pub(crate) fn validate(&self) -> Result<()> {
        self.validate_static()?;
        if self.enabled && self.instructions.trim().is_empty() {
            return Err(invalid("environment.instructions must not be empty"));
        }
        if self.enabled && self.writer_contract.trim().is_empty() {
            return Err(Error::InvalidConfiguration(
                "environment.writer_contract must not be empty".into(),
            ));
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
    pub history: HistoryPolicy,
    pub timeout_seconds: u64,
    pub instructions: String,
    pub writer_contracts: Option<WishWriterContracts>,
    pub partner_selection: crate::components::planning::drama::WishPartnerSelectionConfig,
}
impl WishConfig {
    pub(crate) fn validate_static(&self) -> Result<()> {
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
        if self.timeout_seconds == 0 {
            return Err(invalid("wish.timeout_seconds must be >= 1"));
        }
        self.partner_selection.validate_static()?;
        Ok(())
    }
    pub(crate) fn validate(&self) -> Result<()> {
        self.validate_static()?;
        if self.enabled && self.instructions.trim().is_empty() {
            return Err(invalid("wish.instructions must not be empty"));
        }
        if self.enabled {
            let contracts = self.writer_contracts.as_ref().ok_or_else(|| {
                Error::InvalidConfiguration(
                    "wish.writer_contracts must be present when enabled".into(),
                )
            })?;
            contracts.validate()?;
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
    pub setups: SetupsConfig,
    pub payoff: PayoffConfig,
    pub comedy_review: ComedyStepConfig,
    pub comedy_revision: ComedyStepConfig,
    pub reactive_comedy: ReactiveComedyConfig,
    pub comedy_escalation: ComedyEscalationConfig,
    pub environment: EnvironmentConfig,
    pub wish: WishConfig,
}
impl CreativePlanningConfig {
    pub(crate) fn validate_static(&self) -> Result<()> {
        self.facet_comedy.validate()?;
        self.comedy.validate_static("comedy")?;
        self.setups.validate_static()?;
        self.payoff.validate_static()?;
        self.comedy_review.validate_static("comedy_review")?;
        self.comedy_revision.validate_static("comedy_revision")?;
        self.reactive_comedy.validate_static()?;
        self.comedy_escalation.validate_static()?;
        self.environment.validate_static()?;
        self.wish.validate_static()?;
        Ok(())
    }
    pub(crate) fn validate(&self) -> Result<()> {
        self.facet_comedy.validate()?;
        self.comedy.validate("comedy", self.facet_comedy.enabled)?;
        self.setups.validate()?;
        self.payoff.validate()?;
        let comedy_review_active = self.comedy_review_enabled
            && (self.facet_comedy.enabled
                || self.reactive_comedy.enabled
                || self.comedy_escalation.enabled);
        self.comedy_review
            .validate("comedy_review", comedy_review_active)?;
        self.comedy_revision
            .validate("comedy_revision", comedy_review_active)?;
        self.reactive_comedy.validate()?;
        self.comedy_escalation.validate()?;
        self.environment.validate()?;
        self.wish.validate()?;
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Citation {
    pub turn: usize,
}
impl Citation {
    pub(crate) fn validate(&self, committed: &[(usize, &str)]) -> Result<()> {
        if committed
            .binary_search_by_key(&self.turn, |(turn, _)| *turn)
            .is_err()
        {
            return Err(invalid("evidence needs a committed turn on this branch"));
        }
        Ok(())
    }
    fn validate_in(&self, committed: &BTreeSet<usize>) -> Result<()> {
        if !committed.contains(&self.turn) {
            return Err(invalid("evidence needs a committed turn on this branch"));
        }
        Ok(())
    }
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
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RunningGagReview {
    pub id: String,
    pub performed: bool,
    pub beat_summary: Option<String>,
    pub closed_in_narrative: bool,
    pub evidence: Vec<Citation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct FactReview {
    pub hooks: Vec<HookReview>,
    pub running_gag: Option<RunningGagReview>,
    pub reactive_performed: Option<bool>,
    pub environment_performed: Option<bool>,
    pub wish_performed: Option<bool>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Opening {
    pub cue: String,
    pub actors: Vec<String>,
    pub selection_actors: Vec<String>,
}
impl Opening {
    /// A payoff has no newly drawn facets; selection actors identify its initiators.
    pub(crate) fn validate_payoff(&self, foreground: &[String]) -> bool {
        !self.cue.trim().is_empty()
            && !self.cue.contains('*')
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
#[schemars(rename = "Openings")]
struct OpeningsWire {
    candidates: Vec<Opening>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpeningsChecked {
    valid_indices: Vec<usize>,
}

/// Payoff opening candidates; must pass scene and deduplication checks before selection.
///
/// ```compile_fail
/// use nekos::components::planning::drama::events::{Openings, OpeningsChecked};
/// let checked: Openings<OpeningsChecked> = serde_json::from_str(r#"{"candidates":[]}"#).unwrap();
/// ```
/// ```compile_fail
/// use nekos::components::planning::drama::events::Openings;
/// fn read_unchecked(openings: &Openings) {
///     let _ = openings.indices();
/// }
/// ```
/// ```compile_fail
/// use nekos::components::planning::drama::events::OpeningsChecked;
/// let _ = OpeningsChecked { valid_indices: vec![] };
/// ```
#[derive(Debug, Clone)]
pub struct Openings<State = Unchecked> {
    candidates: Vec<Opening>,
    state: State,
}

impl<'de> Deserialize<'de> for Openings<Unchecked> {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let wire = OpeningsWire::deserialize(deserializer)?;
        Ok(Self::new(wire.candidates))
    }
}

impl Serialize for Openings<Unchecked> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        OpeningsWire {
            candidates: self.candidates.clone(),
        }
        .serialize(serializer)
    }
}

impl Openings {
    pub fn new(candidates: Vec<Opening>) -> Self {
        Self {
            candidates,
            state: Unchecked,
        }
    }

    pub fn schema(max_candidate_count: usize) -> Result<serde_json::Value> {
        let mut schema = serde_json::to_value(schemars::schema_for!(OpeningsWire))?;
        schema["properties"]["candidates"]["maxItems"] = max_candidate_count.into();
        Ok(schema)
    }

    pub fn check_payoff(
        self,
        constraints: &crate::components::planning::designer::OpeningConstraints,
        max_candidate_count: usize,
    ) -> Result<Openings<OpeningsChecked>> {
        if self.candidates.len() > max_candidate_count {
            return Err(Error::InvalidModelOutput(
                "return at most the configured candidate count".into(),
            ));
        }
        let mut cues = BTreeSet::new();
        let valid_indices = self
            .candidates
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                cues.insert(p.cue.trim())
                    && p.validate_payoff(&constraints.foreground)
                    && constraints
                        .counterparts
                        .iter()
                        .all(|a| p.actors.contains(a))
            })
            .map(|(i, _)| i)
            .collect();
        Ok(Openings {
            candidates: self.candidates,
            state: OpeningsChecked { valid_indices },
        })
    }
}

impl Openings<OpeningsChecked> {
    pub fn indices(&self) -> &[usize] {
        &self.state.valid_indices
    }

    pub fn candidates(&self) -> Vec<&Opening> {
        self.state
            .valid_indices
            .iter()
            .map(|&index| &self.candidates[index])
            .collect()
    }

    pub fn len(&self) -> usize {
        self.state.valid_indices.len()
    }

    pub fn is_empty(&self) -> bool {
        self.state.valid_indices.is_empty()
    }

    pub(crate) fn take_selected(mut self, valid_pos: usize) -> (usize, Opening) {
        let original_index = self.state.valid_indices[valid_pos];
        (original_index, self.candidates.swap_remove(original_index))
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
    pub buildup: String,
    pub punch: String,
    pub aftershock: Option<String>,
    pub actors: Vec<String>,
    pub selection_actors: Vec<String>,
    pub unresolved: Option<String>,
    pub gag_premise: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "ComedyOpening")]
struct ComedyOpeningWire {
    mode: ComedyBeatMode,
    buildup: String,
    punch: String,
    aftershock: Option<String>,
    actors: Vec<String>,
    selection_actors: Vec<String>,
    unresolved: Option<String>,
    gag_premise: Option<String>,
}

fn valid_comedy_unresolved(mode: ComedyBeatMode, unresolved: Option<&str>) -> bool {
    match mode {
        ComedyBeatMode::Closing => unresolved.is_none(),
        ComedyBeatMode::Volley => unresolved.is_some_and(|s| !s.trim().is_empty()),
    }
}

impl TryFrom<ComedyOpeningWire> for ComedyOpening {
    type Error = String;
    fn try_from(w: ComedyOpeningWire) -> std::result::Result<Self, String> {
        if w.buildup.trim().is_empty()
            || w.punch.trim().is_empty()
            || w.aftershock.as_ref().is_some_and(|s| s.trim().is_empty())
            || !valid_comedy_unresolved(w.mode, w.unresolved.as_deref())
            || w.gag_premise.as_ref().is_some_and(|p| p.trim().is_empty())
        {
            return Err(
                "comedy opening fields must not be blank and unresolved must match mode".into(),
            );
        }
        Ok(Self {
            mode: w.mode,
            buildup: w.buildup,
            punch: w.punch,
            aftershock: w.aftershock,
            actors: w.actors,
            selection_actors: w.selection_actors,
            unresolved: w.unresolved,
            gag_premise: w.gag_premise,
        })
    }
}

impl ComedyOpening {
    fn validate_core(&self, foreground: &[String]) -> bool {
        !self.buildup.trim().is_empty()
            && !self.punch.trim().is_empty()
            && self
                .aftershock
                .as_ref()
                .is_none_or(|s| !s.trim().is_empty())
            && valid_comedy_unresolved(self.mode, self.unresolved.as_deref())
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
pub enum TurnToneCategory {
    Riffable,
    LightBanter,
    RomanticIntimacy,
    QuietComfort,
    SeriousCoordination,
    RoutineNeutral,
}

impl TurnToneCategory {
    pub fn allows_reactive_comedy(self) -> bool {
        self == Self::Riffable
    }

    pub fn allows_facet_comedy(self) -> bool {
        matches!(
            self,
            Self::Riffable | Self::LightBanter | Self::RoutineNeutral
        )
    }

    pub fn blocks_environment(self) -> bool {
        matches!(
            self,
            Self::RomanticIntimacy
                | Self::SeriousCoordination
                | Self::Riffable
                | Self::LightBanter
        )
    }

    pub fn blocks_wish(self) -> bool {
        matches!(
            self,
            Self::RomanticIntimacy
                | Self::SeriousCoordination
                | Self::Riffable
                | Self::LightBanter
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TurnToneVerdict {
    pub tone_category: TurnToneCategory,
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

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentGateVerdict {
    pub trigger_kind: EnvironmentTriggerKind,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentCandidate {
    pub condition: String,
    pub sensory_details: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "EnvironmentCandidates")]
struct EnvironmentCandidatesWire {
    candidates: Vec<EnvironmentCandidate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentCandidatesChecked {
    raw_count: usize,
}

/// Environment design candidates; must pass field validation and deduplication before selection.
///
/// ```compile_fail
/// use nekos::components::planning::drama::events::{
///     EnvironmentCandidates, EnvironmentCandidatesChecked,
/// };
/// let checked: EnvironmentCandidates<EnvironmentCandidatesChecked> =
///     serde_json::from_str(r#"{"candidates":[]}"#).unwrap();
/// ```
/// ```compile_fail
/// use nekos::components::planning::drama::events::EnvironmentCandidates;
/// fn read_unchecked(candidates: &EnvironmentCandidates) {
///     let _ = candidates.candidates();
/// }
/// ```
/// ```compile_fail
/// use nekos::components::planning::drama::events::EnvironmentCandidatesChecked;
/// let _ = EnvironmentCandidatesChecked { raw_count: 0 };
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentCandidates<State = Unchecked> {
    candidates: Vec<EnvironmentCandidate>,
    state: State,
}

impl<'de> Deserialize<'de> for EnvironmentCandidates<Unchecked> {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let wire = EnvironmentCandidatesWire::deserialize(deserializer)?;
        Ok(Self::new(wire.candidates))
    }
}

impl Serialize for EnvironmentCandidates<Unchecked> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        EnvironmentCandidatesWire {
            candidates: self.candidates.clone(),
        }
        .serialize(serializer)
    }
}

impl EnvironmentCandidates {
    pub fn new(candidates: Vec<EnvironmentCandidate>) -> Self {
        Self {
            candidates,
            state: Unchecked,
        }
    }

    pub fn schema(candidate_count: usize) -> Result<serde_json::Value> {
        let mut schema = serde_json::to_value(schemars::schema_for!(EnvironmentCandidatesWire))?;
        schema["properties"]["candidates"]["maxItems"] = candidate_count.into();
        if let Some(details) =
            schema["$defs"]["EnvironmentCandidate"]["properties"].get_mut("sensory_details")
        {
            details["minItems"] = 1.into();
            details["maxItems"] = 2.into();
        }
        Ok(schema)
    }

    pub fn check(
        self,
        candidate_count: usize,
    ) -> Result<EnvironmentCandidates<EnvironmentCandidatesChecked>> {
        let raw_count = self.candidates.len();
        if raw_count > candidate_count {
            return Err(Error::InvalidModelOutput(
                "environment_design exceeded candidate_count".into(),
            ));
        }
        let mut seen = BTreeSet::new();
        let mut out = Vec::with_capacity(raw_count);
        for candidate in self.candidates {
            let condition_trimmed = candidate.condition.trim();
            if condition_trimmed.is_empty()
                || !(1..=2).contains(&candidate.sensory_details.len())
                || candidate
                    .sensory_details
                    .iter()
                    .any(|d| d.trim().is_empty())
            {
                return Err(Error::InvalidModelOutput(
                    "invalid environment candidate fields".into(),
                ));
            }
            if seen.insert(condition_trimmed.to_owned()) {
                out.push(candidate);
            }
        }
        Ok(EnvironmentCandidates {
            candidates: out,
            state: EnvironmentCandidatesChecked { raw_count },
        })
    }
}

impl EnvironmentCandidates<EnvironmentCandidatesChecked> {
    pub fn candidates(&self) -> &[EnvironmentCandidate] {
        &self.candidates
    }

    pub fn raw_count(&self) -> usize {
        self.state.raw_count
    }

    pub fn len(&self) -> usize {
        self.candidates.len()
    }

    pub fn is_empty(&self) -> bool {
        self.candidates.is_empty()
    }

    pub fn into_candidates(self) -> Vec<EnvironmentCandidate> {
        self.candidates
    }

    pub(crate) fn take_selected(mut self, index: usize) -> EnvironmentCandidate {
        self.candidates.swap_remove(index)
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

#[derive(
    strum::VariantArray, Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq,
)]
#[serde(rename_all = "snake_case")]
pub enum WishEvaluationVerdict {
    ActNow,
    MentionAhead,
    OwnerOffscreen,
    BusyOrBlocked,
    PremiseMismatch,
    Expired,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WishEvaluation {
    pub id: String,
    pub verdict: WishEvaluationVerdict,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EligibleWish {
    pub id: String,
    pub surface_mode: WishSurfaceMode,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(try_from = "WishGateWire")]
#[schemars(with = "WishGateWire")]
pub struct WishGateVerdict {
    evaluations: Vec<WishEvaluation>,
}

impl WishGateVerdict {
    pub fn new(evaluations: Vec<WishEvaluation>) -> Result<Self> {
        let mut seen_ids = BTreeSet::new();
        for item in &evaluations {
            if item.id.trim().is_empty() {
                return Err(invalid("wish_gate evaluations entries require non-empty id"));
            }
            if !seen_ids.insert(item.id.as_str()) {
                return Err(invalid("wish_gate evaluations must have unique ids"));
            }
        }
        Ok(Self { evaluations })
    }

    pub fn evaluations(&self) -> &[WishEvaluation] {
        &self.evaluations
    }

    pub fn eligible_wishes(&self) -> Vec<EligibleWish> {
        self.evaluations
            .iter()
            .filter_map(|item| {
                let surface_mode = match item.verdict {
                    WishEvaluationVerdict::ActNow => WishSurfaceMode::ActNow,
                    WishEvaluationVerdict::MentionAhead => WishSurfaceMode::MentionAhead,
                    WishEvaluationVerdict::OwnerOffscreen
                    | WishEvaluationVerdict::BusyOrBlocked
                    | WishEvaluationVerdict::PremiseMismatch
                    | WishEvaluationVerdict::Expired => return None,
                };
                Some(EligibleWish {
                    id: item.id.clone(),
                    surface_mode,
                })
            })
            .collect()
    }

    pub fn expired_wish_ids(&self) -> Vec<&str> {
        self.evaluations
            .iter()
            .filter(|item| item.verdict == WishEvaluationVerdict::Expired)
            .map(|item| item.id.as_str())
            .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "WishGateVerdict")]
struct WishGateWire {
    evaluations: Vec<WishEvaluation>,
}

impl TryFrom<WishGateWire> for WishGateVerdict {
    type Error = String;
    fn try_from(w: WishGateWire) -> std::result::Result<Self, String> {
        Self::new(w.evaluations).map_err(|error| error.to_string())
    }
}

impl Serialize for WishGateVerdict {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        WishGateWire {
            evaluations: self.evaluations.clone(),
        }
        .serialize(serializer)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "WishGenerationOutput")]
struct WishGenerationOutputWire {
    wish: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WishGenerationChecked {
    _private: (),
}

/// Generated character wish text; must pass length and non-blank checks before entering the pool.
///
/// ```compile_fail
/// use nekos::components::planning::drama::events::{WishGenerationChecked, WishGenerationOutput};
/// let checked: WishGenerationOutput<WishGenerationChecked> =
///     serde_json::from_str(r#"{"wish":"想喝红茶"}"#).unwrap();
/// ```
/// ```compile_fail
/// use nekos::components::planning::drama::events::WishGenerationOutput;
/// fn read_unchecked(output: &WishGenerationOutput) {
///     let _ = output.wish();
/// }
/// ```
/// ```compile_fail
/// use nekos::components::planning::drama::events::WishGenerationChecked;
/// let _ = WishGenerationChecked { _private: () };
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WishGenerationOutput<State = Unchecked> {
    wish: String,
    state: State,
}

impl<'de> Deserialize<'de> for WishGenerationOutput<Unchecked> {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let wire = WishGenerationOutputWire::deserialize(deserializer)?;
        Ok(Self::new(wire.wish))
    }
}

impl Serialize for WishGenerationOutput<WishGenerationChecked> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        WishGenerationOutputWire {
            wish: self.wish.clone(),
        }
        .serialize(serializer)
    }
}

impl WishGenerationOutput {
    pub fn new(wish: String) -> Self {
        Self {
            wish,
            state: Unchecked,
        }
    }

    pub fn schema() -> Result<serde_json::Value> {
        Ok(serde_json::to_value(schemars::schema_for!(
            WishGenerationOutputWire
        ))?)
    }

    pub fn check(self) -> Result<WishGenerationOutput<WishGenerationChecked>> {
        let trimmed_wish = self.wish.trim();
        if trimmed_wish.is_empty() {
            return Err(invalid("wish_generation requires non-empty wish"));
        }
        if trimmed_wish.chars().count() > 55 {
            return Err(invalid(
                "wish_generation wish must be at most 55 characters",
            ));
        }
        Ok(WishGenerationOutput {
            wish: trimmed_wish.to_owned(),
            state: WishGenerationChecked { _private: () },
        })
    }
}

impl WishGenerationOutput<WishGenerationChecked> {
    pub fn wish(&self) -> &str {
        &self.wish
    }

    pub fn into_wish(self) -> String {
        self.wish
    }

    pub fn into_character_wish(
        self,
        id: String,
        target: crate::components::planning::drama::wish::WishSeedTarget,
        origin_turn: usize,
    ) -> Result<CharacterWish> {
        if id.trim().is_empty()
            || target.owner.trim().is_empty()
            || target.facet.id.trim().is_empty()
            || target
                .preferred_partner
                .as_ref()
                .is_some_and(|partner| partner.trim().is_empty())
            || origin_turn == 0
        {
            return Err(invalid("invalid character wish metadata"));
        }
        Ok(CharacterWish {
            id,
            owner: target.owner,
            facet_id: target.facet.id,
            preferred_partner: target.preferred_partner,
            wish: self.wish,
            origin_turn,
            status: WishStatus::Dormant,
            surfaced_turn: None,
            unperformed_attempts: 0,
            closed_reason: None,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "ComedyOpenings")]
struct ComedyOpeningsWire {
    candidates: Vec<ComedyOpening>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComedyOpeningsChecked {
    valid_indices: Vec<usize>,
}

/// Comedy opening candidates; must pass mode, casting, and deduplication checks before selection.
///
/// ```compile_fail
/// use nekos::components::planning::drama::events::{ComedyOpenings, ComedyOpeningsChecked};
/// let checked: ComedyOpenings<ComedyOpeningsChecked> =
///     serde_json::from_str(r#"{"candidates":[]}"#).unwrap();
/// ```
/// ```compile_fail
/// use nekos::components::planning::drama::events::ComedyOpenings;
/// fn read_unchecked(openings: &ComedyOpenings) {
///     let _ = openings.indices();
/// }
/// ```
/// ```compile_fail
/// use nekos::components::planning::drama::events::ComedyOpeningsChecked;
/// let _ = ComedyOpeningsChecked { valid_indices: vec![] };
/// ```
#[derive(Debug, Clone)]
pub struct ComedyOpenings<State = Unchecked> {
    candidates: Vec<ComedyOpening>,
    state: State,
}

impl<'de> Deserialize<'de> for ComedyOpenings<Unchecked> {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let wire = ComedyOpeningsWire::deserialize(deserializer)?;
        Ok(Self::new(wire.candidates))
    }
}

impl Serialize for ComedyOpenings<Unchecked> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        ComedyOpeningsWire {
            candidates: self.candidates.clone(),
        }
        .serialize(serializer)
    }
}

impl ComedyOpenings {
    pub fn new(candidates: Vec<ComedyOpening>) -> Self {
        Self {
            candidates,
            state: Unchecked,
        }
    }

    pub fn schema(candidate_count: usize) -> Result<serde_json::Value> {
        let mut schema = serde_json::to_value(schemars::schema_for!(ComedyOpeningsWire))?;
        schema["properties"]["candidates"]["maxItems"] = candidate_count.into();
        Ok(schema)
    }

    pub fn check_comedy(
        self,
        constraints: &crate::components::planning::designer::OpeningConstraints,
        max_candidate_count: usize,
        allow_gag_premise: bool,
        player: &str,
    ) -> Result<ComedyOpenings<ComedyOpeningsChecked>> {
        if self.candidates.len() > max_candidate_count {
            return Err(Error::InvalidModelOutput(
                "return at most the configured candidate count".into(),
            ));
        }
        if !allow_gag_premise
            && self
                .candidates
                .iter()
                .any(|p| p.mode != ComedyBeatMode::Closing || p.gag_premise.is_some())
        {
            return Err(Error::InvalidModelOutput(
                "single_beat direction must use closing mode without a running gag premise".into(),
            ));
        }
        let mut seen = BTreeSet::new();
        let valid_indices = self
            .candidates
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                seen.insert((p.buildup.trim(), p.punch.trim()))
                    && crate::components::planning::designer::valid_comedy_opening(
                        p,
                        constraints,
                        allow_gag_premise,
                        player,
                    )
            })
            .map(|(i, _)| i)
            .collect();
        Ok(ComedyOpenings {
            candidates: self.candidates,
            state: ComedyOpeningsChecked { valid_indices },
        })
    }

    pub fn check_reactive(
        self,
        foreground: &[String],
        player: &str,
        max_candidate_count: usize,
    ) -> Result<ComedyOpenings<ComedyOpeningsChecked>> {
        if self.candidates.len() > max_candidate_count {
            return Err(Error::InvalidModelOutput(
                "return at most the configured candidate count".into(),
            ));
        }
        let mut seen = BTreeSet::new();
        let valid_indices = self
            .candidates
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                seen.insert((p.buildup.trim(), p.punch.trim()))
                    && crate::components::planning::designer::valid_reactive_comedy_opening(
                        p, foreground, player,
                    )
            })
            .map(|(i, _)| i)
            .collect();
        Ok(ComedyOpenings {
            candidates: self.candidates,
            state: ComedyOpeningsChecked { valid_indices },
        })
    }

    pub(crate) fn into_single_candidate(mut self) -> Result<ComedyOpening> {
        if self.candidates.len() != 1 {
            return Err(Error::InvalidModelOutput(
                "opening revision must return exactly one candidate".into(),
            ));
        }
        Ok(self.candidates.remove(0))
    }
}

impl ComedyOpenings<ComedyOpeningsChecked> {
    pub fn indices(&self) -> &[usize] {
        &self.state.valid_indices
    }

    pub fn candidates(&self) -> Vec<&ComedyOpening> {
        self.state
            .valid_indices
            .iter()
            .map(|&index| &self.candidates[index])
            .collect()
    }

    pub fn len(&self) -> usize {
        self.state.valid_indices.len()
    }

    pub fn is_empty(&self) -> bool {
        self.state.valid_indices.is_empty()
    }

    pub(crate) fn take_selected(mut self, valid_pos: usize) -> (usize, ComedyOpening) {
        let original_index = self.state.valid_indices[valid_pos];
        (original_index, self.candidates.swap_remove(original_index))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ComedyReviewIssue {
    pub actor: String,
    pub issue: String,
    pub required_change: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "ComedyReview")]
struct ComedyReviewWire {
    requires_revision: bool,
    issues: Vec<ComedyReviewIssue>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComedyReviewChecked {
    _private: (),
}

/// Pre-draft comedy review diagnosis; verdict and substantive issues are validated at the boundary.
///
/// ```compile_fail
/// use nekos::components::planning::drama::events::{ComedyReview, ComedyReviewChecked};
/// let checked: ComedyReview<ComedyReviewChecked> =
///     serde_json::from_str(r#"{"requires_revision":false,"issues":[]}"#).unwrap();
/// ```
/// ```compile_fail
/// use nekos::components::planning::drama::events::ComedyReview;
/// fn read_unchecked(review: &ComedyReview) {
///     let _ = review.requires_revision();
/// }
/// ```
/// ```compile_fail
/// use nekos::components::planning::drama::events::ComedyReviewChecked;
/// let _ = ComedyReviewChecked { _private: () };
/// ```
#[derive(Debug, Clone)]
pub struct ComedyReview<State = Unchecked> {
    requires_revision: bool,
    issues: Vec<ComedyReviewIssue>,
    _state: State,
}

impl<'de> Deserialize<'de> for ComedyReview<Unchecked> {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let wire = ComedyReviewWire::deserialize(deserializer)?;
        Ok(Self::new(wire.requires_revision, wire.issues))
    }
}

impl ComedyReview {
    pub fn new(requires_revision: bool, issues: Vec<ComedyReviewIssue>) -> Self {
        Self {
            requires_revision,
            issues,
            _state: Unchecked,
        }
    }

    pub fn schema() -> Result<serde_json::Value> {
        Ok(serde_json::to_value(schemars::schema_for!(
            ComedyReviewWire
        ))?)
    }

    pub fn check(self) -> Result<ComedyReview<ComedyReviewChecked>> {
        if self.requires_revision == self.issues.is_empty() {
            return Err(invalid("opening review verdict contradicts issues"));
        }
        if self.issues.iter().any(|i| {
            i.actor.trim().is_empty()
                || i.issue.trim().is_empty()
                || i.required_change.trim().is_empty()
        }) {
            return Err(invalid("opening review needs substantive issues"));
        }
        Ok(ComedyReview {
            requires_revision: self.requires_revision,
            issues: self.issues,
            _state: ComedyReviewChecked { _private: () },
        })
    }
}

impl ComedyReview<ComedyReviewChecked> {
    pub fn requires_revision(&self) -> bool {
        !self.issues.is_empty()
    }

    pub fn issues(&self) -> &[ComedyReviewIssue] {
        &self.issues
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HookCandidate {
    pub detail: String,
    pub existing_evidence: Option<Citation>,
    pub earliest_time: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "HookProposals")]
struct HookProposalsWire {
    candidates: Vec<HookCandidate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookProposalsChecked {
    _private: (),
}

/// Setup hook proposals; must pass turn-citation, timestamp, and candidate-limit checks before sampling.
///
/// ```compile_fail
/// use nekos::components::planning::drama::events::{HookProposals, HookProposalsChecked};
/// let checked: HookProposals<HookProposalsChecked> =
///     serde_json::from_str(r#"{"candidates":[]}"#).unwrap();
/// ```
/// ```compile_fail
/// use nekos::components::planning::drama::events::HookProposals;
/// fn sample_unchecked(proposals: &HookProposals) {
///     let _ = proposals.sample("seed", 1);
/// }
/// ```
/// ```compile_fail
/// use nekos::components::planning::drama::events::HookProposalsChecked;
/// let _ = HookProposalsChecked { _private: () };
/// ```
#[derive(Debug, Clone)]
pub struct HookProposals<State = Unchecked> {
    candidates: Vec<HookCandidate>,
    _state: State,
}

impl<'de> Deserialize<'de> for HookProposals<Unchecked> {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let wire = HookProposalsWire::deserialize(deserializer)?;
        Ok(Self::new(wire.candidates))
    }
}

impl Serialize for HookProposals<Unchecked> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        HookProposalsWire {
            candidates: self.candidates.clone(),
        }
        .serialize(serializer)
    }
}

impl HookProposals {
    pub fn new(candidates: Vec<HookCandidate>) -> Self {
        Self {
            candidates,
            _state: Unchecked,
        }
    }

    /// Keep the setup wire schema turn-invariant so single-session prefix caches stay reusable;
    /// `check` enforces `existing_evidence.turn ∈ target_turns` deterministically at the boundary.
    pub fn schema(candidate_count: usize) -> Result<serde_json::Value> {
        let mut schema = serde_json::to_value(schemars::schema_for!(HookProposalsWire))?;
        schema["properties"]["candidates"]["maxItems"] = candidate_count.into();
        schema["$defs"]["Citation"]["properties"]["turn"]["minimum"] = 1.into();
        Ok(schema)
    }

    pub fn check(
        self,
        target_turns: &[usize],
        committed: impl IntoIterator<Item = usize>,
        count: usize,
    ) -> Result<HookProposals<HookProposalsChecked>> {
        if self.candidates.len() > count {
            return Err(invalid(&format!(
                "setup candidate limit exceeded: maximum={count}; got={}",
                self.candidates.len()
            )));
        }
        let target_set: BTreeSet<usize> = target_turns.iter().copied().collect();
        let committed_set: BTreeSet<usize> = committed.into_iter().collect();
        let mut details = BTreeSet::new();
        let mut valid = Vec::new();
        for c in self.candidates {
            if c.detail.trim().is_empty() {
                continue;
            }
            if let Some(earliest) = &c.earliest_time
                && timestamp(earliest).is_err()
            {
                return Err(invalid(
                    "setup candidate earliest_time must be valid RFC3339",
                ));
            }
            if let Some(cite) = &c.existing_evidence {
                cite.validate_in(&committed_set)?;
                if !target_set.is_empty() && !target_set.contains(&cite.turn) {
                    return Err(invalid(&format!(
                        "setup existing_evidence.turn {} must belong to target_turns {:?}",
                        cite.turn, target_turns
                    )));
                }
            }
            if details.insert(c.detail.trim().to_owned()) {
                valid.push(c);
            }
        }
        Ok(HookProposals {
            candidates: valid,
            _state: HookProposalsChecked { _private: () },
        })
    }
}

impl HookProposals<HookProposalsChecked> {
    pub fn candidates(&self) -> &[HookCandidate] {
        &self.candidates
    }

    pub fn is_empty(&self) -> bool {
        self.candidates.is_empty()
    }

    pub fn sample(&self, seed: &str, scanned_turn: usize) -> Option<HookCandidate> {
        if self.candidates.is_empty() {
            return None;
        }
        let (index, _) = pick(
            seed,
            &format!("setup-turn-{scanned_turn}"),
            &vec![1; self.candidates.len()],
        );
        Some(self.candidates[index].clone())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Hook {
    pub id: String,
    pub proposal: HookCandidate,
    pub status: HookStatus,
    pub evidence: Vec<Citation>,
    pub ready_since: Option<usize>,
    pub payoff_backoff_until_turn: Option<usize>,
    pub payoff_miss_count: usize,
    pub created_turn: usize,
    pub created_at: String,
}
impl Hook {
    pub fn is_time_dormant(&self, committed_time: &str) -> bool {
        self.status == HookStatus::Established
            && self.proposal.earliest_time.as_deref().is_some_and(|t| {
                timestamp(t).is_ok_and(|et| timestamp(committed_time).is_ok_and(|now| now < et))
            })
    }

    pub fn record_payoff_bounce(&mut self, turn: usize, schedule: &[usize]) {
        self.payoff_miss_count = self.payoff_miss_count.saturating_add(1);
        if let Some(&step) =
            schedule.get(self.payoff_miss_count.saturating_sub(1).min(schedule.len().saturating_sub(1)))
        {
            self.payoff_backoff_until_turn = Some(turn.saturating_add(step));
        }
    }

    pub fn reset_payoff_backoff(&mut self) {
        self.payoff_miss_count = 0;
        self.payoff_backoff_until_turn = None;
    }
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
    pub hooks: Vec<Hook>,
    pub last_setup_turn: Option<usize>,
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
    hooks: Vec<Hook>,
    last_setup_turn: Option<usize>,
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
                || wish.origin_turn == 0
            {
                return Err("invalid character wish fields".into());
            }
            match wish.status {
                WishStatus::Dormant => {
                    if wish.surfaced_turn.is_some() || wish.closed_reason.is_some() {
                        return Err(
                            "dormant wish cannot have surfaced_turn or closed_reason".into()
                        );
                    }
                }
                WishStatus::Surfaced => {
                    if wish.surfaced_turn.is_none() || wish.closed_reason.is_some() {
                        return Err(
                            "surfaced wish requires surfaced_turn and null closed_reason".into(),
                        );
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
                if !w
                    .wishes
                    .iter()
                    .any(|wish| wish.id == selected.wish_id && wish.status == WishStatus::Surfaced)
                {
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
            hooks: w.hooks,
            last_setup_turn: w.last_setup_turn,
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
    pub fn active_hook_count(&self, committed_time: Option<&str>) -> usize {
        self.hooks
            .iter()
            .filter(|h| {
                h.status.is_open()
                    && committed_time.is_none_or(|now| !h.is_time_dormant(now))
            })
            .count()
    }

    pub fn scheduled_hook_count(&self, committed_time: Option<&str>) -> usize {
        let Some(now) = committed_time else {
            return 0;
        };
        self.hooks
            .iter()
            .filter(|h| h.status.is_open() && h.is_time_dormant(now))
            .count()
    }

    pub fn has_setup_capacity(&self, config: &SetupsConfig, committed_time: &str) -> bool {
        self.active_hook_count(Some(committed_time)) < config.max_active_hooks
            && self.scheduled_hook_count(Some(committed_time)) < config.max_scheduled_hooks
    }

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
        at: &str,
        turn: usize,
    ) -> Result<()> {
        self.reconcile_with(review, committed, at, turn, 5, 2, 8)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn reconcile_with(
        &mut self,
        review: &FactReview,
        committed: &[(usize, &str)],
        at: &str,
        turn: usize,
        hard_max_beats: usize,
        environment_cooldown_turns: usize,
        environment_dedup_window: usize,
    ) -> Result<()> {
        *self = self.clone().reconciled(
            review,
            committed,
            at,
            turn,
            hard_max_beats,
            environment_cooldown_turns,
            environment_dedup_window,
            2,
            2,
            &[3, 6, 12],
        )?;
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn reconciled(
        mut self,
        review: &FactReview,
        committed: &[(usize, &str)],
        at: &str,
        turn: usize,
        hard_max_beats: usize,
        environment_cooldown_turns: usize,
        environment_dedup_window: usize,
        wish_surface_cooldown_turns: usize,
        wish_max_unperformed_attempts: usize,
        payoff_backoff_schedule: &[usize],
    ) -> Result<Self> {
        self.update_hooks(review, committed, at, turn, payoff_backoff_schedule)?;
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
    fn update_hooks(
        &mut self,
        review: &FactReview,
        committed: &[(usize, &str)],
        at: &str,
        turn: usize,
        payoff_backoff_schedule: &[usize],
    ) -> Result<()> {
        let hook_ids: BTreeSet<_> = review.hooks.iter().map(|r| &r.id).collect();
        if hook_ids.len() != review.hooks.len() {
            return Err(invalid("duplicate hook update"));
        }
        let previous_selected_payoff = self.selected_payoff.as_ref().map(|p| p.hook_id.clone());
        for r in &review.hooks {
            let h = self
                .hooks
                .iter_mut()
                .find(|h| h.id == r.id)
                .ok_or_else(|| invalid("update references unknown hook"))?;
            if !h.status.is_open() {
                return Err(invalid("closed hook cannot be reviewed again"));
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
            let mut added_evidence = false;
            for citation in &r.evidence {
                if !h.evidence.contains(citation) {
                    h.evidence.push(citation.clone());
                    added_evidence = true;
                }
            }
            if r.status == HookStatus::Ready {
                h.ready_since.get_or_insert(turn);
            } else if r.status == HookStatus::Established {
                h.ready_since = None;
            }
            if added_evidence
                && previous_selected_payoff.as_deref() != Some(h.id.as_str())
                && h.status.is_open()
            {
                h.reset_payoff_backoff();
            }
        }
        // If a selected payoff was handed to Writer on the previous turn and was not recovered
        // or invalidated, apply stepped backoff so it cannot loop every turn.
        if let Some(hook_id) = previous_selected_payoff
            && let Some(hook) = self.hooks.iter_mut().find(|h| h.id == hook_id)
            && hook.status.is_open()
        {
            hook.record_payoff_bounce(turn, payoff_backoff_schedule);
        }
        // Expire any proposed optional_setup from an earlier turn that was not planted in prose.
        for hook in &mut self.hooks {
            if hook.status == HookStatus::Proposed && hook.created_turn < turn {
                hook.status = HookStatus::Invalidated;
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
                if r.id != gag.id {
                    return Err(invalid("running_gag review id mismatch"));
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
                        let end_reason = if r.closed_in_narrative {
                            "closed_in_narrative"
                        } else if gag.pending_resolution {
                            "resolved"
                        } else {
                            "hard_max_beats"
                        };
                        gag.pending_resolution = false;
                        gag.status = RunningGagStatus::Resolved;
                        gag.end_reason = Some(end_reason.into());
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
                        gag.end_reason = Some("unperformed".into());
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
                        wish.closed_reason = Some("多次浮现均未在正文中采纳，自动过期".into());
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
            .min_by_key(|h| (h.payoff_miss_count, h.ready_since, h.created_turn, &h.id))
    }
    pub fn record_payoff_bounce(&mut self, hook_id: &str, turn: usize, schedule: &[usize]) {
        if let Some(hook) = self.hooks.iter_mut().find(|h| h.id == hook_id) {
            hook.record_payoff_bounce(turn, schedule);
        }
    }
    pub fn accept_prewarmed_setup(
        &mut self,
        scanned_turn: usize,
        scanned_at: &str,
        proposal: Option<HookCandidate>,
        turn: usize,
    ) -> Result<()> {
        if let Some(proposal) = proposal {
            timestamp(scanned_at)?;
            let evidence: Vec<_> = proposal.existing_evidence.clone().into_iter().collect();
            let id = format!("hook-t{scanned_turn}-{turn}");
            if self.hooks.iter().any(|h| h.id == id) {
                return Err(invalid("duplicate prewarmed setup hook id"));
            }
            self.hooks.push(Hook {
                id,
                status: if evidence.is_empty() {
                    HookStatus::Proposed
                } else {
                    HookStatus::Established
                },
                evidence,
                proposal,
                ready_since: None,
                payoff_backoff_until_turn: None,
                payoff_miss_count: 0,
                created_turn: turn,
                created_at: scanned_at.to_owned(),
            });
        }
        self.last_setup_turn = Some(scanned_turn);
        Ok(())
    }

    pub fn accept_hooks(
        &mut self,
        proposals: &HookProposals<HookProposalsChecked>,
        scanned_turn: usize,
        seed: &str,
        turn: usize,
        at: &str,
    ) -> Result<()> {
        let picked = proposals.sample(seed, scanned_turn);
        self.accept_prewarmed_setup(scanned_turn, at, picked, turn)
    }
}

impl Serialize for ComedyReview<ComedyReviewChecked> {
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
        let mut state = serializer.serialize_struct("CreativeStateWire", 20)?;
        state.serialize_field("proposal_rejections", &self.proposal_rejections)?;
        state.serialize_field("hooks", &self.hooks)?;
        state.serialize_field("last_setup_turn", &self.last_setup_turn)?;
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
        let review = serde_json::from_value::<ComedyReview>(accepted.clone())
            .unwrap()
            .check()
            .unwrap();
        assert!(!review.requires_revision());
        assert_eq!(serde_json::to_value(review).unwrap(), accepted);
        assert!(
            serde_json::from_value::<ComedyReview>(json!({"requires_revision":true,"issues":[]}))
                .unwrap()
                .check()
                .is_err()
        );
        let revised = json!({"requires_revision":true,"issues":[{"actor":"a","issue":"contradiction","required_change":"repair"}]});
        let review = serde_json::from_value::<ComedyReview>(revised.clone())
            .unwrap()
            .check()
            .unwrap();
        assert!(review.requires_revision());
        assert_eq!(serde_json::to_value(review).unwrap(), revised);
    }

    #[test]
    fn payoff_wire_preserves_pair_and_rejects_partial_selection() {
        let mut wire = serde_json::to_value(CreativeState::default()).unwrap();
        wire["selected_payoff"] = json!("hook");
        assert!(serde_json::from_value::<CreativeState>(wire.clone()).is_err());
        wire["payoff_opening"] = json!({"cue":"begin","actors":["a"],"selection_actors":["a"]});
        let state: CreativeState = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(state.selected_payoff.as_ref().unwrap().hook_id, "hook");
        assert_eq!(serde_json::to_value(state).unwrap(), wire);
        let mut legacy_beginning = wire.clone();
        legacy_beginning["payoff_opening"] =
            json!({"beginning":"begin","actors":["a"],"selection_actors":["a"]});
        assert!(serde_json::from_value::<CreativeState>(legacy_beginning).is_err());
        let mut legacy_new_details = wire.clone();
        legacy_new_details["payoff_opening"] =
            json!({"cue":"begin","new_details":[],"actors":["a"],"selection_actors":["a"]});
        assert!(serde_json::from_value::<CreativeState>(legacy_new_details).is_err());
        wire["selected_payoff"] = json!(null);
        assert!(serde_json::from_value::<CreativeState>(wire).is_err());
    }

    #[test]
    fn turn_tone_verdict_enforces_strict_tone_category_schema() {
        let valid_riff = json!({
            "tone_category": "riffable"
        });
        let verdict: TurnToneVerdict = serde_json::from_value(valid_riff).unwrap();
        assert_eq!(verdict.tone_category, TurnToneCategory::Riffable);
        assert!(verdict.tone_category.allows_reactive_comedy());
        assert!(verdict.tone_category.allows_facet_comedy());
        assert!(verdict.tone_category.blocks_environment());
        assert!(verdict.tone_category.blocks_wish());

        let valid_banter: TurnToneVerdict =
            serde_json::from_value(json!({"tone_category": "light_banter"})).unwrap();
        assert_eq!(valid_banter.tone_category, TurnToneCategory::LightBanter);
        assert!(!valid_banter.tone_category.allows_reactive_comedy());
        assert!(valid_banter.tone_category.allows_facet_comedy());
        assert!(valid_banter.tone_category.blocks_environment());
        assert!(valid_banter.tone_category.blocks_wish());

        let valid_comfort: TurnToneVerdict =
            serde_json::from_value(json!({"tone_category": "quiet_comfort"})).unwrap();
        assert!(!valid_comfort.tone_category.allows_reactive_comedy());
        assert!(!valid_comfort.tone_category.allows_facet_comedy());
        assert!(!valid_comfort.tone_category.blocks_environment());
        assert!(!valid_comfort.tone_category.blocks_wish());

        let valid_intimacy: TurnToneVerdict =
            serde_json::from_value(json!({"tone_category": "romantic_intimacy"})).unwrap();
        assert!(!valid_intimacy.tone_category.allows_reactive_comedy());
        assert!(!valid_intimacy.tone_category.allows_facet_comedy());
        assert!(valid_intimacy.tone_category.blocks_environment());
        assert!(valid_intimacy.tone_category.blocks_wish());

        let valid_serious: TurnToneVerdict =
            serde_json::from_value(json!({"tone_category": "serious_coordination"})).unwrap();
        assert!(!valid_serious.tone_category.allows_reactive_comedy());
        assert!(!valid_serious.tone_category.allows_facet_comedy());
        assert!(valid_serious.tone_category.blocks_environment());
        assert!(valid_serious.tone_category.blocks_wish());

        let valid_routine: TurnToneVerdict =
            serde_json::from_value(json!({"tone_category": "routine_neutral"})).unwrap();
        assert!(!valid_routine.tone_category.allows_reactive_comedy());
        assert!(valid_routine.tone_category.allows_facet_comedy());
        assert!(!valid_routine.tone_category.blocks_environment());
        assert!(!valid_routine.tone_category.blocks_wish());

        for invalid in [
            json!({"should_trigger": true, "tone_category": "riffable"}),
            json!({"tone_category": "unknown_tone"}),
            json!({"tone_category": "routine_neutral", "extra": 1}),
            json!({}),
        ] {
            assert!(
                serde_json::from_value::<TurnToneVerdict>(invalid).is_err(),
                "invalid TurnToneVerdict must fail"
            );
        }
    }

    #[test]
    fn reconcile_with_clears_reactive_review_and_discards_unperformed_proposed_gag() {
        let mut state = CreativeState {
            pending_reactive_review: true,
            ..Default::default()
        };
        let review = FactReview {
            reactive_performed: Some(true),
            ..Default::default()
        };
        state
            .reconcile_with(&review, &[], "2026-01-01T00:00:00Z", 1, 5, 2, 8)
            .unwrap();
        assert!(!state.pending_reactive_review);

        state
            .reconcile_with(
                &FactReview::default(),
                &[],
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
            }),
            ..Default::default()
        };
        state
            .reconcile_with(&review_fail, &[], "2026-01-01T00:02:00Z", 3, 5, 2, 8)
            .unwrap();
        assert!(state.running_gag.is_none());
        assert!(state.ended_running_gags.is_empty());
    }

    #[test]
    fn reconcile_with_advances_and_resolves_running_gag() {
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
            }),
            ..Default::default()
        };
        state
            .reconcile_with(
                &beat1,
                &[(4, "she delivered quoted beat 1")],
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
            }),
            ..Default::default()
        };
        state
            .reconcile_with(
                &beat2_close,
                &[(5, "she delivered quoted beat 2")],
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

    #[test]
    fn reconcile_with_enforces_pending_beat_presence_and_gag_id_at_boundary() {
        let mut clean = CreativeState::default();
        for unexpected in [
            FactReview {
                reactive_performed: Some(false),
                ..Default::default()
            },
            FactReview {
                environment_performed: Some(false),
                ..Default::default()
            },
            FactReview {
                wish_performed: Some(false),
                ..Default::default()
            },
            FactReview {
                running_gag: Some(RunningGagReview {
                    id: "gag-x".into(),
                    performed: false,
                    beat_summary: None,
                    closed_in_narrative: false,
                    evidence: vec![],
                }),
                ..Default::default()
            },
        ] {
            assert!(
                clean
                    .reconcile_with(&unexpected, &[], "2026-01-01T00:00:00Z", 1, 5, 2, 8)
                    .is_err()
            );
        }

        let mut pending_gag = CreativeState {
            running_gag: Some(RunningGag {
                id: "gag-expected".into(),
                origin: RunningGagOrigin::FacetComedy,
                premise: "p".into(),
                actors: vec!["a".into()],
                current_beat: 0,
                prior_beats: vec![],
                pending_beat_review: true,
                pending_resolution: false,
                status: RunningGagStatus::Proposed,
                end_reason: None,
                source_turn: 1,
            }),
            ..Default::default()
        };
        assert!(
            pending_gag
                .reconcile_with(&FactReview::default(), &[], "2026-01-01T00:01:00Z", 2, 5, 2, 8)
                .is_err()
        );
        let wrong_id = FactReview {
            running_gag: Some(RunningGagReview {
                id: "gag-wrong".into(),
                performed: false,
                beat_summary: None,
                closed_in_narrative: false,
                evidence: vec![],
            }),
            ..Default::default()
        };
        assert!(
            pending_gag
                .reconcile_with(&wrong_id, &[], "2026-01-01T00:01:00Z", 2, 5, 2, 8)
                .is_err()
        );
    }

    #[test]
    fn unpromoted_proposed_hooks_expire_on_next_turn_and_setup_schema_binds_target_turns() {
        let mut state = CreativeState::default();
        let proposals = HookProposals::new(vec![HookCandidate {
            detail: "碗底还剩蜜香蛋奶液".into(),
            existing_evidence: None,
            earliest_time: None,
        }])
        .check(&[12], [12], 5)
        .unwrap();
        state
            .accept_hooks(&proposals, 12, "seed", 13, "2026-09-04T06:28:00+09:00")
            .unwrap();
        assert_eq!(state.last_setup_turn, Some(12));
        assert_eq!(state.hooks.len(), 1);
        assert_eq!(state.hooks[0].status, HookStatus::Proposed);
        assert_eq!(state.hooks[0].created_at, "2026-09-04T06:28:00+09:00");

        // Turn 14 review omits the unplanted proposed hook -> auto-invalidated.
        state
            .reconcile(
                &FactReview::default(),
                &[(13, "turn 13 did not plant it")],
                "2026-09-04T06:30:00+09:00",
                14,
            )
            .unwrap();
        assert_eq!(state.hooks[0].status, HookStatus::Invalidated);
        assert_eq!(state.active_hook_count(Some("2026-09-04T06:30:00+09:00")), 0);

        // Setup schema stays turn-invariant for cache reuse; semantic sampling rejects older turns.
        let schema = HookProposals::schema(5).unwrap();
        assert!(
            schema["$defs"]["Citation"]["properties"]["turn"]
                .get("enum")
                .is_none()
        );
        assert_eq!(
            schema["$defs"]["Citation"]["properties"]["turn"]["minimum"],
            json!(1)
        );
        let bad = HookProposals::new(vec![HookCandidate {
            detail: "older turn detail".into(),
            existing_evidence: Some(Citation { turn: 12 }),
            earliest_time: None,
        }]);
        assert!(bad.check(&[14], [12, 14], 5).is_err());
    }

    fn sample_wire_comedy_opening() -> ComedyOpening {
        ComedyOpening {
            mode: ComedyBeatMode::Closing,
            buildup: "巧克力把菜单看反了，盯着甜品页一路认真研究".into(),
            punch: "巧克力理直气壮要点一份热冰沙".into(),
            aftershock: Some("香草默默把菜单正过来提醒她别把冰块煮化".into()),
            actors: vec!["巧克力".into(), "香草".into()],
            selection_actors: vec![],
            unresolved: None,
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

        // Unknown fields (including legacy comic_mechanism and setup/foil_or_ally/key_line) must fail.
        let mut with_unknown = beat_wire.clone();
        with_unknown["unexpected"] = json!(123);
        assert!(serde_json::from_value::<SelectedComedyBeat>(with_unknown).is_err());

        let mut with_legacy_mech = beat_wire.clone();
        with_legacy_mech["opening"]["comic_mechanism"] = json!("legacy");
        assert!(serde_json::from_value::<SelectedComedyBeat>(with_legacy_mech).is_err());

        let mut with_legacy_key_line = beat_wire.clone();
        with_legacy_key_line["opening"]["key_line"] = json!("legacy");
        assert!(serde_json::from_value::<SelectedComedyBeat>(with_legacy_key_line).is_err());

        let mut with_legacy_new_details = beat_wire.clone();
        with_legacy_new_details["opening"]["new_details"] = json!([]);
        assert!(serde_json::from_value::<SelectedComedyBeat>(with_legacy_new_details).is_err());

        // Closing mode must omit unresolved; volley mode must require non-blank unresolved.
        let mut closing_with_unresolved = beat_wire.clone();
        closing_with_unresolved["opening"]["unresolved"] = json!("不应存在");
        assert!(serde_json::from_value::<SelectedComedyBeat>(closing_with_unresolved).is_err());

        let mut volley_without_unresolved = beat_wire.clone();
        volley_without_unresolved["opening"]["mode"] = json!("volley");
        volley_without_unresolved["opening"]["unresolved"] = json!(null);
        assert!(serde_json::from_value::<SelectedComedyBeat>(volley_without_unresolved).is_err());

        let mut volley_blank_unresolved = beat_wire.clone();
        volley_blank_unresolved["opening"]["mode"] = json!("volley");
        volley_blank_unresolved["opening"]["unresolved"] = json!("   ");
        assert!(serde_json::from_value::<SelectedComedyBeat>(volley_blank_unresolved).is_err());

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
        assert_eq!(PlanningState::decode(&raw).unwrap().as_state(), &ps);
    }

    #[test]
    fn planning_state_comedy_escalation_running_gags_and_rejections_round_trip() {
        use crate::components::planning::proposals::{
            Proposal, ProposalContent, ProposalRejection, RejectionRecord, RejectionScope,
        };
        use crate::components::planning::state::PlanningState;

        let mut opening = sample_wire_comedy_opening();
        opening.mode = ComedyBeatMode::Volley;
        opening.unresolved = Some("香草怎么接话".into());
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
        assert_eq!(PlanningState::decode(&raw).unwrap().as_state(), &ps);
    }

    #[test]
    fn payoff_accepts_tea_care_initiator_without_a_facet_draw_and_checks_participants() {
        let foreground = vec!["红豆".into(), "嘉祥".into()];
        let mut opening = Opening {
            cue: "红豆拿起煎茶壶问嘉祥要不要续杯".into(),
            actors: foreground.clone(),
            selection_actors: vec!["红豆".into()],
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
        opening.cue = "*拿起茶壶*问续杯".into();
        assert!(!opening.validate_payoff(&foreground));
        opening.cue.clear();
        assert!(!opening.validate_payoff(&foreground));
    }

    #[test]
    fn reactive_comedy_and_escalation_require_instructions_when_enabled_and_bound_candidates() {
        let history = HistoryPolicy::compact(65_000, 8).unwrap();
        let mut reactive = ReactiveComedyConfig {
            enabled: true,
            probability: 0.5,
            candidate_count: 1,
            history,
            timeout_seconds: 60,
            instructions: "   ".into(),
        };
        assert!(reactive.validate().is_err());
        reactive.enabled = false;
        assert!(reactive.validate().is_ok());
        reactive.candidate_count = 21;
        assert!(reactive.validate().is_err());
        reactive.enabled = true;
        reactive.candidate_count = 20;
        reactive.instructions = "non-empty".into();
        assert!(reactive.validate().is_ok());

        let mut escalation = ComedyEscalationConfig {
            enabled: true,
            soft_beats: 3,
            hard_max_beats: 5,
            history,
            timeout_seconds: 60,
            instructions: " \t ".into(),
        };
        assert!(escalation.validate().is_err());
        escalation.enabled = false;
        assert!(escalation.validate().is_ok());
        escalation.enabled = true;
        escalation.instructions = "non-empty".into();
        assert!(escalation.validate().is_ok());
    }
}
