//! Planning instruction sources, drama policies and their file boundary.
use super::PlanningConfig;
use crate::components::context::{HistoryPolicy, PrefixScope};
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

pub const PLANNING_CONFIG_VERSION: u32 = 17;
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanningConfigFile {
    version: u32,
    planner: RawPlanner,
    drama_designer: RawDrama,
    relationship_characterizations: RawRelationships,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRelationships {
    enabled: bool,
    base_probability: f64,
    missed_probability_step: f64,
    candidate_catalog_file: PathBuf,
    group_catalog_file: PathBuf,
    writer_contract_file: PathBuf,
}

impl RawRelationships {
    fn resolve(self, base: &Path) -> Result<crate::components::planning::relationship::Config> {
        if !self.enabled {
            return Ok(crate::components::planning::relationship::Config {
                enabled: false,
                base_probability: self.base_probability,
                missed_probability_step: self.missed_probability_step,
                candidates: Vec::new(),
                groups: Vec::new(),
                writer_contract: String::new(),
            });
        }
        let candidates = serde_json::from_str(&read(base, &self.candidate_catalog_file)?)
            .map_err(|source| Error::InvalidConfiguration(source.to_string()))
            .map_err(|error| error.at_file(&base.join(&self.candidate_catalog_file)))?;
        let groups = serde_json::from_str(&read(base, &self.group_catalog_file)?)
            .map_err(|source| Error::InvalidConfiguration(source.to_string()))
            .map_err(|error| error.at_file(&base.join(&self.group_catalog_file)))?;
        let writer_contract = read(base, &self.writer_contract_file)?.trim().to_owned();
        Ok(crate::components::planning::relationship::Config {
            enabled: self.enabled,
            base_probability: self.base_probability,
            missed_probability_step: self.missed_probability_step,
            candidates,
            groups,
            writer_contract,
        })
    }
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBackgroundContext {
    history: HistoryPolicy,
    prefix_scope: PrefixScope,
    contract_file: PathBuf,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMetricWindowContext {
    history: HistoryPolicy,
    metric_window: usize,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawOpportunityWindowContext {
    history: HistoryPolicy,
    opportunity_window: usize,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawHistoryContext {
    history: HistoryPolicy,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPlanner {
    enabled: bool,
    characters: Vec<String>,
    protocol_correction_file: PathBuf,
    instructions_files: BTreeMap<PlanningTask, Vec<PathBuf>>,
    background: RawBackgroundContext,
    persona: RawMetricWindowContext,
    relationships: RawOpportunityWindowContext,
    characterizations: RawMetricWindowContext,
    interaction: RawHistoryContext,
    events: RawHistoryContext,
    turn_tone: RawHistoryContext,
    environment_gate: RawHistoryContext,
    wish_gate: RawHistoryContext,
    input_constraints: RawHistoryContext,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDrama {
    enabled: bool,
    facet_catalog_file: PathBuf,
    characterizations_enabled: bool,
    characterization_preference_probability: f64,
    characterization_catalog_file: PathBuf,
    writer_contracts_file: PathBuf,

    event_designer: RawDesigner,
    intervention: RawIntervention,
    turn_pressure: f64,
    minute_cap: f64,
    minutes_per_pressure: f64,
    probability_divisor: f64,
    cast_size_weights: crate::components::planning::drama::CastSizeWeights,
}
impl PlanningConfigFile {
    pub fn parse(source: &str) -> Result<Self> {
        let file: Self = files::parse(source)?;
        if file.version != PLANNING_CONFIG_VERSION {
            return Err(Error::InvalidConfiguration(format!(
                "unsupported planning config version {}; only v{} is supported",
                file.version, PLANNING_CONFIG_VERSION
            )));
        }
        Ok(file)
    }
    pub fn load(path: &Path) -> Result<Self> {
        let source = files::read_path(path).map_err(|error| error.at_file(path))?;
        Self::parse(&source).map_err(|error| error.at_file(path))
    }
    pub fn planner(self, base: &Path) -> Result<Option<PlanningConfig>> {
        let planning = planner(
            base,
            self.planner,
            self.drama_designer.enabled,
            self.drama_designer.characterizations_enabled,
            &self.drama_designer.event_designer,
            self.relationship_characterizations,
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
            &self.drama_designer.event_designer,
            self.relationship_characterizations,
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
    designer: &RawDesigner,
    raw_relationships: RawRelationships,
) -> Result<Option<PlanningConfig>> {
    if !raw.enabled {
        return Ok(None);
    }
    let relationships = raw_relationships.resolve(base)?;
    let mut loaded = BTreeMap::new();
    for task in PlanningTask::VARIANTS.iter().copied().filter(|task| {
        task.uses_planner_instructions()
            && (*task == PlanningTask::Background
                || (*task == PlanningTask::Relationships && relationships.enabled)
                || (*task == PlanningTask::InputConstraints
                    && (relationships.enabled || drama_enabled))
                || (drama_enabled
                    && *task != PlanningTask::Relationships
                    && *task != PlanningTask::InputConstraints
                    && (*task != PlanningTask::Characterizations || characterizations_enabled)
                    && (*task != PlanningTask::TurnTone
                        || designer.facet_comedy.enabled
                        || designer.reactive_comedy.enabled
                        || designer.environment.enabled
                        || designer.wish.enabled)
                    && (*task != PlanningTask::EnvironmentGate || designer.environment.enabled)
                    && (*task != PlanningTask::WishGate || designer.wish.enabled)))
    }) {
        let files = raw.instructions_files.get(&task).ok_or_else(|| {
            Error::InvalidConfiguration(format!(
                "missing planner.instructions_files.{}",
                task.configuration_key()
            ))
        })?;
        loaded.insert(task, instructions(base, files)?);
    }
    let protocol_correction = read(base, &raw.protocol_correction_file)?
        .trim()
        .to_owned();
    let background_contract = read(base, &raw.background.contract_file)?
        .trim()
        .to_owned();
    let config = PlanningConfig::from_data(super::PlanningConfigData {
        instructions: loaded,
        characters: raw.characters,
        protocol_correction,
        background: super::BackgroundContextConfig {
            history: raw.background.history,
            prefix_scope: raw.background.prefix_scope,
            contract: background_contract,
        },
        histories: super::PlannerHistoryConfig {
            persona: raw.persona.history,
            relationships: raw.relationships.history,
            characterizations: raw.characterizations.history,
            interaction: raw.interaction.history,
            events: raw.events.history,
            turn_tone: raw.turn_tone.history,
            environment_gate: raw.environment_gate.history,
            wish_gate: raw.wish_gate.history,
            input_constraints: raw.input_constraints.history,
        },
        persona_metric_window: raw.persona.metric_window,
        relationships_opportunity_window: raw.relationships.opportunity_window,
        characterizations_metric_window: raw.characterizations.metric_window,
        relationships,
    });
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
        if !raw.characterization_preference_probability.is_finite()
            || !(0.0..=1.0).contains(&raw.characterization_preference_probability)
        {
            return Err(Error::InvalidConfiguration(
                "characterization_preference_probability must be finite and within [0.0, 1.0]"
                    .into(),
            ));
        }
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
    history: HistoryPolicy,
    timeout_seconds: u64,
    instructions_files: Vec<PathBuf>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawComedyStep {
    history: HistoryPolicy,
    timeout_seconds: u64,
    instructions_files: Vec<PathBuf>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawReactiveComedy {
    enabled: bool,
    probability: f64,
    candidate_count: usize,
    history: HistoryPolicy,
    timeout_seconds: u64,
    instructions_files: Vec<PathBuf>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawComedyEscalation {
    enabled: bool,
    soft_beats: usize,
    hard_max_beats: usize,
    history: HistoryPolicy,
    timeout_seconds: u64,
    instructions_files: Vec<PathBuf>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEnvironment {
    enabled: bool,
    entry_probability: f64,
    offbeat_probability: f64,
    turn_pressure: f64,
    minute_cap: f64,
    minutes_per_pressure: f64,
    probability_divisor: f64,
    cooldown_turns: usize,
    dedup_window: usize,
    candidate_count: usize,
    history: HistoryPolicy,
    timeout_seconds: u64,
    instructions_files: Vec<PathBuf>,
    writer_contract_file: PathBuf,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSetups {
    candidate_count: usize,
    max_active_hooks: usize,
    max_scheduled_hooks: usize,
    history: HistoryPolicy,
    timeout_seconds: u64,
    instructions_files: Vec<PathBuf>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPayoff {
    candidate_count: usize,
    history: HistoryPolicy,
    timeout_seconds: u64,
    backoff_schedule_turns: Vec<usize>,
    player_reject_backoff_turns: Vec<usize>,
    ordinary_priority_pressure: f64,
    instructions_files: Vec<PathBuf>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDesigner {
    comedy_review_enabled: bool,
    facet_comedy: crate::components::planning::drama::events::FacetComedyConfig,
    comedy: RawCreative,
    setups: RawSetups,
    payoff: RawPayoff,
    comedy_review: RawComedyStep,
    comedy_revision: RawComedyStep,
    reactive_comedy: RawReactiveComedy,
    comedy_escalation: RawComedyEscalation,
    environment: RawEnvironment,
    wish: RawWish,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWish {
    enabled: bool,
    target_pool_size: usize,
    max_dormant_wishes: usize,
    max_dormant_turns: usize,
    max_unperformed_attempts: usize,
    generation_cooldown_turns: usize,
    surface_cooldown_turns: usize,
    dedup_window: usize,
    turn_pressure: f64,
    minute_cap: f64,
    minutes_per_pressure: f64,
    probability_divisor: f64,
    history: HistoryPolicy,
    timeout_seconds: u64,
    instructions_files: Vec<PathBuf>,
    writer_contracts_file: PathBuf,
    partner_selection: crate::components::planning::drama::WishPartnerSelectionConfig,
}
fn creative(
    base: &Path,
    r: &RawCreative,
    load_instructions: bool,
) -> Result<crate::components::planning::drama::events::CreativeTaskConfig> {
    Ok(
        crate::components::planning::drama::events::CreativeTaskConfig {
            candidate_count: r.candidate_count,
            history: r.history,
            timeout_seconds: r.timeout_seconds,
            instructions: if load_instructions {
                instructions(base, &r.instructions_files)?
            } else {
                String::new()
            },
        },
    )
}
fn comedy_step(
    base: &Path,
    r: &RawComedyStep,
    load_instructions: bool,
) -> Result<crate::components::planning::drama::events::ComedyStepConfig> {
    Ok(
        crate::components::planning::drama::events::ComedyStepConfig {
            history: r.history,
            timeout_seconds: r.timeout_seconds,
            instructions: if load_instructions {
                instructions(base, &r.instructions_files)?
            } else {
                String::new()
            },
        },
    )
}
fn reactive_comedy(
    base: &Path,
    r: &RawReactiveComedy,
) -> Result<crate::components::planning::drama::events::ReactiveComedyConfig> {
    Ok(
        crate::components::planning::drama::events::ReactiveComedyConfig {
            enabled: r.enabled,
            probability: r.probability,
            candidate_count: r.candidate_count,
            history: r.history,
            timeout_seconds: r.timeout_seconds,
            instructions: if r.enabled {
                instructions(base, &r.instructions_files)?
            } else {
                String::new()
            },
        },
    )
}
fn comedy_escalation(
    base: &Path,
    r: &RawComedyEscalation,
) -> Result<crate::components::planning::drama::events::ComedyEscalationConfig> {
    Ok(
        crate::components::planning::drama::events::ComedyEscalationConfig {
            enabled: r.enabled,
            soft_beats: r.soft_beats,
            hard_max_beats: r.hard_max_beats,
            history: r.history,
            timeout_seconds: r.timeout_seconds,
            instructions: if r.enabled {
                instructions(base, &r.instructions_files)?
            } else {
                String::new()
            },
        },
    )
}
fn environment(
    base: &Path,
    r: &RawEnvironment,
) -> Result<crate::components::planning::drama::events::EnvironmentConfig> {
    Ok(
        crate::components::planning::drama::events::EnvironmentConfig {
            enabled: r.enabled,
            entry_probability: r.entry_probability,
            offbeat_probability: r.offbeat_probability,
            turn_pressure: r.turn_pressure,
            minute_cap: r.minute_cap,
            minutes_per_pressure: r.minutes_per_pressure,
            probability_divisor: r.probability_divisor,
            cooldown_turns: r.cooldown_turns,
            dedup_window: r.dedup_window,
            candidate_count: r.candidate_count,
            history: r.history,
            timeout_seconds: r.timeout_seconds,
            instructions: if r.enabled {
                instructions(base, &r.instructions_files)?
            } else {
                String::new()
            },
            writer_contract: if r.enabled {
                read(base, &r.writer_contract_file)?.trim().to_owned()
            } else {
                String::new()
            },
        },
    )
}
fn wish(
    base: &Path,
    r: &RawWish,
) -> Result<crate::components::planning::drama::events::WishConfig> {
    Ok(crate::components::planning::drama::events::WishConfig {
        enabled: r.enabled,
        target_pool_size: r.target_pool_size,
        max_dormant_wishes: r.max_dormant_wishes,
        max_dormant_turns: r.max_dormant_turns,
        max_unperformed_attempts: r.max_unperformed_attempts,
        generation_cooldown_turns: r.generation_cooldown_turns,
        surface_cooldown_turns: r.surface_cooldown_turns,
        dedup_window: r.dedup_window,
        turn_pressure: r.turn_pressure,
        minute_cap: r.minute_cap,
        minutes_per_pressure: r.minutes_per_pressure,
        probability_divisor: r.probability_divisor,
        history: r.history,
        timeout_seconds: r.timeout_seconds,
        instructions: if r.enabled {
            instructions(base, &r.instructions_files)?
        } else {
            String::new()
        },
        writer_contracts: if r.enabled {
            Some(
                serde_json::from_str(&read(base, &r.writer_contracts_file)?)
                    .map_err(|source| Error::InvalidConfiguration(source.to_string()))
                    .map_err(|error| error.at_file(&base.join(&r.writer_contracts_file)))?,
            )
        } else {
            None
        },
        partner_selection: r.partner_selection.clone(),
    })
}
fn setups(
    base: &Path,
    r: &RawSetups,
) -> Result<crate::components::planning::drama::events::SetupsConfig> {
    Ok(crate::components::planning::drama::events::SetupsConfig {
        candidate_count: r.candidate_count,
        max_active_hooks: r.max_active_hooks,
        max_scheduled_hooks: r.max_scheduled_hooks,
        history: r.history,
        timeout_seconds: r.timeout_seconds,
        instructions: instructions(base, &r.instructions_files)?,
    })
}
fn payoff(
    base: &Path,
    r: &RawPayoff,
) -> Result<crate::components::planning::drama::events::PayoffConfig> {
    Ok(crate::components::planning::drama::events::PayoffConfig {
        candidate_count: r.candidate_count,
        history: r.history,
        timeout_seconds: r.timeout_seconds,
        backoff_schedule_turns: r.backoff_schedule_turns.clone(),
        player_reject_backoff_turns: r.player_reject_backoff_turns.clone(),
        ordinary_priority_pressure: r.ordinary_priority_pressure,
        instructions: instructions(base, &r.instructions_files)?,
    })
}
fn designer(
    base: &Path,
    r: &RawDesigner,
) -> Result<crate::components::planning::drama::events::CreativePlanningConfig> {
    let comedy_review_active = r.comedy_review_enabled
        && (r.facet_comedy.enabled || r.reactive_comedy.enabled || r.comedy_escalation.enabled);
    Ok(
        crate::components::planning::drama::events::CreativePlanningConfig {
            comedy_review_enabled: r.comedy_review_enabled,
            facet_comedy: r.facet_comedy.clone(),
            comedy: creative(base, &r.comedy, r.facet_comedy.enabled)?,
            setups: setups(base, &r.setups)?,
            payoff: payoff(base, &r.payoff)?,
            comedy_review: comedy_step(base, &r.comedy_review, comedy_review_active)?,
            comedy_revision: comedy_step(base, &r.comedy_revision, comedy_review_active)?,
            reactive_comedy: reactive_comedy(base, &r.reactive_comedy)?,
            comedy_escalation: comedy_escalation(base, &r.comedy_escalation)?,
            environment: environment(base, &r.environment)?,
            wish: wish(base, &r.wish)?,
        },
    )
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCoupling {
    enabled: bool,
    history: HistoryPolicy,
    strong_coupling_allowed_facets: Vec<String>,
    instructions_files: Vec<PathBuf>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawIntervention {
    counterpart_selection: crate::components::planning::drama::CounterpartSelectionConfig,
    activity_coupling: RawCoupling,
    diversity: crate::components::planning::drama::DiversityConfig,
    cooldown_turns: usize,
    activity_time: crate::components::planning::drama::time::ActivityTimeConfig,
    max_direction_actors: usize,
    sampling_seed: String,
}

fn drama(base: &Path, d: RawDrama) -> Result<crate::components::planning::drama::DramaConfig> {
    let v = d.intervention;
    let sampling_seed = if v.sampling_seed == "branch" {
        None
    } else if v.sampling_seed.trim().is_empty() {
        return Err(Error::InvalidConfiguration(
            "sampling_seed must be a non-empty string or \"branch\"".into(),
        )
        .at_field("drama_designer.intervention.sampling_seed"));
    } else {
        Some(v.sampling_seed)
    };
    let intervention = crate::components::planning::drama::InterventionConfig {
        counterpart_selection: v.counterpart_selection,
        activity_coupling: crate::components::planning::drama::ActivityCouplingConfig {
            enabled: v.activity_coupling.enabled,
            history: v.activity_coupling.history,
            strong_coupling_allowed_facets: v.activity_coupling.strong_coupling_allowed_facets,
            instructions: if v.activity_coupling.enabled {
                instructions(base, &v.activity_coupling.instructions_files)?
            } else {
                String::new()
            },
        },
        diversity: v.diversity,
        cooldown_turns: v.cooldown_turns,
        activity_time: v.activity_time,
        max_direction_actors: v.max_direction_actors,
        sampling_seed,
    };
    let writer_contracts = serde_json::from_str(&read(base, &d.writer_contracts_file)?)
        .map_err(|source| Error::InvalidConfiguration(source.to_string()))
        .map_err(|error| error.at_file(&base.join(&d.writer_contracts_file)))?;
    Ok(crate::components::planning::drama::DramaConfig::new(
        crate::components::planning::characterization::Config {
            enabled: d.characterizations_enabled,
            characterization_preference_probability: d.characterization_preference_probability,
            candidates: if d.characterizations_enabled {
                serde_json::from_str(&read(base, &d.characterization_catalog_file)?)?
            } else {
                Vec::new()
            },
        },
        designer(base, &d.event_designer)?,
        intervention,
        d.enabled,
        serde_json::from_str(&read(base, &d.facet_catalog_file)?)?,
        d.turn_pressure,
        d.minute_cap,
        d.minutes_per_pressure,
        d.probability_divisor,
        d.cast_size_weights,
        writer_contracts,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_planning_toml_and_prompts_load_cleanly() {
        let path = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/planning.toml"));
        let file = PlanningConfigFile::load(path).unwrap();
        let checked = file
            .resolve_checked(Path::new(env!("CARGO_MANIFEST_DIR")))
            .unwrap()
            .unwrap();
        assert_eq!(checked.background.history, HistoryPolicy::Full);
        assert_eq!(
            checked.background_prefix_scope().as_option(),
            Some("background_full")
        );
        assert_eq!(
            checked.task_history(PlanningTask::WishGate),
            Some(HistoryPolicy::Compact {
                compaction_limit: 45000,
                retain_turns: 6
            })
        );
        assert_eq!(checked.persona_metric_window(), 8);
        assert_eq!(checked.relationships_opportunity_window(), 8);
        assert_eq!(checked.characterizations_metric_window(), 8);
        let drama = checked.drama().unwrap();
        assert_eq!(drama.event_designer().setups.max_active_hooks, 30);
        assert_eq!(
            drama.intervention().activity_coupling.history,
            HistoryPolicy::Compact {
                compaction_limit: 12000,
                retain_turns: 8
            }
        );
        assert!(drama.event_designer().wish.enabled);
        assert!(drama.facets().iter().any(|f| f.wish_eligible));
        assert_eq!(
            checked.protocol_correction(),
            "Repair only this component. Nothing was committed. Preserve valid decisions."
        );
        assert_eq!(
            checked.background.contract,
            "仅写离屏变化与跳时终态，不为前台建条目，不重演跳时中间经过。"
        );
        let contracts = checked.writer_contracts();
        assert!(contracts.drama.is_some());
        assert!(contracts.environment.is_some());
        assert!(contracts.wish.is_some());
        assert!(contracts.relationship.is_some());
    }

    #[test]
    fn rejects_v16_and_invalid_logical_window_combinations() {
        let source = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/planning.toml"
        ))
        .unwrap();
        let v16 = source.replacen("version = 17", "version = 16", 1);
        assert_ne!(v16, source);
        assert!(PlanningConfigFile::parse(&v16).is_err());

        let under_retained = source.replacen(
            "history = { compaction_limit = 55000, retain_turns = 8 }\nmetric_window = 8",
            "history = { compaction_limit = 55000, retain_turns = 4 }\nmetric_window = 8",
            1,
        );
        let file = PlanningConfigFile::parse(&under_retained).unwrap();
        let err = file
            .resolve_checked(Path::new(env!("CARGO_MANIFEST_DIR")))
            .unwrap_err();
        assert!(err.to_string().contains("planner.persona.metric_window"));
    }

    #[test]
    fn disabled_optional_features_require_declared_file_keys_but_skip_reading_them() {
        let source = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/planning.toml"
        ))
        .unwrap();
        // Omitting a declared *_file key fails TOML parsing even when the feature is disabled.
        let missing_wish_contract = source
            .replacen(
                "[drama_designer.event_designer.wish]\nenabled = true",
                "[drama_designer.event_designer.wish]\nenabled = false",
                1,
            )
            .replacen(
                "writer_contracts_file = \"prompts/planning/wish-writer-contracts.json\"\n",
                "",
                1,
            );
        assert!(PlanningConfigFile::parse(&missing_wish_contract).is_err());

        // When disabled, pointing *_file to nonexistent files succeeds and yields None contracts.
        let disabled_optionals = source
            .replacen(
                "[drama_designer.event_designer.environment]\nenabled = true",
                "[drama_designer.event_designer.environment]\nenabled = false",
                1,
            )
            .replacen(
                "writer_contract_file = \"prompts/planning/environment-writer-contract.md\"",
                "writer_contract_file = \"prompts/planning/does-not-exist-env.md\"",
                1,
            )
            .replacen(
                "[drama_designer.event_designer.wish]\nenabled = true",
                "[drama_designer.event_designer.wish]\nenabled = false",
                1,
            )
            .replacen(
                "writer_contracts_file = \"prompts/planning/wish-writer-contracts.json\"",
                "writer_contracts_file = \"prompts/planning/does-not-exist-wish.json\"",
                1,
            )
            .replacen(
                "[relationship_characterizations]\nenabled = true",
                "[relationship_characterizations]\nenabled = false",
                1,
            )
            .replacen(
                "writer_contract_file = \"prompts/planning/relationship-writer-contract.md\"",
                "writer_contract_file = \"prompts/planning/does-not-exist-rel.md\"",
                1,
            );
        let checked = PlanningConfigFile::parse(&disabled_optionals)
            .unwrap()
            .resolve_checked(Path::new(env!("CARGO_MANIFEST_DIR")))
            .unwrap()
            .unwrap();
        let contracts = checked.writer_contracts();
        assert!(contracts.drama.is_some());
        assert!(contracts.environment.is_none());
        assert!(contracts.wish.is_none());
        assert!(contracts.relationship.is_none());

        // Disabling drama skips reading drama writer_contracts_file too.
        let disabled_drama = source
            .replacen(
                "[drama_designer]\nenabled = true",
                "[drama_designer]\nenabled = false",
                1,
            )
            .replacen(
                "writer_contracts_file = \"prompts/planning/drama-writer-contracts.json\"",
                "writer_contracts_file = \"prompts/planning/does-not-exist-drama.json\"",
                1,
            );
        let checked_no_drama = PlanningConfigFile::parse(&disabled_drama)
            .unwrap()
            .resolve_checked(Path::new(env!("CARGO_MANIFEST_DIR")))
            .unwrap()
            .unwrap();
        assert!(checked_no_drama.writer_contracts().drama.is_none());
    }
}
