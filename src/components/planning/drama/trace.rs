//! Typed draw diagnostics. JSON is produced only at the persistence/debug boundary.
use super::{
    ActivityCoupling, BTreeMap, DeparturePermission, Eligibility, InterventionAssessment,
    Selection, Serialize,
};

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum MotiveDraw {
    ProbabilityMiss {
        roll: f64,
    },
    NoCandidates {
        roll: f64,
    },
    Selected {
        roll: f64,
        candidate_count: usize,
        pick_roll: u64,
        hook_id: String,
    },
}

impl MotiveDraw {
    pub(in crate::components::planning) fn hook_id(&self) -> Option<&str> {
        match self {
            Self::Selected { hook_id, .. } => Some(hook_id),
            Self::ProbabilityMiss { .. } | Self::NoCandidates { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct DramaTrace {
    pub writer_policy: crate::components::planning::config::WriterPolicy,
    pub character_roll: f64,
    pub plot_roll: f64,
    pub motive_draw: Option<MotiveDraw>,
    pub plot: Option<super::advance::Plot>,
    pub turn: usize,
    pub assessment: InterventionAssessment,
    pub activity_coupling: Option<ActivityCoupling>,
    pub pressure_before: f64,
    pub cooldown_before: usize,
    pub increment: f64,
    pub probability: f64,
    pub roll: Option<f64>,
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
    pub counterpart_selection: Option<super::CounterpartSelectionConfig>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub counterpart_weights: Vec<CounterpartWeightsTrace>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kept_in_scene: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proactive_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub characterizations: Option<Vec<crate::components::planning::characterization::DrawTrace>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub realizations: Option<Vec<Selection>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_tone: Option<super::events::TurnToneVerdict>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reactive_comedy: Option<ReactiveComedyTrace>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment: Option<EnvironmentDrawTrace>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wish: Option<WishDrawTrace>,
    pub pressure_after: f64,
    pub cooldown_after: usize,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct WishDrawTrace {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<super::wish::WishSeedTrace>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate: Option<super::events::WishGateVerdict>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub aged_expired_ids: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gate_expired_ids: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub filtered_out_ids: Vec<String>,
    pub pressure_before: f64,
    pub cooldown_before: usize,
    pub increment: f64,
    pub probability: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roll: Option<f64>,
    pub triggered: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pick_roll: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_wish_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface_mode: Option<super::events::WishSurfaceMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip: Option<String>,
    pub pressure_after: f64,
    pub cooldown_after: usize,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct EnvironmentDrawTrace {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate: Option<super::events::EnvironmentGateVerdict>,
    pub pressure_before: f64,
    pub cooldown_before: usize,
    pub increment: f64,
    pub probability: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roll: Option<f64>,
    pub triggered: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier_probability: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier_roll: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub departure_tier: Option<super::events::EnvironmentTier>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip: Option<String>,
    pub pressure_after: f64,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct ReactiveComedyTrace {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_tone: Option<super::events::TurnToneVerdict>,
    pub probability: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roll: Option<f64>,
    pub triggered: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip: Option<String>,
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
    ) -> Self {
        let super::DramaAdvanceContext { turn, .. } = *ctx;
        Self {
            turn,
            assessment: a.clone(),
            plot: None,
            writer_policy: ctx.writer_policy,
            character_roll: super::roll_f64(ctx.seed, "writer-character"),
            plot_roll: super::roll_f64(ctx.seed, "writer-plot"),
            motive_draw: ctx.motive_draw.cloned(),
            activity_coupling: state.activity_coupling.clone(),
            pressure_before: state.pressure,
            cooldown_before: state.cooldown_remaining,
            increment: 0.0,
            probability: 0.0,
            roll: None,
            draw_departure_permissions: BTreeMap::new(),
            skip: None,
            filtered_eligibility: None,
            diversity_weights: None,
            casting: None,
            counterpart_selection: None,
            counterpart_weights: Vec::new(),
            kept_in_scene: None,
            proactive_ids: None,
            characterizations: None,
            realizations: None,
            turn_tone: None,
            reactive_comedy: None,
            environment: None,
            wish: None,
            pressure_after: state.pressure,
            cooldown_after: state.cooldown_remaining,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct CounterpartWeightsTrace {
    pub actor: String,
    pub targets: Vec<Option<String>>,
    pub weight_sources: Vec<super::realization::CounterpartWeightSource>,
    pub bias_applied: bool,
    pub base_weights: Vec<u64>,
    pub busy_multipliers: Vec<u64>,
    pub weights: Vec<u64>,
}
