//! Typed draw diagnostics. JSON is produced only at the persistence/debug boundary.
use super::{
    ActivityCoupling, BTreeMap, BTreeSet, DeparturePermission, Eligibility, InterventionAssessment,
    Metrics, Selection, Serialize,
};

#[derive(Debug, Clone, Serialize)]
pub(super) struct DramaTrace {
    pub turn: usize,
    pub window_turns: Vec<usize>,
    pub metrics: Option<Metrics>,
    pub assessment: InterventionAssessment,
    pub activity_coupling: Option<ActivityCoupling>,
    pub pressure_before: f64,
    pub cooldown_before: usize,
    pub increment: f64,
    /// Distinguishes a current repeated label from a newly consumed pressure contribution.
    pub repetition_pressure_increment: f64,
    pub repeating_actors: BTreeSet<String>,
    pub protected_actors: BTreeSet<String>,
    pub probability: f64,
    pub roll: Option<f64>,
    #[serde(rename = "self_leave")]
    pub draw_departure_permissions: BTreeMap<String, DeparturePermission>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filtered_eligibility: Option<Vec<Eligibility>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diversity_weights: Option<BTreeMap<String, BTreeMap<String, u64>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub casting: Option<CastingTrace>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kept_in_scene: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub characterizations: Option<Vec<crate::components::planning::characterization::DrawTrace>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub realizations: Option<Vec<Selection>>,
    pub pressure_after: f64,
    pub cooldown_after: usize,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct CastingTrace {
    pub cast_size_roll: u64,
    pub draws: Vec<CastDraw>,
}
#[derive(Debug, Clone, Serialize)]
pub(super) struct CastDraw {
    pub actors: Vec<String>,
    pub actor_weights: Vec<u64>,
    pub actor_roll: u64,
    pub actor: String,
    pub facets: Vec<String>,
    pub facet_weights: Vec<u64>,
    pub facet_roll: u64,
}

impl DramaTrace {
    pub(super) fn new(
        ctx: &super::DramaAdvanceContext<'_>,
        a: &InterventionAssessment,
        state: &super::DramaState,
        repeating_actors: BTreeSet<String>,
        protected_actors: BTreeSet<String>,
    ) -> Self {
        let super::DramaAdvanceContext {
            turn, window_turns, ..
        } = *ctx;
        Self {
            turn,
            window_turns: window_turns.to_vec(),
            metrics: a.metrics.clone(),
            assessment: a.clone(),
            activity_coupling: state.activity_coupling.clone(),
            pressure_before: state.pressure,
            cooldown_before: state.cooldown_remaining,
            increment: 0.0,
            repetition_pressure_increment: 0.0,
            repeating_actors,
            protected_actors,
            probability: 0.0,
            roll: None,
            draw_departure_permissions: BTreeMap::new(),
            skip: None,
            filtered_eligibility: None,
            diversity_weights: None,
            casting: None,
            kept_in_scene: None,
            characterizations: None,
            realizations: None,
            pressure_after: state.pressure,
            cooldown_after: state.cooldown_remaining,
        }
    }
}
