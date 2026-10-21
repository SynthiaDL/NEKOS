//! Planning instruction sources, drama policies and their file boundary.
use super::PlanningConfig;
use crate::components::planning::PlanningTask;
use crate::{
    components::prompt::instructions,
    config::{
        Error, Result,
        files::{self, read},
    },
};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use strum::VariantArray;
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanningConfigFile {
    version: u32,
    planner: RawPlanner,
    drama_designer: RawDrama,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPlanner {
    enabled: bool,
    characters: Vec<String>,
    instructions_files: BTreeMap<PlanningTask, Vec<PathBuf>>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDrama {
    enabled: bool,
    catalog_file: PathBuf,
    characterizations_enabled: bool,
    characterization_catalog_file: PathBuf,

    event_designer: RawDesigner,
    intervention: RawIntervention,
    turn_pressure: f64,
    minute_cap: f64,
    minutes_per_pressure: f64,
    probability_divisor: f64,
    actor_history_window: usize,
    facet_history_window: usize,
    input_windows: BTreeMap<PlanningTask, usize>,
    #[serde(rename = "cast_weights")]
    cast_size_weights: [u32; 3],
}
impl PlanningConfigFile {
    pub fn parse(source: &str) -> Result<Self> {
        let file: Self = files::parse(source)?;
        if file.version != 1 {
            return Err(Error::InvalidConfiguration(format!(
                "unsupported planning config version {}; only v1 is supported",
                file.version
            )));
        }
        Ok(file)
    }
    pub fn load(path: &Path) -> Result<Self> {
        let source = read(Path::new("."), path).map_err(|error| error.at_file(path))?;
        Self::parse(&source).map_err(|error| error.at_file(path))
    }
    pub fn planner(&self, base: &Path) -> Result<Option<PlanningConfig>> {
        let planner = if self.planner.enabled {
            let mut loaded = BTreeMap::new();
            for task in PlanningTask::VARIANTS
                .iter()
                .copied()
                .filter(|task| task.uses_planner_instructions())
            {
                let files = self.planner.instructions_files.get(&task).ok_or_else(|| {
                    Error::InvalidConfiguration(format!("missing instructions for {task:?}"))
                })?;
                loaded.insert(task, instructions(base, files)?);
            }
            Some(PlanningConfig {
                instructions: loaded,
                characters: self.planner.characters.clone(),
            })
        } else {
            None
        };
        Ok(planner)
    }
    pub fn drama(
        &self,
        base: &Path,
        planner: Option<&PlanningConfig>,
    ) -> Result<Option<crate::domain::drama::DramaConfig<crate::domain::drama::ConfigChecked>>>
    {
        let config = drama(base, self.drama_designer.clone())?;
        let config = if let Some(p) = planner {
            Some(config.check(&p.characters)?)
        } else if config.enabled {
            return Err(Error::InvalidConfiguration(
                "enabled drama requires planner".into(),
            ));
        } else {
            None
        };
        Ok(config)
    }
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCreative {
    candidate_count: usize,
    recent_events: usize,
    history_window: usize,
    timeout_seconds: u64,
    instructions_files: Vec<PathBuf>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDesigner {
    opening_review_enabled: bool,
    opening: RawCreative,
    setups: RawCreative,
    payoff: RawCreative,
    review: RawCreative,
    revision: RawCreative,
}
fn creative(
    base: &Path,
    r: &RawCreative,
) -> Result<crate::domain::drama::events::CreativeTaskConfig> {
    Ok(crate::domain::drama::events::CreativeTaskConfig {
        candidate_count: r.candidate_count,
        recent_events: r.recent_events,
        history_window: r.history_window,
        timeout_seconds: r.timeout_seconds,
        instructions: instructions(base, &r.instructions_files)?,
    })
}
fn designer(
    base: &Path,
    r: &RawDesigner,
) -> Result<crate::domain::drama::events::CreativePlanningConfig> {
    Ok(crate::domain::drama::events::CreativePlanningConfig {
        opening_review_enabled: r.opening_review_enabled,
        opening: creative(base, &r.opening)?,
        setups: creative(base, &r.setups)?,
        payoff: creative(base, &r.payoff)?,
        review: creative(base, &r.review)?,
        revision: creative(base, &r.revision)?,
    })
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCoupling {
    enabled: bool,
    verbal_facets: Vec<String>,
    instructions_files: Vec<PathBuf>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawIntervention {
    activity_coupling: RawCoupling,
    diversity: crate::domain::drama::DiversityConfig,
    window: usize,
    minimum_samples: usize,
    persona_pressure: f64,
    cooldown_turns: usize,
    activity_time: crate::domain::drama::time::ActivityTimeConfig,
    max_direction_actors: usize,
    sampling_seed: String,
    co_observe_permille: u64,
}

fn drama(base: &Path, d: RawDrama) -> Result<crate::domain::drama::DramaConfig> {
    let v = d.intervention;
    let intervention = crate::domain::drama::InterventionConfig {
        activity_coupling: crate::domain::drama::ActivityCouplingConfig {
            enabled: v.activity_coupling.enabled,
            verbal_facets: v.activity_coupling.verbal_facets,
            instructions: instructions(base, &v.activity_coupling.instructions_files)?,
        },
        diversity: v.diversity,
        window: v.window,
        minimum_samples: v.minimum_samples,
        persona_pressure: v.persona_pressure,
        cooldown_turns: v.cooldown_turns,
        activity_time: v.activity_time,
        max_direction_actors: v.max_direction_actors,
        sampling_seed: if v.sampling_seed == "branch" {
            None
        } else {
            Some(v.sampling_seed)
        },
        co_observe_permille: v.co_observe_permille,
    };
    Ok(crate::domain::drama::DramaConfigData {
        characterizations: crate::domain::characterization::Config {
            enabled: d.characterizations_enabled,
            candidates: serde_json::from_str(&read(base, &d.characterization_catalog_file)?)?,
        },
        event_designer: designer(base, &d.event_designer)?,
        intervention,
        enabled: d.enabled,
        facets: serde_json::from_str(&read(base, &d.catalog_file)?)?,
        turn_pressure: d.turn_pressure,
        minute_cap: d.minute_cap,
        minutes_per_pressure: d.minutes_per_pressure,
        probability_divisor: d.probability_divisor,
        actor_history_window: d.actor_history_window,
        facet_history_window: d.facet_history_window,
        input_windows: d.input_windows,
        cast_size_weights: d.cast_size_weights,
    }
    .into())
}

/// Load only the planning function's explicit settings and instruction sources.
pub fn load_planning_config(path: &Path) -> Result<Option<PlanningConfig>> {
    PlanningConfigFile::load(path)?
        .planner(path.parent().unwrap_or_else(|| Path::new(".")))
        .map_err(|error| error.at_file(path))
}
/// Load and check drama against the roster declared in the same configuration file.
pub fn load_drama_config(
    path: &Path,
) -> Result<Option<crate::domain::drama::DramaConfig<crate::domain::drama::ConfigChecked>>> {
    let file = PlanningConfigFile::load(path).map_err(|error| error.at_file(path))?;
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    let planner = file.planner(base).map_err(|error| error.at_file(path))?;
    file.drama(base, planner.as_ref())
        .map_err(|error| error.at_file(path))
}
