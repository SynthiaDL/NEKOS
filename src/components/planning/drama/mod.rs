//! Local dramatic casting and independent facet draws; models report facts, not plots.
use crate::components::error::Error;
use crate::components::error::Result;
pub mod events;
pub mod realization;
pub mod time;
pub mod topology;
use std::collections::{BTreeMap, BTreeSet};

use rand::{Rng, SeedableRng, rngs::StdRng};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

fn invalid(message: &str) -> Error {
    Error::InvalidModelOutput(format!("drama designer: {message}"))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InterventionConfig {
    pub activity_coupling: ActivityCouplingConfig,
    /// Actual appearance feedback for dramatic casting.
    pub diversity: DiversityConfig,
    pub window: usize,
    pub minimum_samples: usize,
    pub persona_pressure: f64,
    pub cooldown_turns: usize,
    /// How long recognized activities typically last; governs leaving and approaching.
    pub activity_time: crate::components::planning::drama::time::ActivityTimeConfig,
    /// At most this many NPCs hold creative directions at once.
    pub max_direction_actors: usize,
    /// Optional reproducible evaluation seed; normal play uses the session boundary.
    pub sampling_seed: Option<String>,
    /// Chance (per mille) of pairing two bystanders of one scene into co-commentary when the
    /// latest turn left one commenting alone; 0 disables `Pair`.
    pub co_observe_permille: u64,
}

impl Default for InterventionConfig {
    fn default() -> Self {
        Self {
            activity_coupling: ActivityCouplingConfig::default(),
            diversity: DiversityConfig::default(),
            window: 8,
            minimum_samples: 3,
            persona_pressure: 2.0,
            cooldown_turns: 2,
            activity_time: crate::components::planning::drama::time::ActivityTimeConfig::default(),
            max_direction_actors: 4,
            sampling_seed: None,
            co_observe_permille: 0,
        }
    }
}

impl InterventionConfig {
    fn validate(&self) -> Result<()> {
        let d = &self.diversity;
        if d.appearance_window == 0
            || d.appearance_window > 1000
            || d.miss_bonus_step > 1000
            || d.miss_bonus_cap > 10000
            || d.appearance_penalty > 1000
        {
            return Err(invalid("invalid diversity configuration"));
        }
        if self.minimum_samples == 0
            || self.minimum_samples > self.window
            || self.window > 1000
            || self.max_direction_actors == 0
            || self.co_observe_permille > 1000
            || [self.persona_pressure]
                .iter()
                .any(|p| !p.is_finite() || *p < 0.0)
        {
            return Err(invalid("invalid intervention configuration"));
        }
        Ok(())
    }
}

/// Experimental gate: judge current coordination before any local casting.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ActivityCouplingConfig {
    pub enabled: bool,
    pub instructions: String,
    pub verbal_facets: Vec<String>,
}
impl Default for ActivityCouplingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            instructions: include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/prompts/nekopara-activity-coupling.md"
            ))
            .into(),
            verbal_facets: vec![],
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ActivityCoupling {
    pub current_step: String,
    pub strong_coupling: bool,
}
impl ActivityCoupling {
    pub fn validate(&self) -> Result<()> {
        if self.current_step.trim().is_empty() {
            return Err(invalid("activity coupling requires a current step"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Repetition {
    MostlyRepeating,
    MostlyChanging,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Metrics {
    /// One assessment per NPC; repetition doubles actor weight without restricting eligibility.
    pub actors: Vec<ActorMetrics>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ActorMetrics {
    pub actor: String,
    pub persona_facets: Repetition,
    /// Committed-window turn references supporting the per-actor comparison.
    pub evidence: Vec<MetricEvidence>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MetricEvidence {
    pub turn: usize,
}

impl ActorMetrics {
    fn repeating(&self) -> bool {
        self.persona_facets == Repetition::MostlyRepeating
    }
}

/// Editorial constraint, independent of the current model assessment.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Impact {
    SingleOrMultiBeat,
    MultiBeatOnly,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiversityConfig {
    pub appearance_window: usize,
    pub miss_bonus_step: u64,
    pub miss_bonus_cap: u64,
    pub appearance_penalty: u64,
}
impl Default for DiversityConfig {
    fn default() -> Self {
        Self {
            appearance_window: 8,
            miss_bonus_step: 250,
            miss_bonus_cap: 2000,
            appearance_penalty: 2,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Appearance {
    pub actor: String,
    pub facet_id: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AppearanceBatch {
    pub turn: usize,
    pub facets: Vec<Appearance>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct InterventionAssessment {
    #[serde(default)]
    pub characterizations: Vec<String>,
    pub metrics: Option<Metrics>,
    pub reviews: Vec<Review>,
    pub eligibility: Vec<Eligibility>,
    pub block_new_reason: Option<String>,
    pub facts: crate::components::planning::drama::events::FactReview,
    pub topology_turns: Vec<crate::components::planning::drama::topology::Turn>,
    pub required_actors: Vec<crate::components::planning::drama::topology::RequiredActor>,
    #[serde(default)]
    pub pending_requests: Vec<crate::components::planning::drama::topology::PendingRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Direction {
    #[serde(rename = "episode")]
    pub core: DirectionCore,
    pub topology_allocation: bool,
    pub opening: Option<crate::components::planning::drama::events::Opening>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PendingAllocation {
    pub direction: Direction,
    pub eligibility: Vec<Eligibility>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExitKind {
    Completed,
    Paused,
    Interrupted,
    Superseded,
}

/// What an NPC may do on her own initiative this beat; see `DramaState::draw_departure_permissions`.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct DeparturePermission {
    pub turn_away: bool,
    pub leave_scene: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Replacement {
    pub actor: String,
    pub episode_id: String,
    /// `holder` or `required_counterpart` in the replaced direction.
    pub role: String,
    /// The new direction that took her.
    #[serde(rename = "by")]
    pub replacement_direction_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RetiredDirection {
    pub direction: Direction,
    pub exit: ExitKind,
    pub turn: usize,
    pub reason: String,
}

/// Independent dramatic lifecycle, persisted with committed world state.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct DramaState {
    /// Recomputed at each boundary; stored at the current boundary.
    pub activity_coupling: Option<ActivityCoupling>,
    pub topology: crate::components::planning::drama::topology::State,
    pub creative: crate::components::planning::drama::events::CreativeState,
    pub pending_allocation: Option<PendingAllocation>,
    pub appearances: Vec<AppearanceBatch>,
    #[serde(rename = "appearances_through")]
    pub appearances_through_turn: usize,
    pub missed_facets: BTreeMap<String, BTreeMap<String, u64>>,
    pub pressure: f64,
    pub cooldown_remaining: usize,
    /// Live creative directions in creation order. Each NPC belongs to at most one, as a
    /// selection actor or a required counterpart.
    pub directions: Vec<Direction>,
    /// Committed time of the previous draw; activity hazards cover the interval since.
    pub decided_at: Option<String>,
    /// NPCs whose old emphasis a new direction replaced in the latest draw.
    pub replaced: Vec<Replacement>,
    #[serde(rename = "history")]
    pub cast_history: Vec<Vec<String>>,
    pub facet_history: BTreeMap<String, Vec<String>>,
    pub ended: Vec<RetiredDirection>,
    pub window_turns: Vec<usize>,
    pub metrics: Option<Metrics>,
    pub protected_actors: BTreeSet<String>,
    pub last_trace: Option<serde_json::Value>,
}

mod advance;
pub mod brief;
mod casting;
mod lifecycle;
pub use lifecycle::{DirectionReview, ReviewChecked, ReviewPending};
pub mod projection;
mod schedule;
mod trace;
pub mod validate;
pub use advance::DramaAdvanceContext;
use trace::DramaTrace;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Facet {
    pub id: String,
    pub characters: Vec<String>,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundary: Option<String>,
    pub impact: Impact,
    pub planner_interruptible: bool,
    pub profiles: Vec<crate::components::planning::drama::realization::Profile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DramaConfigData {
    #[serde(
        default,
        skip_serializing_if = "crate::components::planning::characterization::Config::is_disabled"
    )]
    characterizations: crate::components::planning::characterization::Config,
    #[serde(default)]
    event_designer: crate::components::planning::drama::events::CreativePlanningConfig,
    #[serde(default)]
    intervention: InterventionConfig,
    enabled: bool,
    facets: Vec<Facet>,
    turn_pressure: f64,
    minute_cap: f64,
    minutes_per_pressure: f64,
    probability_divisor: f64,
    actor_history_window: usize,
    facet_history_window: usize,
    cast_size_weights: [u32; 3],
}

/// Configuration transitions from editable input to an immutable roster-bound value.
/// Checked snapshots share immutable storage; editing requires dropping the roster proof.
/// ```compile_fail
/// use nekos::components::planning::drama::{DramaConfig, ConfigChecked};
/// fn edit(mut checked: DramaConfig<ConfigChecked>) { checked.intervention_mut(); }
/// ```
#[derive(Debug, Clone)]
pub struct DramaConfig<State = crate::contracts::state::Unchecked> {
    config: std::sync::Arc<DramaConfigData>,
    state: State,
}
#[derive(Debug, Clone)]
pub struct ConfigChecked {
    characters: std::sync::Arc<[String]>,
}
impl<State> Serialize for DramaConfig<State> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        self.config.serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for DramaConfig {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        DramaConfigData::deserialize(deserializer).map(Into::into)
    }
}
impl From<DramaConfigData> for DramaConfig {
    fn from(config: DramaConfigData) -> Self {
        Self {
            config: std::sync::Arc::new(config),
            state: crate::contracts::state::Unchecked,
        }
    }
}
impl DramaConfig<ConfigChecked> {
    /// Discard the roster-bound proof before editing configuration.
    pub fn into_unchecked(self) -> DramaConfig {
        DramaConfig {
            config: self.config,
            state: crate::contracts::state::Unchecked,
        }
    }
    pub fn characterizations(&self) -> &crate::components::planning::characterization::Config {
        &self.config.characterizations
    }
    pub fn event_designer(
        &self,
    ) -> &crate::components::planning::drama::events::CreativePlanningConfig {
        &self.config.event_designer
    }
    pub fn intervention(&self) -> &InterventionConfig {
        &self.config.intervention
    }
    pub fn enabled(&self) -> &bool {
        &self.config.enabled
    }
    pub fn facets(&self) -> &Vec<Facet> {
        &self.config.facets
    }
    pub fn turn_pressure(&self) -> &f64 {
        &self.config.turn_pressure
    }
    pub fn minute_cap(&self) -> &f64 {
        &self.config.minute_cap
    }
    pub fn minutes_per_pressure(&self) -> &f64 {
        &self.config.minutes_per_pressure
    }
    pub fn probability_divisor(&self) -> &f64 {
        &self.config.probability_divisor
    }
    pub fn actor_history_window(&self) -> &usize {
        &self.config.actor_history_window
    }
    pub fn facet_history_window(&self) -> &usize {
        &self.config.facet_history_window
    }
    pub fn cast_size_weights(&self) -> &[u32; 3] {
        &self.config.cast_size_weights
    }

    pub fn characters(&self) -> &[String] {
        &self.state.characters
    }
}
impl DramaConfig {
    #[expect(
        clippy::too_many_arguments,
        reason = "all independent configuration inputs are explicit"
    )]
    pub fn new(
        characterizations: crate::components::planning::characterization::Config,
        event_designer: crate::components::planning::drama::events::CreativePlanningConfig,
        intervention: InterventionConfig,
        enabled: bool,
        facets: Vec<Facet>,
        turn_pressure: f64,
        minute_cap: f64,
        minutes_per_pressure: f64,
        probability_divisor: f64,
        actor_history_window: usize,
        facet_history_window: usize,
        cast_size_weights: [u32; 3],
    ) -> Self {
        DramaConfigData {
            characterizations,
            event_designer,
            intervention,
            enabled,
            facets,
            turn_pressure,
            minute_cap,
            minutes_per_pressure,
            probability_divisor,
            actor_history_window,
            facet_history_window,
            cast_size_weights,
        }
        .into()
    }
    pub fn characterizations(&self) -> &crate::components::planning::characterization::Config {
        &self.config.characterizations
    }
    pub fn characterizations_mut(
        &mut self,
    ) -> &mut crate::components::planning::characterization::Config {
        &mut std::sync::Arc::make_mut(&mut self.config).characterizations
    }
    pub fn event_designer(
        &self,
    ) -> &crate::components::planning::drama::events::CreativePlanningConfig {
        &self.config.event_designer
    }
    pub fn event_designer_mut(
        &mut self,
    ) -> &mut crate::components::planning::drama::events::CreativePlanningConfig {
        &mut std::sync::Arc::make_mut(&mut self.config).event_designer
    }
    pub fn intervention(&self) -> &InterventionConfig {
        &self.config.intervention
    }
    pub fn intervention_mut(&mut self) -> &mut InterventionConfig {
        &mut std::sync::Arc::make_mut(&mut self.config).intervention
    }
    pub fn enabled(&self) -> &bool {
        &self.config.enabled
    }
    pub fn enabled_mut(&mut self) -> &mut bool {
        &mut std::sync::Arc::make_mut(&mut self.config).enabled
    }
    pub fn facets(&self) -> &Vec<Facet> {
        &self.config.facets
    }
    pub fn facets_mut(&mut self) -> &mut Vec<Facet> {
        &mut std::sync::Arc::make_mut(&mut self.config).facets
    }
    pub fn turn_pressure(&self) -> &f64 {
        &self.config.turn_pressure
    }
    pub fn turn_pressure_mut(&mut self) -> &mut f64 {
        &mut std::sync::Arc::make_mut(&mut self.config).turn_pressure
    }
    pub fn minute_cap(&self) -> &f64 {
        &self.config.minute_cap
    }
    pub fn minute_cap_mut(&mut self) -> &mut f64 {
        &mut std::sync::Arc::make_mut(&mut self.config).minute_cap
    }
    pub fn minutes_per_pressure(&self) -> &f64 {
        &self.config.minutes_per_pressure
    }
    pub fn minutes_per_pressure_mut(&mut self) -> &mut f64 {
        &mut std::sync::Arc::make_mut(&mut self.config).minutes_per_pressure
    }
    pub fn probability_divisor(&self) -> &f64 {
        &self.config.probability_divisor
    }
    pub fn probability_divisor_mut(&mut self) -> &mut f64 {
        &mut std::sync::Arc::make_mut(&mut self.config).probability_divisor
    }
    pub fn actor_history_window(&self) -> &usize {
        &self.config.actor_history_window
    }
    pub fn actor_history_window_mut(&mut self) -> &mut usize {
        &mut std::sync::Arc::make_mut(&mut self.config).actor_history_window
    }
    pub fn facet_history_window(&self) -> &usize {
        &self.config.facet_history_window
    }
    pub fn facet_history_window_mut(&mut self) -> &mut usize {
        &mut std::sync::Arc::make_mut(&mut self.config).facet_history_window
    }
    pub fn cast_size_weights(&self) -> &[u32; 3] {
        &self.config.cast_size_weights
    }
    pub fn cast_size_weights_mut(&mut self) -> &mut [u32; 3] {
        &mut std::sync::Arc::make_mut(&mut self.config).cast_size_weights
    }

    pub fn check(self, characters: &[String]) -> Result<DramaConfig<ConfigChecked>> {
        if characters.is_empty()
            || characters.iter().any(|c| c.trim().is_empty())
            || characters.iter().collect::<BTreeSet<_>>().len() != characters.len()
        {
            return Err(invalid("characters require unique nonempty names"));
        }
        self.config.validate(characters)?;
        Ok(DramaConfig {
            config: self.config,
            state: ConfigChecked {
                characters: characters.into(),
            },
        })
    }
}
impl DramaConfigData {
    fn validate(&self, characters: &[String]) -> Result<()> {
        self.characterizations.validate(&self.facets, characters)?;
        for c in [
            &self.event_designer.opening,
            &self.event_designer.setups,
            &self.event_designer.payoff,
            &self.event_designer.review,
            &self.event_designer.revision,
        ] {
            if c.candidate_count == 0
                || c.candidate_count > 20
                || c.recent_events == 0
                || c.recent_events > 1000
                || c.history_window == 0
                || c.history_window > 1000
                || c.timeout_seconds == 0
                || c.instructions.trim().is_empty()
            {
                return Err(invalid("invalid event designer function configuration"));
            }
        }
        if self.event_designer.review.candidate_count != 1
            || self.event_designer.revision.candidate_count != 1
        {
            return Err(invalid(
                "review and revision operate on exactly one selected opening",
            ));
        }
        self.intervention.validate()?;
        let gate = &self.intervention.activity_coupling;
        if gate.enabled {
            let unique: BTreeSet<_> = gate.verbal_facets.iter().collect();
            if gate.instructions.trim().is_empty()
                || unique.len() != gate.verbal_facets.len()
                || gate.verbal_facets.iter().any(|id| {
                    !self.facets.iter().any(|f| {
                        &f.id == id
                            && f.impact != Impact::MultiBeatOnly
                            && f.profiles.iter().any(|p| {
                                p.scale == crate::components::planning::drama::realization::Scale::SingleBeat
                            })
                    })
                })
            {
                return Err(invalid(
                    "invalid activity coupling instructions or verbal facet subset",
                ));
            }
        }
        if !self.turn_pressure.is_finite()
            || self.turn_pressure < 0.0
            || !self.minute_cap.is_finite()
            || self.minute_cap < 0.0
            || !self.minutes_per_pressure.is_finite()
            || self.minutes_per_pressure <= 0.0
            || !self.probability_divisor.is_finite()
            || self.probability_divisor <= 0.0
            || self.actor_history_window == 0
            || self.facet_history_window == 0
            || self.actor_history_window > 1000
            || self.facet_history_window > 1000
            || self
                .cast_size_weights
                .iter()
                .map(|v| u64::from(*v))
                .sum::<u64>()
                == 0
        {
            return Err(invalid("invalid sampling configuration"));
        }
        self.validate_facets(characters)
    }

    fn validate_facets(&self, characters: &[String]) -> Result<()> {
        let mut ids = BTreeSet::new();
        for f in &self.facets {
            let mut scales = BTreeMap::new();
            for p in &f.profiles {
                if (f.impact == Impact::MultiBeatOnly
                    && p.scale != crate::components::planning::drama::realization::Scale::MultiBeat)
                    || p.scale_weight == 0
                    || p.relation_weight == 0
                    || scales
                        .insert(p.scale, p.scale_weight)
                        .is_some_and(|w| w != p.scale_weight)
                    || matches!(&p.target, crate::components::planning::drama::realization::Target::Specific(name) if !characters.contains(name))
                {
                    return Err(invalid(
                        "invalid or inconsistent realization profile weights/target",
                    ));
                }
            }
            if f.id.trim().is_empty()
                || !ids.insert(&f.id)
                || f.characters.is_empty()
                || f.characters.iter().any(|c| !characters.contains(c))
                || f.profiles.is_empty()
                || f.description.trim().is_empty()
                || f.boundary.as_ref().is_some_and(|s| s.trim().is_empty())
            {
                return Err(invalid("invalid facet catalog or character"));
            }
        }
        if self.facets.is_empty() {
            return Err(invalid("empty facet catalog"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pending,
    Active,
    Paused,
    Waiting,
    Completed,
    Interrupted,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub actor: String,
    pub facet_id: String,
    pub realized: bool,
    /// Committed turn number, or null when reporting only the current explicit input.
    pub turn: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Review {
    pub episode_id: String,
    pub status: Status,
    /// New evidence only; omitted actor/facet pairs retain their stored evidence.
    pub evidence: Vec<Evidence>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Exclusion {
    pub facet_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Eligibility {
    pub actor: String,
    /// Can act on her own initiative in the committed scene.
    pub available: bool,
    /// Only explicit incompatibilities; not a model-selected shortlist.
    pub exclusions: Vec<Exclusion>,
    /// Facets still driving the actor, not all facets ever observed.
    pub active_facets: Vec<ActiveFacet>,
    /// Program-filled: in the final foreground, so others may approach her even when she
    /// cannot act (asleep). Never requested from the model.
    #[serde(default)]
    #[schemars(skip)]
    pub present: bool,
}
impl Eligibility {
    /// Others may draw her as a counterpart.
    pub fn approachable(&self) -> bool {
        self.available || self.present
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ActiveFacet {
    pub facet_id: String,
    pub evidence: Vec<crate::components::planning::drama::events::Citation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Selection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub characterization: Option<crate::components::planning::characterization::Chosen>,
    pub actor: String,
    pub facet: Facet,
    pub realization: crate::components::planning::drama::realization::Realization,
    /// The scene she may not walk away from yet; she expresses this direction within it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stays_in: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DirectionCore {
    pub id: String,
    pub selections: Vec<Selection>,
    pub created_turn: usize,
    pub created_at: String,
    pub status: Status,
    pub evidence: Vec<Evidence>,
    pub reason: String,
}

pub(crate) fn pick(seed: &str, label: &str, weights: &[u64]) -> (usize, u64) {
    let mut rng = StdRng::from_seed(Sha256::digest(format!("{seed}\n{label}")).into());
    let roll = rng.random_range(0..weights.iter().sum::<u64>());
    let mut rest = roll;
    for (i, weight) in weights.iter().enumerate() {
        if rest < *weight {
            return (i, roll);
        }
        rest -= weight;
    }
    unreachable!()
}

pub fn repetition_weight(count: usize) -> u64 {
    (1000 / (1 + count) as u64).max(1)
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    #[test]
    fn catalog_accepts_optional_boundaries_and_omits_absent_ones() {
        let facets: Vec<super::Facet> = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/prompts/drama-facets.json"
        )))
        .unwrap();
        let actors = facets
            .iter()
            .flat_map(|f| f.characters.iter().cloned())
            .collect::<Vec<_>>();
        let (mut config, _, _) = fixture();
        *config.facets_mut() = facets;
        config.config.validate(&actors).unwrap();
        let absent = config
            .config
            .facets
            .iter()
            .find(|f| f.boundary.is_none())
            .unwrap();
        let serialized = serde_json::to_value(absent).unwrap();
        assert!(serialized.get("boundary").is_none());
        assert!(serialized.get("source").is_none());
        assert!(config.config.facets.iter().any(|f| f.boundary.is_some()));
        config.facets_mut()[0].boundary = Some("  ".into());
        assert!(config.config.validate(&actors).is_err());
    }

    use super::*;

    #[test]
    fn runtime_configuration_is_an_immutable_snapshot_with_stable_seed_serialization() {
        let (raw, _, actors) = intervention_fixture();
        let expected = serde_json::to_value(&raw).unwrap();
        let checked = raw.check(&actors).unwrap();
        let clone = checked.clone();
        assert!(std::sync::Arc::ptr_eq(&checked.config, &clone.config));
        let mut edited = clone.into_unchecked();
        assert!(std::sync::Arc::ptr_eq(&checked.config, &edited.config));
        *edited.turn_pressure_mut() += 10.0;
        assert!(!std::sync::Arc::ptr_eq(&checked.config, &edited.config));
        assert_eq!(serde_json::to_value(&checked).unwrap(), expected);
        assert_eq!(checked.characters(), actors);
        let rechecked = edited.clone().check(&actors).unwrap();
        assert_eq!(*rechecked.turn_pressure(), *checked.turn_pressure() + 10.0);
        assert_eq!(rechecked.characters(), checked.characters());
        assert!(edited.clone().check(&[]).is_err());
        let mut duplicate = actors.clone();
        duplicate.push(actors[0].clone());
        assert!(edited.clone().check(&duplicate).is_err());
        *edited.probability_divisor_mut() = 0.0;
        assert!(edited.check(&actors).is_err());
    }

    #[test]
    fn eligibility_is_checked_even_when_cooldown_prevents_casting() {
        let (config, assessment, actors) = intervention_fixture();
        let mut cases = Vec::new();
        let mut missing = assessment.clone();
        missing.eligibility.pop();
        cases.push(missing);
        let mut duplicate = assessment.clone();
        duplicate.eligibility.push(duplicate.eligibility[0].clone());
        cases.push(duplicate);
        let mut exclusion = assessment.clone();
        exclusion.eligibility[0].exclusions.push(Exclusion {
            facet_id: "unknown".into(),
            reason: "invalid ID".into(),
        });
        cases.push(exclusion);
        for invalid in cases {
            let mut state = DramaState {
                cooldown_remaining: 100,
                ..Default::default()
            };
            let before = state.clone();
            assert!(advance_intervention(&mut state, &config, &invalid, &actors, 3, 0.0).is_err());
            assert_eq!(state, before);
        }
    }

    #[test]
    fn v10_appearance_evidence_is_committed_atomic_and_idempotent() {
        let (mut c, _, _) = intervention_fixture();
        std::sync::Arc::make_mut(&mut c.config)
            .intervention
            .diversity = DiversityConfig {
            appearance_window: 1,
            ..Default::default()
        };
        let c = c.check(&["a".into(), "b".into(), "c".into()]).unwrap();
        let mut s = DramaState::default();
        let committed = vec![(1, "first final".into()), (2, "second final".into())];
        let mut batches = vec![
            AppearanceBatch {
                turn: 1,
                facets: vec![Appearance {
                    actor: "a".into(),
                    facet_id: "f0".into(),
                }],
            },
            AppearanceBatch {
                turn: 2,
                facets: vec![Appearance {
                    actor: "b".into(),
                    facet_id: "unknown".into(),
                }],
            },
        ];
        assert!(
            s.refresh_appearances(&c, &batches, &committed, "player")
                .is_err()
        );
        assert_eq!(s.appearances_through_turn, 0);
        assert!(s.appearances.is_empty());
        batches[1].facets[0].facet_id = "f1".into();
        s.refresh_appearances(&c, &batches, &committed, "player")
            .unwrap();
        assert_eq!(s.appearances_through_turn, 2);
        assert_eq!(s.appearances.len(), 1);
        s.refresh_appearances(&c, &[], &committed, "player")
            .unwrap();
        assert!(
            s.refresh_appearances(&c, &batches, &committed, "player")
                .is_err()
        );
    }

    #[test]
    fn v10_missed_allocations_and_actual_performance_are_independent_weights() {
        let (mut c, a, _) = intervention_fixture();
        std::sync::Arc::make_mut(&mut c.config)
            .intervention
            .diversity = DiversityConfig::default();
        let c = c.check(&["a".into(), "b".into(), "c".into()]).unwrap();
        let mut s = DramaState::default();
        s.missed_facets
            .entry("a".into())
            .or_default()
            .insert("f0".into(), 4);
        assert_eq!(s.diversity_weights(&c, &a.eligibility)["a"]["f0"], 2000);
        s.appearances.push(AppearanceBatch {
            turn: 1,
            facets: vec![Appearance {
                actor: "a".into(),
                facet_id: "f0".into(),
            }],
        });
        assert_eq!(s.diversity_weights(&c, &a.eligibility)["a"]["f0"], 666);
        assert_eq!(s.diversity_weights(&c, &a.eligibility)["a"]["f1"], 1000);
        s.facet_history.insert("a".into(), vec!["f0".into()]);
        assert_eq!(s.diversity_weights(&c, &a.eligibility)["a"]["f0"], 333);
        let selection = Selection {
            characterization: None,
            stays_in: None,
            actor: "a".into(),
            facet: c.config.facets[1].clone(),
            realization: crate::components::planning::drama::realization::Realization {
                scale: crate::components::planning::drama::realization::Scale::SingleBeat,
                relationship: crate::components::planning::drama::realization::Relationship::Solo,
            },
        };
        s.record_misses(&[selection], &a.eligibility, &c);
        assert_eq!(s.missed_facets["a"]["f0"], 5);
        assert_eq!(s.missed_facets["a"]["f1"], 0);
        assert!(!s.missed_facets.contains_key("b"));
    }

    fn intervention_fixture() -> (DramaConfig, InterventionAssessment, Vec<String>) {
        let (mut c, a, actors) = fixture();
        *c.intervention_mut() = InterventionConfig::default();
        *c.probability_divisor_mut() = 12.0;
        *c.turn_pressure_mut() = 1.0;
        (
            c,
            InterventionAssessment {
                characterizations: vec![],
                facts: crate::components::planning::drama::events::FactReview::default(),
                topology_turns: vec![],
                required_actors: vec![],
                pending_requests: vec![],
                metrics: None,
                reviews: vec![],
                eligibility: a.eligibility,
                block_new_reason: None,
            },
            actors,
        )
    }

    #[test]
    fn strongly_coupled_draws_use_subset_single_beats_and_allow_empty_pool() {
        let (mut config, mut assessment, actors) = intervention_fixture();
        *config.turn_pressure_mut() = 100.0;
        std::sync::Arc::make_mut(&mut config.config)
            .intervention
            .activity_coupling
            .enabled = true;
        std::sync::Arc::make_mut(&mut config.config)
            .intervention
            .activity_coupling
            .verbal_facets = vec!["f0".into()];
        config.facets_mut()[0].profiles =
            crate::components::planning::drama::realization::default_profiles();
        assessment.metrics = Some(all_repeating());
        let gate = ActivityCoupling {
            current_step: "共同操作".into(),
            strong_coupling: true,
        };
        let mut state = DramaState {
            activity_coupling: Some(gate.clone()),
            ..Default::default()
        };
        advance_intervention(&mut state, &config, &assessment, &actors, 4, 0.0).unwrap();
        assert!(state.pending_allocation.is_none());
        assert!(!state.cast_history.is_empty());
        assert!(
            state
                .directions()
                .flat_map(|d| &d.core.selections)
                .all(|s| s.facet.id == "f0"
                    && s.realization.scale
                        == crate::components::planning::drama::realization::Scale::SingleBeat)
        );
        let weak = DramaState::default().draw_pool(
            &config.clone().check(&actors).unwrap(),
            &assessment.eligibility,
            "player",
        );
        assert!(weak.values().flatten().any(|f| f.id != "f0"));
        assert!(weak.values().flatten().any(|f| {
            f.profiles.iter().any(|p| {
                p.scale == crate::components::planning::drama::realization::Scale::MultiBeat
            })
        }));
        std::sync::Arc::make_mut(&mut config.config)
            .intervention
            .activity_coupling
            .verbal_facets
            .clear();
        let mut empty = DramaState {
            activity_coupling: Some(gate),
            ..Default::default()
        };
        advance_intervention(&mut empty, &config, &assessment, &actors, 4, 0.0).unwrap();
        assert!(empty.cast_history.is_empty());
        assert!(empty.pending_allocation.is_none());
        assert!(empty.directions.is_empty());
        assert!(empty.pressure > 0.0);
    }

    fn review_intervention(s: &DramaState, a: &mut InterventionAssessment) {
        a.reviews = s
            .directions()
            .map(|d| Review {
                episode_id: d.core.id.clone(),
                status: d.core.status.clone(),
                evidence: d
                    .core
                    .selections
                    .iter()
                    .map(|s| Evidence {
                        actor: s.actor.clone(),
                        facet_id: s.facet.id.clone(),
                        realized: false,
                        turn: None,
                    })
                    .collect(),
            })
            .collect();
    }

    fn advance_intervention(
        s: &mut DramaState,
        c: &DramaConfig,
        a: &InterventionAssessment,
        actors: &[String],
        turn: usize,
        minutes: f64,
    ) -> Result<()> {
        let window: Vec<_> = (turn.saturating_sub(8).max(1)..turn).collect();
        let config = c.clone().check(actors)?;
        {
            crate::components::planning::drama::validate::Assessment::new(a)
                .check(
                    s,
                    crate::components::planning::drama::DramaAdvanceContext {
                        config: &config,
                        player: "player",
                        seed: &format!("seed-{turn}"),
                        turn,
                        at: "2026-09-06T08:00:00+09:00",
                        minutes,
                        window_turns: &window,
                    },
                )
                .and_then(crate::components::planning::drama::validate::Assessment::advance)
                .map(|next| *s = next)
        }
    }

    fn all_repeating() -> Metrics {
        Metrics {
            actors: ["a", "b", "c"]
                .into_iter()
                .map(|actor| ActorMetrics {
                    actor: actor.into(),
                    persona_facets: Repetition::MostlyRepeating,
                    evidence: vec![MetricEvidence { turn: 1 }, MetricEvidence { turn: 2 }],
                })
                .collect(),
        }
    }

    fn test_direction(config: &DramaConfig, actor: &str, id: &str) -> Direction {
        Direction {
            core: DirectionCore {
                id: id.into(),
                created_turn: 1,
                created_at: "2026-09-06T08:00:00+09:00".into(),
                status: Status::Pending,
                selections: vec![Selection {
                    characterization: None,
                    stays_in: None,
                    actor: actor.into(),
                    facet: config.config.facets[0].clone(),
                    realization: crate::components::planning::drama::realization::Realization {
                        scale: crate::components::planning::drama::realization::Scale::MultiBeat,
                        relationship:
                            crate::components::planning::drama::realization::Relationship::Solo,
                    },
                }],
                evidence: vec![],
                reason: "test".into(),
            },
            topology_allocation: false,
            opening: None,
        }
    }

    #[test]
    fn paused_review_releases_emphasis_without_closing_its_event() {
        let (config, mut assessment, actors) = intervention_fixture();
        let mut direction = test_direction(&config, "a", "playing");
        direction.core.status = Status::Active;
        let mut state = DramaState {
            directions: vec![direction],
            ..Default::default()
        };
        state
            .creative
            .events
            .push(crate::components::planning::drama::events::ActualEvent {
                id: "game".into(),
                source_direction: Some("playing".into()),
                actors: vec!["a".into()],
                cause: "rope".into(),
                matter: "playing".into(),
                changes: vec![],
                unresolved: vec!["request to swap roles".into()],
                player_dependency: None,
                status: crate::components::planning::drama::events::EventStatus::Paused,
                evidence: vec![crate::components::planning::drama::events::Citation { turn: 1 }],
            });
        review_intervention(&state, &mut assessment);
        assessment.reviews[0].status = Status::Paused;
        assessment.block_new_reason = Some("test: no new allocation".into());
        advance_intervention(&mut state, &config, &assessment, &actors, 2, 0.0).unwrap();
        assert!(state.directions.is_empty());
        assert_eq!(state.ended[0].exit, ExitKind::Paused);
        let brief = serde_json::to_value(state.writer_projection(2)).unwrap();
        assert_eq!(brief["actual_events"], serde_json::json!([]));
        assert_eq!(
            brief["paused_events"][0]["unresolved"][0],
            "request to swap roles"
        );
        assert!(state.creative.closed_unattempted().is_empty());
    }

    #[test]
    fn writer_gets_pending_opening_but_not_consumed_opening_or_duplicate_progress() {
        let (config, _, _) = intervention_fixture();
        let mut direction = test_direction(&config, "a", "game");
        direction.opening = Some(crate::components::planning::drama::events::Opening {
            beginning: "pick up rope".into(),
            new_details: vec![],
            actors: vec!["a".into()],
            selection_actors: vec!["a".into()],
            unresolved: "will play".into(),
        });
        let mut state = DramaState {
            directions: vec![direction],
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_value(state.writer_projection(2)).unwrap()["directions_by_actor"][0]["opening"]
                ["beginning"],
            "pick up rope"
        );
        state.directions[0].core.status = Status::Active;
        let brief = serde_json::to_value(state.writer_projection(2)).unwrap();
        assert!(brief["directions_by_actor"][0]["opening"].is_null());
        assert!(
            brief["directions_by_actor"][0]
                .get("established_interaction")
                .is_none()
        );
        // Projection never mutates stored provenance or the designer's opening.
        assert!(state.directions[0].opening.is_some());
    }

    #[test]
    fn topology_change_suspends_old_emphasis_without_claiming_activity_paused() {
        let (config, _, _) = intervention_fixture();
        let mut old = test_direction(&config, "a", "old");
        old.core.status = Status::Active;
        old.core.selections[0].realization.relationship = realization::Relationship::Optional {
            relation: realization::Relation::Interaction,
            counterpart: realization::Counterpart::Npc("b".into()),
        };
        let mut new = test_direction(&config, "b", "new");
        new.core.created_turn = 2;
        let mut state = DramaState {
            directions: vec![old, new],
            ..Default::default()
        };
        state
            .topology
            .adjustments
            .push(crate::components::planning::drama::topology::Adjustment {
                structure: crate::components::planning::drama::topology::Key {
                    kind: crate::components::planning::drama::topology::Kind::Dyadic,
                    participants: vec!["a".into(), "b".into()],
                    initiators: vec!["a".into()],
                },
                action: crate::components::planning::drama::topology::AdjustmentAction::Rewire {
                    actor: "b".into(),
                    counterpart: "c".into(),
                    target_initiators: vec!["b".into()],
                },
                reason: "change partner".into(),
            });
        let before = state.clone();
        let brief = serde_json::to_value(state.writer_projection(2)).unwrap();
        assert_eq!(brief["directions_by_actor"].as_array().unwrap().len(), 1);
        assert_eq!(brief["directions_by_actor"][0]["episode_id"], "new");
        assert_eq!(brief["directions_by_actor"][0]["new"], true);
        assert_eq!(brief["suspended_directions"][0]["episode_id"], "old");
        assert_eq!(brief["paused_events"], serde_json::json!([]));
        assert_eq!(state, before);
        // A counterpart's topology adjustment cannot cancel a protected slot.
        state.directions[0].core.selections[0]
            .facet
            .planner_interruptible = false;
        let protected_brief = serde_json::to_value(state.writer_projection(2)).unwrap();
        assert_eq!(
            protected_brief["directions_by_actor"][0]["episode_id"],
            "old"
        );
        assert_eq!(
            protected_brief["suspended_directions"],
            serde_json::json!([])
        );
    }

    #[test]
    fn persona_repetition_pressure_is_independent_of_topology() {
        let (c, mut a, actors) = intervention_fixture();
        a.metrics = Some(all_repeating());
        for e in &mut a.eligibility {
            e.available = false;
        }
        let mut s = DramaState::default();
        advance_intervention(&mut s, &c, &a, &actors, 4, 45.0).unwrap();
        assert_eq!(s.pressure, 9.0);
        for m in &mut a.metrics.as_mut().unwrap().actors[1..] {
            m.persona_facets = Repetition::MostlyChanging;
        }
        let mut state = DramaState::default();
        advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).unwrap();
        assert_eq!(state.pressure, 3.0);
        assert_eq!(
            state.last_trace.unwrap()["repeating_actors"],
            serde_json::json!(["a"])
        );
    }

    #[test]
    fn ordinary_cast_includes_changing_actors_and_doubles_repeating_weight() {
        let (mut c, mut a, actors) = intervention_fixture();
        *c.turn_pressure_mut() = 12.0;
        *c.cast_size_weights_mut() = [1, 0, 0];
        a.metrics = Some(all_repeating());
        for m in &mut a.metrics.as_mut().unwrap().actors[1..] {
            m.persona_facets = Repetition::MostlyChanging;
        }
        let mut drawn = BTreeSet::new();
        for seed in 0..100 {
            let mut state = DramaState::default();
            {
                crate::components::planning::drama::validate::Assessment::new(&a)
                    .check(
                        &state,
                        crate::components::planning::drama::DramaAdvanceContext {
                            config: &(c).clone().check(&actors).unwrap(),
                            player: "player",
                            seed: &seed.to_string(),
                            turn: 4,
                            at: "2026-09-06T08:00:00+09:00",
                            minutes: 0.0,
                            window_turns: &[1, 2, 3],
                        },
                    )
                    .and_then(crate::components::planning::drama::validate::Assessment::advance)
                    .map(|next| state = next)
            }
            .unwrap();
            drawn.insert(state.directions[0].core.selections[0].actor.clone());
            let trace = state.last_trace.unwrap();
            assert_eq!(
                trace["casting"]["draws"][0]["actors"],
                serde_json::json!(["a", "b", "c"])
            );
            assert_eq!(
                trace["casting"]["draws"][0]["actor_weights"],
                serde_json::json!([2000, 1000, 1000])
            );
        }
        assert_eq!(drawn, actors.iter().cloned().collect());

        // Recent casting still discounts a repeating actor: 2 * 1000/(1+1).
        let mut state = DramaState::default();
        state.cast_history.push(vec!["a".into()]);
        advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).unwrap();
        assert_eq!(
            state.last_trace.unwrap()["casting"]["draws"][0]["actor_weights"],
            serde_json::json!([1000, 1000, 1000])
        );
    }

    #[test]
    fn ordinary_cast_accumulates_base_pressure_without_repetition_or_metrics() {
        let (mut c, mut a, actors) = intervention_fixture();
        a.metrics = Some(all_repeating());
        for m in &mut a.metrics.as_mut().unwrap().actors {
            m.persona_facets = Repetition::MostlyChanging;
        }
        let mut state = DramaState::default();
        // Keep the first roll below the trigger threshold so pressure remains visible.
        *c.probability_divisor_mut() = 1e12;
        advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).unwrap();
        assert_eq!(state.pressure, c.config.turn_pressure);
        assert!(state.last_trace.as_ref().unwrap().get("skip").is_none());

        *c.turn_pressure_mut() = 12.0;
        *c.probability_divisor_mut() = 12.0;
        let mut state = DramaState::default();
        advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).unwrap();
        assert!(!state.directions.is_empty());
        assert_eq!(
            state.last_trace.unwrap()["casting"]["draws"][0]["actor_weights"],
            serde_json::json!([1000, 1000, 1000])
        );

        // Before the recognition window is ready, all legal actors retain base weight.
        a.metrics = None;
        let mut state = DramaState::default();
        advance_intervention(&mut state, &c, &a, &actors, 1, 0.0).unwrap();
        assert!(!state.directions.is_empty());
        assert_eq!(
            state.last_trace.unwrap()["casting"]["draws"][0]["actor_weights"],
            serde_json::json!([1000, 1000, 1000])
        );
    }

    #[test]
    fn organic_protected_facet_blocks_cast_and_counterpart_until_released() {
        let (mut c, mut a, actors) = intervention_fixture();
        *c.turn_pressure_mut() = 12.0;
        c.facets_mut()[0].planner_interruptible = false;
        a.metrics = Some(all_repeating());
        a.eligibility[0].active_facets.push(ActiveFacet {
            facet_id: "f0".into(),
            evidence: vec![crate::components::planning::drama::events::Citation { turn: 1 }],
        });
        for seed in 0..100 {
            let mut state = DramaState::default();
            {
                crate::components::planning::drama::validate::Assessment::new(&a)
                    .check(
                        &state,
                        crate::components::planning::drama::DramaAdvanceContext {
                            config: &(c).clone().check(&actors).unwrap(),
                            player: "player",
                            seed: &seed.to_string(),
                            turn: 4,
                            at: "2026-09-06T08:00:00+09:00",
                            minutes: 0.0,
                            window_turns: &[1, 2, 3],
                        },
                    )
                    .and_then(crate::components::planning::drama::validate::Assessment::advance)
                    .map(|next| state = next)
            }
            .unwrap();
            for selected in &state.directions[0].core.selections {
                assert_ne!(selected.actor, "a");
                assert_ne!(
                    selected.realization.counterpart().map(String::as_str),
                    Some("a")
                );
            }
        }
        for e in &mut a.eligibility[1..] {
            e.available = false;
        }
        let mut state = DramaState::default();
        advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).unwrap();
        assert!(state.cast_history.is_empty());
        a.eligibility[0].active_facets.clear();
        advance_intervention(&mut state, &c, &a, &actors, 5, 0.0).unwrap();
        assert_eq!(state.directions[0].core.selections[0].actor, "a");
    }

    #[test]
    fn assign_releases_members_and_their_dependents_without_claiming_completion() {
        let (c, a, _) = intervention_fixture();
        let mut needs_b = test_direction(&c, "a", "needs-b");
        needs_b.core.selections[0].realization.relationship = realization::Relationship::Required {
            relation: realization::Relation::Interaction,
            counterpart: realization::Counterpart::Npc("b".into()),
        };
        let mut state = DramaState {
            directions: vec![needs_b, test_direction(&c, "c", "keeps-c")],
            ..Default::default()
        };
        assert_eq!(state.occupancy("player")["b"], "needs-b");
        state.assign(test_direction(&c, "b", "takes-b"), &a.eligibility, 2);
        let ids: Vec<_> = state
            .directions
            .iter()
            .map(|d| d.core.id.as_str())
            .collect();
        assert_eq!(ids, ["keeps-c", "takes-b"]);
        assert_eq!(state.ended[0].exit, ExitKind::Superseded);
        assert_eq!(state.ended[0].direction.core.status, Status::Pending);
        assert_eq!(state.replaced[0].actor, "b");
        assert_eq!(state.replaced[0].role, "required_counterpart");
        state.assign(test_direction(&c, "c", "takes-c"), &a.eligibility, 3);
        let ids: Vec<_> = state
            .directions
            .iter()
            .map(|d| d.core.id.as_str())
            .collect();
        assert_eq!(ids, ["takes-b", "takes-c"]);
        assert_eq!(state.replaced[1].role, "holder");
        // Nobody belongs to two live directions.
        let mut seen = BTreeSet::new();
        for d in &state.directions {
            for s in &d.core.selections {
                assert!(seen.insert(s.actor.clone()));
            }
        }
    }

    #[test]
    fn direction_capacity_blocks_allocation_and_local_members_do_not_extend_protection() {
        let (mut c, mut a, actors) = intervention_fixture();
        *c.turn_pressure_mut() = 12.0;
        std::sync::Arc::make_mut(&mut c.config)
            .intervention
            .max_direction_actors = 2;
        let mut state = DramaState {
            directions: vec![
                test_direction(&c, "a", "one"),
                test_direction(&c, "b", "two"),
            ],
            ..Default::default()
        };
        review_intervention(&state, &mut a);
        a.metrics = Some(all_repeating());
        advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).unwrap();
        assert!(state.cast_history.is_empty());
        assert_eq!(
            state.last_trace.as_ref().unwrap()["skip"],
            "direction capacity full"
        );
        // A local protected member in a mixed direction loses its emphasis next beat.
        c.facets_mut()[0].planner_interruptible = false;
        let mut mixed = test_direction(&c, "a", "mixed");
        mixed.core.selections[0].realization.scale =
            crate::components::planning::drama::realization::Scale::SingleBeat;
        c.facets_mut()[0].planner_interruptible = true;
        mixed
            .core
            .selections
            .push(test_direction(&c, "b", "other").core.selections.remove(0));
        assert!(!DramaState::protected(&mixed));
        let mut state = DramaState {
            directions: vec![mixed],
            ..Default::default()
        };
        a.block_new_reason = Some("no new allocation".into());
        review_intervention(&state, &mut a);
        advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).unwrap();
        assert!(!state.protected_actors.contains("a"));
    }

    #[test]
    fn single_beat_expires_without_claiming_fact_completion_and_multi_beat_waits() {
        let (c, mut a, actors) = intervention_fixture();
        let mut state = DramaState::default();
        let mut local = test_direction(&c, "a", "local");
        local.core.selections[0].realization.scale =
            crate::components::planning::drama::realization::Scale::SingleBeat;
        state.directions.push(local);
        state.expire_single_beat(2);
        assert!(state.directions.is_empty());
        assert_eq!(state.ended[0].exit, ExitKind::Superseded);
        state.directions.push(test_direction(&c, "b", "long"));
        review_intervention(&state, &mut a);
        a.reviews[0].status = Status::Waiting;
        a.reviews[0].evidence[0].realized = true;
        a.reviews[0].evidence[0].turn = Some(1);
        a.metrics = Some(all_repeating());
        // The long-lived direction has no arbitrary expiry; metrics use current window evidence.
        for m in &mut a.metrics.as_mut().unwrap().actors {
            m.evidence[0].turn = 92;
            m.evidence[1].turn = 93;
        }
        a.block_new_reason = Some("no new direction".into());
        advance_intervention(&mut state, &c, &a, &actors, 100, 10000.0).unwrap();
        assert_eq!(state.directions[0].core.status, Status::Waiting);
    }

    #[test]
    fn invalid_actor_metrics_and_active_facets_are_atomic() {
        let (c, mut a, actors) = intervention_fixture();
        a.metrics = Some(all_repeating());
        let mut state = DramaState::default();
        a.metrics.as_mut().unwrap().actors.pop();
        assert!(advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).is_err());
        assert_eq!(state, DramaState::default());
        a.metrics = Some(all_repeating());
        a.metrics.as_mut().unwrap().actors[0].evidence.truncate(1);
        assert!(advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).is_err());
        a.metrics = Some(all_repeating());
        a.eligibility[0].active_facets.push(ActiveFacet {
            facet_id: "unknown".into(),
            evidence: vec![],
        });
        assert!(advance_intervention(&mut state, &c, &a, &actors, 4, 0.0).is_err());
        assert_eq!(state, DramaState::default());
    }

    #[test]
    fn hard_impact_rejects_local_profiles_and_cannot_be_bypassed_by_sampling() {
        let (mut c, a, actors) = intervention_fixture();
        c.facets_mut()[0].impact = Impact::MultiBeatOnly;
        assert!(c.config.validate(&actors).is_err());
        assert!(
            crate::components::planning::drama::realization::legal_profiles(
                &c.config.facets[0],
                "a",
                &a.eligibility,
                "player"
            )
            .is_empty()
        );
        c.facets_mut()[0].profiles =
            crate::components::planning::drama::realization::default_profiles()
                .into_iter()
                .filter(|p| {
                    p.scale == crate::components::planning::drama::realization::Scale::MultiBeat
                })
                .collect();
        c.config.validate(&actors).unwrap();
        for seed in 0..100 {
            assert_eq!(
                crate::components::planning::drama::realization::sample(
                    &c.config.facets[0],
                    "a",
                    &a.eligibility,
                    "player",
                    &seed.to_string()
                )
                .scale,
                crate::components::planning::drama::realization::Scale::MultiBeat
            );
        }
    }

    fn fixture() -> (DramaConfig, InterventionAssessment, Vec<String>) {
        let actors: Vec<String> = ["a", "b", "c"].into_iter().map(String::from).collect();
        let config = DramaConfigData {
            characterizations: crate::components::planning::characterization::Config::default(),
            event_designer:
                crate::components::planning::drama::events::CreativePlanningConfig::default(),
            intervention: InterventionConfig::default(),
            enabled: true,
            facets: (0..3)
                .map(|n| Facet {
                    id: format!("f{n}"),
                    characters: actors.clone(),
                    description: "a desire".into(),
                    boundary: Some("facts first".into()),
                    impact: Impact::SingleOrMultiBeat,
                    planner_interruptible: true,
                    profiles: crate::components::planning::drama::realization::default_profiles()
                        .into_iter()
                        .take(1)
                        .collect(),
                })
                .collect(),
            turn_pressure: 1.0,
            minute_cap: 30.0,
            minutes_per_pressure: 5.0,
            probability_divisor: 10.0,
            actor_history_window: 8,
            facet_history_window: 8,
            cast_size_weights: [1, 2, 1],
        };
        let assessment = InterventionAssessment {
            characterizations: vec![],
            facts: crate::components::planning::drama::events::FactReview::default(),
            topology_turns: vec![],
            required_actors: vec![],
            pending_requests: vec![],
            metrics: None,
            reviews: vec![],
            eligibility: actors
                .iter()
                .map(|a| Eligibility {
                    actor: a.clone(),
                    available: true,
                    exclusions: vec![],
                    active_facets: vec![],
                    present: false,
                })
                .collect(),
            block_new_reason: None,
        };
        (config.into(), assessment, actors)
    }
    #[test]
    fn review_deltas_preserve_old_realization_and_merge_without_duplicates() {
        let (config, _, _) = intervention_fixture();
        let mut episode = test_direction(&config, "a", "delta").core;
        let mut review = Review {
            episode_id: "delta".into(),
            status: Status::Active,
            evidence: vec![Evidence {
                actor: "a".into(),
                facet_id: "f0".into(),
                realized: true,
                turn: Some(1),
            }],
        };
        DirectionReview::new(review.clone())
            .check(&episode, 2)
            .map(|review| review.apply(&mut episode))
            .unwrap();
        review.evidence.clear();
        review.status = Status::Waiting;
        DirectionReview::new(review.clone())
            .check(&episode, 3)
            .map(|review| review.apply(&mut episode))
            .unwrap();
        assert_eq!(episode.evidence.len(), 1);
        assert!(episode.evidence[0].realized);
        review.evidence = vec![Evidence {
            actor: "a".into(),
            facet_id: "f0".into(),
            realized: true,
            turn: Some(3),
        }];
        DirectionReview::new(review.clone())
            .check(&episode, 4)
            .map(|review| review.apply(&mut episode))
            .unwrap();
        DirectionReview::new(review.clone())
            .check(&episode, 4)
            .map(|review| review.apply(&mut episode))
            .unwrap();
        assert_eq!(episode.evidence.len(), 2);
        review.evidence.clear();
        review.status = Status::Completed;
        DirectionReview::new(review.clone())
            .check(&episode, 4)
            .map(|review| review.apply(&mut episode))
            .unwrap();
        assert_eq!(episode.evidence[0].turn, Some(1));
    }

    #[test]
    fn completed_review_requires_realization_but_not_an_interaction_summary() {
        let (config, _, _) = intervention_fixture();
        let mut episode = test_direction(&config, "a", "completed").core;
        let mut review: Review = serde_json::from_value(serde_json::json!({
            "episode_id": "completed", "status": "completed", "evidence": []
        }))
        .unwrap();
        assert!(
            DirectionReview::new(review.clone())
                .check(&episode, 2)
                .map(|review| review.apply(&mut episode))
                .is_err()
        );
        review.evidence.push(Evidence {
            actor: "a".into(),
            facet_id: "f0".into(),
            realized: true,
            turn: Some(1),
        });
        let original = episode.clone();
        review.evidence[0].turn = Some(2);
        assert!(
            DirectionReview::new(review.clone())
                .check(&episode, 2)
                .map(|review| review.apply(&mut episode))
                .is_err()
        );
        assert_eq!(episode, original);
        review.evidence[0].turn = Some(1);
        DirectionReview::new(review.clone())
            .check(&episode, 2)
            .map(|review| review.apply(&mut episode))
            .unwrap();
        assert_eq!(episode.status, Status::Completed);
    }

    #[test]
    fn cumulative_reviews_preserve_committed_realization_and_reject_duplicate_evidence() {
        let (mut config, mut assessment, actors) = intervention_fixture();
        *config.turn_pressure_mut() = 12.0;
        *config.cast_size_weights_mut() = [1, 0, 0];
        let mut state = DramaState::default();
        state
            .directions
            .push(test_direction(&config, "a", "cumulative"));
        review_intervention(&state, &mut assessment);
        let mut duplicate = assessment.clone();
        let evidence = duplicate.reviews[0].evidence[0].clone();
        duplicate.reviews[0].evidence.push(evidence);
        let original = state.clone();
        assert!(advance_intervention(&mut state, &config, &duplicate, &actors, 2, 0.0).is_err());
        assert_eq!(state, original);
        let mut unperformed = assessment.clone();
        unperformed.reviews[0].status = Status::Completed;
        assert!(advance_intervention(&mut state, &config, &unperformed, &actors, 2, 0.0).is_err());
        assessment.reviews[0].status = Status::Active;
        assessment.reviews[0].evidence[0].realized = true;
        assessment.reviews[0].evidence[0].turn = Some(1);
        advance_intervention(&mut state, &config, &assessment, &actors, 2, 0.0).unwrap();
        review_intervention(&state, &mut assessment);
        let original = state.clone();
        assert!(advance_intervention(&mut state, &config, &assessment, &actors, 3, 0.0).is_err());
        assert_eq!(state, original);
    }
}
