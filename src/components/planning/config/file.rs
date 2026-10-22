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
    input_windows: BTreeMap<PlanningTask, usize>,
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
    #[serde(rename = "cast_weights")]
    cast_size_weights: [u32; 3],
}
impl PlanningConfigFile {
    pub fn parse(source: &str) -> Result<Self> {
        let file: Self = files::parse(source)?;
        if file.version != 2 {
            return Err(Error::InvalidConfiguration(format!(
                "unsupported planning config version {}; only v2 is supported",
                file.version
            )));
        }
        Ok(file)
    }
    pub fn load(path: &Path) -> Result<Self> {
        let source = read(Path::new("."), path).map_err(|error| error.at_file(path))?;
        Self::parse(&source).map_err(|error| error.at_file(path))
    }
    pub fn planner(self, base: &Path) -> Result<Option<PlanningConfig>> {
        let planning = planner(
            base,
            self.planner,
            self.drama_designer.enabled,
            self.drama_designer.characterizations_enabled,
        )?;
        if let Some(planning) = &planning {
            planning.validate()?;
        }
        Ok(planning)
    }
    pub fn drama(
        self,
        base: &Path,
        planner: Option<&PlanningConfig>,
    ) -> Result<
        Option<
            crate::components::planning::drama::DramaConfig<
                crate::components::planning::drama::ConfigChecked,
            >,
        >,
    > {
        checked_drama(base, self.drama_designer, planner)
    }
    /// Resolve the immutable execution configuration at the file boundary.
    pub fn resolve_checked(self, base: &Path) -> Result<Option<super::CheckedPlanningConfig>> {
        let (planner, drama) = self.resolve_unchecked(base)?;
        planner
            .map(|planner| super::CheckedPlanningConfig::new(planner, drama))
            .transpose()
    }

    /// Resolve both independently configured functions, consuming their file inputs once.
    pub fn resolve(
        self,
        base: &Path,
    ) -> Result<(
        Option<PlanningConfig>,
        Option<
            crate::components::planning::drama::DramaConfig<
                crate::components::planning::drama::ConfigChecked,
            >,
        >,
    )> {
        let (planner, drama) = self.resolve_unchecked(base)?;
        if let Some(planner) = &planner {
            planner.validate()?;
        }
        Ok((planner, drama))
    }

    fn resolve_unchecked(
        self,
        base: &Path,
    ) -> Result<(
        Option<PlanningConfig>,
        Option<
            crate::components::planning::drama::DramaConfig<
                crate::components::planning::drama::ConfigChecked,
            >,
        >,
    )> {
        let planner = planner(
            base,
            self.planner,
            self.drama_designer.enabled,
            self.drama_designer.characterizations_enabled,
        )?;
        let drama = checked_drama(base, self.drama_designer, planner.as_ref())?;
        Ok((planner, drama))
    }
}
fn planner(
    base: &Path,
    raw: RawPlanner,
    drama_enabled: bool,
    characterizations_enabled: bool,
) -> Result<Option<PlanningConfig>> {
    if !raw.enabled {
        return Ok(None);
    }
    let mut loaded = BTreeMap::new();
    for task in PlanningTask::VARIANTS.iter().copied().filter(|task| {
        task.uses_planner_instructions()
            && (*task == PlanningTask::Background
                || (drama_enabled
                    && (*task != PlanningTask::Characterizations || characterizations_enabled)))
    }) {
        let files = raw.instructions_files.get(&task).ok_or_else(|| {
            Error::InvalidConfiguration(format!(
                "missing planner.instructions_files.{}",
                task.configuration_key()
            ))
        })?;
        loaded.insert(task, instructions(base, files)?);
    }
    let config = PlanningConfig {
        instructions: loaded,
        characters: raw.characters,
        input_windows: raw.input_windows,
    };
    Ok(Some(config))
}
fn checked_drama(
    base: &Path,
    raw: RawDrama,
    planner: Option<&PlanningConfig>,
) -> Result<
    Option<
        crate::components::planning::drama::DramaConfig<
            crate::components::planning::drama::ConfigChecked,
        >,
    >,
> {
    if !raw.enabled {
        return Ok(None);
    }
    let planner = planner
        .ok_or_else(|| Error::InvalidConfiguration("enabled drama requires planner".into()))?;
    Ok(Some(drama(base, raw)?.check(&planner.characters)?))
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
) -> Result<crate::components::planning::drama::events::CreativeTaskConfig> {
    Ok(
        crate::components::planning::drama::events::CreativeTaskConfig {
            candidate_count: r.candidate_count,
            recent_events: r.recent_events,
            history_window: r.history_window,
            timeout_seconds: r.timeout_seconds,
            instructions: instructions(base, &r.instructions_files)?,
        },
    )
}
fn designer(
    base: &Path,
    r: &RawDesigner,
) -> Result<crate::components::planning::drama::events::CreativePlanningConfig> {
    Ok(
        crate::components::planning::drama::events::CreativePlanningConfig {
            opening_review_enabled: r.opening_review_enabled,
            opening: creative(base, &r.opening)?,
            setups: creative(base, &r.setups)?,
            payoff: creative(base, &r.payoff)?,
            review: creative(base, &r.review)?,
            revision: creative(base, &r.revision)?,
        },
    )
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
    diversity: crate::components::planning::drama::DiversityConfig,
    window: usize,
    minimum_samples: usize,
    persona_pressure: f64,
    cooldown_turns: usize,
    activity_time: crate::components::planning::drama::time::ActivityTimeConfig,
    max_direction_actors: usize,
    sampling_seed: String,
    co_observe_permille: u64,
}

fn drama(base: &Path, d: RawDrama) -> Result<crate::components::planning::drama::DramaConfig> {
    let v = d.intervention;
    let intervention = crate::components::planning::drama::InterventionConfig {
        activity_coupling: crate::components::planning::drama::ActivityCouplingConfig {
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
    Ok(crate::components::planning::drama::DramaConfig::new(
        crate::components::planning::characterization::Config {
            enabled: d.characterizations_enabled,
            candidates: serde_json::from_str(&read(base, &d.characterization_catalog_file)?)?,
        },
        designer(base, &d.event_designer)?,
        intervention,
        d.enabled,
        serde_json::from_str(&read(base, &d.catalog_file)?)?,
        d.turn_pressure,
        d.minute_cap,
        d.minutes_per_pressure,
        d.probability_divisor,
        d.actor_history_window,
        d.facet_history_window,
        d.cast_size_weights,
    ))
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
) -> Result<
    Option<
        crate::components::planning::drama::DramaConfig<
            crate::components::planning::drama::ConfigChecked,
        >,
    >,
> {
    let file = PlanningConfigFile::load(path).map_err(|error| error.at_file(path))?;
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    file.resolve(base)
        .map(|(_, drama)| drama)
        .map_err(|error| error.at_file(path))
}
