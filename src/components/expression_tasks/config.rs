//! Explicit per-instance inputs and model-specific rule sets.
use crate::{
    components::context::HistorySelection,
    config::{Error, Result},
};

use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextConfig {
    pub scene: bool,
    pub recent_turns: usize,
    pub include_target_narrative: bool,
    pub world: WorldMode,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WorldMode {
    None,
    Review,
}
/// Marker for an expression task configuration whose fields and ruleset have been checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskChecked;

#[derive(Debug, Clone)]
pub struct TaskConfigData {
    pub id: String,
    pub enabled: bool,
    pub writer_model: String,
    pub instructions: String,
    pub context: ContextConfig,
    pub ruleset: RuleSet,
}

/// Expression task configuration with typestate tracking static validation.
///
/// ```compile_fail
/// use nekos::components::expression_tasks::config::{TaskChecked, TaskConfig};
/// fn mutate_checked(task: &mut TaskConfig<TaskChecked>) {
///     task.id.clear();
/// }
/// ```
#[derive(Debug, Clone)]
pub struct TaskConfig<State = nekos_contracts::state::Unchecked> {
    data: TaskConfigData,
    _state: State,
}

impl TaskConfig {
    pub fn new(data: TaskConfigData) -> Self {
        Self {
            data,
            _state: nekos_contracts::state::Unchecked,
        }
    }
    pub fn check(self) -> Result<TaskConfig<TaskChecked>> {
        self.check_fields()?;
        self.data
            .ruleset
            .validate()
            .map_err(|e| e.at_field(format!("expression_tasks.{}", self.data.id)))?;
        Ok(TaskConfig {
            data: self.data,
            _state: TaskChecked,
        })
    }
    fn check_fields(&self) -> Result<()> {
        if self.data.id.trim().is_empty()
            || self.data.writer_model.trim().is_empty()
            || self.data.instructions.trim().is_empty()
            || self.data.context.recent_turns > 1000
        {
            return Err(invalid(
                "expression task requires ID, writer model, instructions and context window <=1000",
            ));
        }
        Ok(())
    }
    fn check_with_validated_ruleset(self) -> Result<TaskConfig<TaskChecked>> {
        self.check_fields()?;
        Ok(TaskConfig {
            data: self.data,
            _state: TaskChecked,
        })
    }
}

impl std::ops::Deref for TaskConfig {
    type Target = TaskConfigData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl std::ops::DerefMut for TaskConfig {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.data
    }
}

impl TaskConfig<TaskChecked> {
    pub fn into_unchecked(self) -> TaskConfig {
        TaskConfig {
            data: self.data,
            _state: nekos_contracts::state::Unchecked,
        }
    }
}

impl std::ops::Deref for TaskConfig<TaskChecked> {
    type Target = TaskConfigData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleSet {
    pub version: u32,
    pub speakers: Vec<String>,
    pub aliases: BTreeMap<String, String>,
    pub rules: Vec<Rule>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(try_from = "RawRule")]
pub struct Rule {
    pub id: String,
    pub enabled: bool,
    pub actors: Vec<String>,
    pub definition: String,
    pub repair: String,
    pub decision: DecisionConfig,
}
/// Runtime decisions contain only explicit statistical groups.
#[derive(Debug, Clone, Serialize)]
pub enum DecisionConfig {
    Always,
    Frequency { groups: Vec<Group> },
}
#[derive(Debug, Clone, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub enum GroupId {
    Named(String),
    Personal(String),
}
#[derive(Debug, Clone, Serialize)]
pub struct Group {
    pub id: GroupId,
    pub actors: Vec<String>,
    pub horizon: HistorySelection,
    pub speaking_turn_window: usize,
    pub minimum_samples: usize,
    pub allowed_hits: usize,
    pub probability_step: f64,
    pub eligibility: Eligibility,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    id: String,
    enabled: bool,
    actors: Vec<String>,
    definition: String,
    repair: String,
    decision: RawDecision,
}
#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
enum RawDecision {
    Always,
    Frequency {
        personal: Personal,
        groups: Vec<RawGroup>,
    },
}
#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
enum Personal {
    Disabled,
    Enabled {
        horizon: HistorySelection,
        speaking_turn_window: usize,
        minimum_samples: usize,
        allowed_hits: usize,
        probability_step: f64,
    },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGroup {
    id: String,
    actors: Vec<String>,
    horizon: HistorySelection,
    speaking_turn_window: usize,
    minimum_samples: usize,
    allowed_hits: usize,
    probability_step: f64,
    eligibility: Eligibility,
}
impl TryFrom<RawRule> for Rule {
    type Error = Error;
    fn try_from(raw: RawRule) -> Result<Self> {
        let decision = match raw.decision {
            RawDecision::Always => DecisionConfig::Always,
            RawDecision::Frequency { personal, groups } => {
                let mut groups: Vec<_> = groups
                    .into_iter()
                    .map(|g| Group {
                        id: GroupId::Named(g.id),
                        actors: g.actors,
                        horizon: g.horizon,
                        speaking_turn_window: g.speaking_turn_window,
                        minimum_samples: g.minimum_samples,
                        allowed_hits: g.allowed_hits,
                        probability_step: g.probability_step,
                        eligibility: g.eligibility,
                    })
                    .collect();
                if let Personal::Enabled {
                    horizon,
                    speaking_turn_window,
                    minimum_samples,
                    allowed_hits,
                    probability_step,
                } = personal
                {
                    check_window(
                        speaking_turn_window,
                        minimum_samples,
                        allowed_hits,
                        probability_step,
                    )?;
                    check_horizon(horizon)?;
                    groups.extend(raw.actors.iter().map(|actor| Group {
                        id: GroupId::Personal(actor.clone()),
                        actors: vec![actor.clone()],
                        horizon,
                        speaking_turn_window,
                        minimum_samples,
                        allowed_hits,
                        probability_step,
                        eligibility: Eligibility::CurrentMember,
                    }));
                }
                DecisionConfig::Frequency { groups }
            }
        };
        Ok(Self {
            id: raw.id,
            enabled: raw.enabled,
            actors: raw.actors,
            definition: raw.definition,
            repair: raw.repair,
            decision,
        })
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Eligibility {
    CurrentMember,
    HistoricalOccurrence,
}
fn invalid(message: impl Into<String>) -> Error {
    Error::InvalidConfiguration(message.into())
}
impl RuleSet {
    pub fn canonical<'a>(&'a self, name: &'a str) -> Option<&'a str> {
        self.speakers
            .iter()
            .find(|s| s.as_str() == name)
            .map(String::as_str)
            .or_else(|| self.aliases.get(name).map(String::as_str))
    }
    fn validate(&self) -> Result<()> {
        if self.version != 2
            || !crate::components::has_unique_trimmed_names(&self.speakers)
            || self.rules.is_empty()
            || self.aliases.iter().any(|(a, b)| {
                a.is_empty()
                    || a.trim() != a
                    || self.speakers.contains(a)
                    || !self.speakers.contains(b)
            })
        {
            return Err(invalid(
                "expression ruleset requires version 2, distinct speakers, valid aliases and rules",
            ));
        }
        let mut ids = std::collections::BTreeSet::new();
        for r in &self.rules {
            if r.id.trim().is_empty()
                || !ids.insert(&r.id)
                || !crate::components::has_unique_trimmed_names(&r.actors)
                || r.actors.iter().any(|a| !self.speakers.contains(a))
                || r.definition.trim().is_empty()
                || r.repair.trim().is_empty()
            {
                return Err(invalid(
                    "expression rule requires unique ID, explicit actors, definition and repair",
                ));
            }
            if let DecisionConfig::Frequency { groups } = &r.decision {
                let mut group_ids = std::collections::BTreeSet::new();
                for g in groups {
                    if matches!(&g.id, GroupId::Named(id) | GroupId::Personal(id) if id.trim().is_empty())
                        || !group_ids.insert(&g.id)
                        || !crate::components::has_unique_trimmed_names(&g.actors)
                        || g.actors.iter().any(|a| !r.actors.contains(a))
                    {
                        return Err(invalid(
                            "expression groups require unique IDs and explicit rule members",
                        ));
                    }
                    check_window(
                        g.speaking_turn_window,
                        g.minimum_samples,
                        g.allowed_hits,
                        g.probability_step,
                    )?;
                    check_horizon(g.horizon)?;
                }
            }
        }
        Ok(())
    }
}
fn check_horizon(horizon: HistorySelection) -> Result<()> {
    if !horizon.is_valid() {
        return Err(invalid("expression horizon must be 1..=1000 or full"));
    }
    Ok(())
}
fn check_window(
    speaking_turn_window: usize,
    minimum: usize,
    allowed_hits: usize,
    probability_step: f64,
) -> Result<()> {
    if speaking_turn_window == 0
        || speaking_turn_window > 1000
        || minimum > speaking_turn_window
        || allowed_hits > speaking_turn_window
        || !probability_step.is_finite()
        || probability_step <= 0.0
        || probability_step > 1.0
    {
        return Err(invalid(
            "invalid expression window, thresholds or probability step",
        ));
    }
    Ok(())
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawTask {
    id: String,
    enabled: bool,
    writer_model: String,
    instructions_files: Vec<PathBuf>,
    context: ContextConfig,
    ruleset_file: PathBuf,
}
impl RawTask {
    pub fn resolve(self, base: &Path) -> Result<TaskConfig<TaskChecked>> {
        let path = base.join(self.ruleset_file);
        let text = crate::config::files::read_path(&path)?;
        let ruleset: RuleSet =
            serde_json::from_str(&text).map_err(|e| invalid(e.to_string()).at_file(&path))?;
        ruleset.validate().map_err(|e| e.at_file(&path))?;
        TaskConfig::new(TaskConfigData {
            id: self.id,
            enabled: self.enabled,
            writer_model: self.writer_model,
            instructions: crate::components::prompt::instructions(base, &self.instructions_files)?,
            context: self.context,
            ruleset,
        })
        .check_with_validated_ruleset()
    }
}
