//! Local dramatic casting and independent facet draws; models report facts, not plots.
use crate::components::error::Error;
use crate::components::error::Result;
mod candidates;
mod counterpart_selection;
pub use counterpart_selection::{
    CounterpartSelection, CounterpartSelectionConfig, WishPartnerSelection,
    WishPartnerSelectionConfig,
};
pub mod events;
pub use candidates::Candidate;
pub mod activity;
pub mod realization;
pub mod time;
use std::collections::{BTreeMap, BTreeSet};

use rand::{Rng, SeedableRng, rngs::StdRng};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

fn invalid(message: &str) -> Error {
    Error::InvalidModelOutput(format!("drama designer: {message}"))
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CastSizeWeights {
    pub single: u32,
    pub pair: u32,
    pub trio: u32,
}
impl CastSizeWeights {
    pub fn as_array(self) -> [u32; 3] {
        [self.single, self.pair, self.trio]
    }
    pub fn sum(self) -> u64 {
        u64::from(self.single) + u64::from(self.pair) + u64::from(self.trio)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InterventionConfig {
    pub counterpart_selection: CounterpartSelectionConfig,
    pub activity_coupling: ActivityCouplingConfig,
    /// Actual appearance feedback for dramatic casting.
    pub diversity: DiversityConfig,
    pub cooldown_turns: usize,
    /// How long recognized activities typically last; governs leaving and approaching.
    pub activity_time: crate::components::planning::drama::time::ActivityTimeConfig,
    /// At most this many NPCs hold creative directions at once.
    pub max_direction_actors: usize,
    /// Optional reproducible evaluation seed; normal play uses the session boundary.
    pub sampling_seed: Option<String>,
}

impl InterventionConfig {
    pub(crate) fn validate(&self) -> Result<()> {
        let d = &self.diversity;
        if d.appearance_window == 0 || d.appearance_window > 1000 || d.appearance_penalty > 1000 {
            return Err(invalid("invalid diversity configuration"));
        }
        if self.max_direction_actors == 0 {
            return Err(invalid("invalid intervention configuration"));
        }
        if self
            .sampling_seed
            .as_ref()
            .is_some_and(|seed| seed.trim().is_empty())
        {
            return Err(invalid("sampling_seed must not be empty"));
        }
        Ok(())
    }
}

/// Experimental gate: judge current coordination before any local casting.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityCouplingConfig {
    pub enabled: bool,
    pub history: crate::components::context::HistoryPolicy,
    pub instructions: String,
    pub strong_coupling_allowed_facets: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ActivityCoupling {
    pub current_step: String,
    pub strong_coupling: bool,
}
impl ActivityCoupling {
    pub(crate) fn validate(&self) -> Result<()> {
        if self.current_step.trim().is_empty() {
            return Err(invalid("activity coupling requires a current step"));
        }
        Ok(())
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
    pub appearance_penalty: u64,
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
    pub reviews: Vec<Review>,
    pub eligibility: Vec<Eligibility>,
    pub block_new_reason: Option<String>,
    pub facts: crate::components::planning::drama::events::FactReview,
    pub activity_turns: Vec<crate::components::planning::drama::activity::Turn>,
    pub required_actors: Vec<String>,
    pub pending_requests: Vec<crate::components::planning::drama::activity::PendingRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Direction {
    #[serde(rename = "direction")]
    pub core: DirectionCore,
    pub opening: Option<crate::components::planning::drama::events::ComedyOpening>,
}
impl Direction {
    pub fn pending_opening(
        &self,
    ) -> Option<&crate::components::planning::drama::events::ComedyOpening> {
        (self.core.status == Status::Pending)
            .then_some(self.opening.as_ref())
            .flatten()
    }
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
#[serde(deny_unknown_fields)]
pub struct Replacement {
    pub actor: String,
    pub direction_id: String,
    /// `holder` or `required_counterpart` in the replaced direction.
    pub role: String,
    /// The new direction that took her.
    #[serde(rename = "by")]
    pub replacement_direction_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RetiredDirection {
    pub direction: Direction,
    pub exit: ExitKind,
    pub turn: usize,
    pub reason: String,
}

/// Independent dramatic lifecycle, persisted within committed planning state.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct DramaState {
    /// Recomputed at each boundary; stored at the current boundary.
    pub activity_coupling: Option<ActivityCoupling>,
    pub activities: crate::components::planning::drama::activity::State,
    pub creative: crate::components::planning::drama::events::CreativeState,
    pub appearances: Vec<AppearanceBatch>,
    #[serde(rename = "appearances_through")]
    pub appearances_through_turn: usize,
    pub pressure: f64,
    pub cooldown_remaining: usize,
    /// Live creative directions in creation order. Each NPC belongs to at most one, as a
    /// selection actor or a required counterpart.
    pub directions: Vec<Direction>,
    /// Committed time of the previous draw; activity hazards cover the interval since.
    pub decided_at: Option<String>,
    /// NPCs whose old emphasis a new direction replaced in the latest draw.
    pub replaced: Vec<Replacement>,
    pub ended: Vec<RetiredDirection>,
    pub last_trace: Option<serde_json::Value>,
    #[serde(skip)]
    pub(crate) pending_ordinary_draw: Option<PendingOrdinaryDraw>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PendingOrdinarySlot {
    pub actor: String,
    pub facet: SelectedFacet,
    pub comedy_eligible: bool,
    pub realization: realization::PreparedSlot,
    pub stays_in: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PendingOrdinaryDraw {
    pub seed: String,
    pub turn: usize,
    pub at: String,
    pub allow_comedy: bool,
    pub slots: Vec<PendingOrdinarySlot>,
    pub eligibility: Vec<Eligibility>,
}

impl DramaState {
    pub fn has_pending_ordinary_draw(&self) -> bool {
        self.pending_ordinary_draw.is_some()
    }

    pub(crate) fn pending_ordinary_slots(&self) -> &[PendingOrdinarySlot] {
        self.pending_ordinary_draw
            .as_ref()
            .map_or(&[], |pending| pending.slots.as_slice())
    }
}

mod advance;
pub(crate) use advance::{CreativeTarget, RoundDecision};
pub mod brief;
mod casting;
mod lifecycle;
pub use lifecycle::{DirectionReview, ReviewChecked, ReviewPending};
pub mod projection;
mod schedule;
mod trace;
pub mod validate;
pub(crate) mod wish;
pub use advance::DramaAdvanceContext;
use trace::DramaTrace;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Facet {
    pub id: String,
    pub characters: Vec<String>,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boundary: Option<String>,
    pub impact: Impact,
    pub comedy_eligible: bool,
    pub wish_eligible: bool,
    pub profiles: Vec<crate::components::planning::drama::realization::Profile>,
}

/// Committed facet metadata carried by a realized `Selection`, without sampling `profiles`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SelectedFacet {
    pub id: String,
    pub characters: Vec<String>,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boundary: Option<String>,
    pub impact: Impact,
}

impl From<&Facet> for SelectedFacet {
    fn from(f: &Facet) -> Self {
        Self {
            id: f.id.clone(),
            characters: f.characters.clone(),
            description: f.description.clone(),
            boundary: f.boundary.clone(),
            impact: f.impact,
        }
    }
}

impl From<Facet> for SelectedFacet {
    fn from(f: Facet) -> Self {
        Self {
            id: f.id,
            characters: f.characters,
            description: f.description,
            boundary: f.boundary,
            impact: f.impact,
        }
    }
}

mod config;
pub(crate) use config::validate_sampling_bounds;
pub use config::{ConfigChecked, DramaConfig};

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
    // Committed facet performance, even if the required counterpart did not participate.
    // Null means no committed performance; it cannot establish proposal handoff.
    pub turn: Option<usize>,
}
impl Evidence {
    pub fn same_actor_facet(&self, other: &Self) -> bool {
        self.actor == other.actor && self.facet_id == other.facet_id
    }
}

// Current recognition verdict; historical direction states remain in `Status`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStatus {
    Pending,
    Completed,
    Interrupted,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Review {
    pub direction_id: String,
    pub status: ReviewStatus,
    // New evidence only; omitted actor/facet pairs retain their stored evidence.
    pub evidence: Vec<Evidence>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "Eligibility")]
struct EligibilityWire {
    actor: String,
    // Can act on her own initiative in the committed scene.
    available: bool,
    // Only explicit incompatible facet IDs; not a model-selected shortlist.
    exclusions: Vec<String>,
    // Facets still driving the actor, not all facets ever observed.
    active_facets: Vec<ActiveFacet>,
}

impl From<EligibilityWire> for Eligibility {
    fn from(wire: EligibilityWire) -> Self {
        Self {
            actor: wire.actor,
            available: wire.available,
            exclusions: wire.exclusions,
            active_facets: wire.active_facets,
            present: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(from = "EligibilityWire")]
#[schemars(with = "EligibilityWire")]
pub struct Eligibility {
    pub actor: String,
    // Can act on her own initiative in the committed scene.
    pub available: bool,
    // Only explicit incompatible facet IDs; not a model-selected shortlist.
    pub exclusions: Vec<String>,
    // Facets still driving the actor, not all facets ever observed.
    pub active_facets: Vec<ActiveFacet>,
    // Legacy projection field for diagnostics. Final foreground
    // membership lives in Candidate during planning. Never requested from the model.
    pub present: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ActiveFacet {
    pub facet_id: String,
    pub evidence: Vec<crate::components::planning::drama::events::Citation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub characterization: Option<crate::components::planning::characterization::Chosen>,
    pub actor: String,
    pub facet: SelectedFacet,
    pub realization: crate::components::planning::drama::realization::Realization,
    /// The scene she may not walk away from yet; she expresses this direction within it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stays_in: Option<String>,
}
impl Selection {
    pub fn counterpart(&self) -> Option<&str> {
        self.realization.counterpart().map(String::as_str)
    }
    pub fn required_counterpart(&self) -> Option<&str> {
        self.realization.required_counterpart()
    }
    pub fn matches_evidence(&self, evidence: &Evidence) -> bool {
        evidence.actor == self.actor && evidence.facet_id == self.facet.id
    }
    pub fn is_realized_by(&self, evidence: &Evidence) -> bool {
        self.matches_evidence(evidence) && evidence.realized
    }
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
impl DirectionCore {
    pub fn is_realized(&self, selection: &Selection) -> bool {
        self.evidence.iter().any(|e| selection.is_realized_by(e))
    }
}

fn seeded_rng(seed: &str, label: &str) -> StdRng {
    let mut hasher = xxhash_rust::xxh3::Xxh3::new();
    hasher.update(seed.as_bytes());
    hasher.update(b"\n");
    hasher.update(label.as_bytes());
    StdRng::seed_from_u64(hasher.digest())
}

pub(crate) fn roll_f64(seed: &str, label: &str) -> f64 {
    seeded_rng(seed, label).random()
}

pub(crate) fn pick(seed: &str, label: &str, weights: &[u64]) -> (usize, u64) {
    let mut rng = seeded_rng(seed, label);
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

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests;
