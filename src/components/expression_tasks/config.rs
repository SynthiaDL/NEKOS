//! Explicit per-instance inputs and model-specific rule sets.
use crate::config::{Error, Result};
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
    pub candidate: bool,
    pub world: WorldMode,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WorldMode {
    None,
    Review,
}
#[derive(Debug, Clone)]
pub struct TaskConfig {
    pub id: String,
    pub enabled: bool,
    pub writer_model: String,
    pub instructions: String,
    pub question: String,
    pub context: ContextConfig,
    pub ruleset: RuleSet,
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
    pub horizon: Horizon,
    pub window: usize,
    pub minimum_samples: usize,
    pub allowance: usize,
    pub step: f64,
    pub eligibility: Eligibility,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum Horizon {
    Full,
    Recent { turns: usize },
}
impl Horizon {
    pub(super) fn start(&self, length: usize) -> usize {
        match self {
            Self::Full => 0,
            Self::Recent { turns } => length.saturating_sub(*turns),
        }
    }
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
        horizon: Horizon,
        window: usize,
        minimum_samples: usize,
        allowance: usize,
        step: f64,
    },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGroup {
    id: String,
    actors: Vec<String>,
    horizon: Horizon,
    window: usize,
    minimum_samples: usize,
    allowance: usize,
    step: f64,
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
                        window: g.window,
                        minimum_samples: g.minimum_samples,
                        allowance: g.allowance,
                        step: g.step,
                        eligibility: g.eligibility,
                    })
                    .collect();
                if let Personal::Enabled {
                    horizon,
                    window,
                    minimum_samples,
                    allowance,
                    step,
                } = personal
                {
                    check_window(window, minimum_samples, allowance, step)?;
                    check_horizon(&horizon)?;
                    groups.extend(raw.actors.iter().map(|actor| Group {
                        id: GroupId::Personal(actor.clone()),
                        actors: vec![actor.clone()],
                        horizon: horizon.clone(),
                        window,
                        minimum_samples,
                        allowance,
                        step,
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
fn names(values: &[String]) -> bool {
    !values.is_empty()
        && values.iter().all(|s| !s.trim().is_empty())
        && values
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            == values.len()
}
impl TaskConfig {
    pub fn validate(&self) -> Result<()> {
        if self.id.trim().is_empty()
            || self.writer_model.trim().is_empty()
            || self.instructions.trim().is_empty()
            || self.question.trim().is_empty()
            || self.context.recent_turns > 1000
        {
            return Err(invalid(
                "expression task requires ID, writer model, instructions, question and context window <=1000",
            ));
        }
        self.ruleset
            .validate()
            .map_err(|e| e.at_field(format!("expression_tasks.{}", self.id)))
    }
    pub fn validate_writer(&self, model: &str) -> Result<()> {
        if self.writer_model != model {
            return Err(invalid(format!(
                "expression_tasks.{}.writer_model {:?} does not match draft model {model:?}",
                self.id, self.writer_model
            )));
        }
        Ok(())
    }
    pub fn validate_actors(&self, actors: &[String]) -> Result<()> {
        if self.ruleset.speakers.iter().any(|speaker| {
            !actors
                .iter()
                .any(|a| self.ruleset.canonical(a) == Some(speaker.as_str()))
        }) {
            return Err(invalid(format!(
                "expression_tasks.{} has unknown actors",
                self.id
            )));
        }
        Ok(())
    }
}
impl RuleSet {
    pub fn canonical<'a>(&'a self, name: &'a str) -> Option<&'a str> {
        self.speakers
            .iter()
            .find(|s| s.as_str() == name)
            .map(String::as_str)
            .or_else(|| self.aliases.get(name).map(String::as_str))
    }
    pub fn validate(&self) -> Result<()> {
        if self.version != 1
            || !names(&self.speakers)
            || self.rules.is_empty()
            || self.aliases.iter().any(|(a, b)| {
                a.trim().is_empty() || self.speakers.contains(a) || !self.speakers.contains(b)
            })
        {
            return Err(invalid(
                "expression ruleset requires version 1, distinct speakers, valid aliases and rules",
            ));
        }
        let mut ids = std::collections::BTreeSet::new();
        for r in &self.rules {
            if r.id.trim().is_empty()
                || !ids.insert(&r.id)
                || !names(&r.actors)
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
                        || !names(&g.actors)
                        || g.actors.iter().any(|a| !r.actors.contains(a))
                    {
                        return Err(invalid(
                            "expression groups require unique IDs and explicit rule members",
                        ));
                    }
                    check_window(g.window, g.minimum_samples, g.allowance, g.step)?;
                    check_horizon(&g.horizon)?;
                }
            }
        }
        Ok(())
    }
}
fn check_horizon(horizon: &Horizon) -> Result<()> {
    if matches!(horizon, Horizon::Recent { turns } if *turns == 0 || *turns > 1000) {
        return Err(invalid("expression horizon must be 1..1000 or full"));
    }
    Ok(())
}
fn check_window(window: usize, minimum: usize, allowance: usize, step: f64) -> Result<()> {
    if window == 0
        || window > 1000
        || minimum > window
        || allowance > window
        || !step.is_finite()
        || step <= 0.0
        || step > 1.0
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
    question_file: PathBuf,
    context: ContextConfig,
    ruleset_file: PathBuf,
}
impl RawTask {
    pub fn resolve(self, base: &Path) -> Result<TaskConfig> {
        let path = base.join(self.ruleset_file);
        let text = crate::config::files::read(Path::new("."), &path)?;
        let ruleset: RuleSet =
            serde_json::from_str(&text).map_err(|e| invalid(e.to_string()).at_file(&path))?;
        ruleset.validate().map_err(|e| e.at_file(&path))?;
        let task = TaskConfig {
            id: self.id,
            enabled: self.enabled,
            writer_model: self.writer_model,
            instructions: crate::components::prompt::instructions(base, &self.instructions_files)?,
            question: crate::config::files::read(base, &self.question_file)?,
            context: self.context,
            ruleset,
        };
        task.validate()?;
        Ok(task)
    }
}
