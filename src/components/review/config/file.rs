//! Review, verification, repetition and expression-task configuration loading.
use super::{
    AuditConfig, AuditWorldMode, CheckedReviewConfig, HistoryPolicy, PrefixScope, ReviewConfig,
    SingleReviewConfig,
};
use crate::components::{
    expression_tasks::config::RawTask,
    review::{AuditId, client::AuditTask},
};
use crate::{
    components::prompt::instructions,
    config::{Error, Result, files},
};

use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const REVIEW_CONFIG_VERSION: u32 = 9;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAudit {
    id: AuditId,
    task: AuditTask,
    instructions_files: Vec<PathBuf>,
    task_instructions_files: Vec<PathBuf>,
    history: HistoryPolicy,
    world: AuditWorldMode,
    prefix_scope: PrefixScope,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSingleReview {
    instructions_files: Vec<PathBuf>,
    task_instructions_files: Vec<PathBuf>,
    history: HistoryPolicy,
    prefix_scope: PrefixScope,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewConfigFile {
    version: u32,
    repetition: RawRepetition,
    expression_tasks: Vec<RawTask>,
    audits: Vec<RawAudit>,
    verification: RawSingleReview,
    revision_continuity: RawSingleReview,
}

fn optional_instructions(base: &Path, files: &[PathBuf]) -> Result<String> {
    if files.is_empty() {
        return Ok(String::new());
    }
    instructions(base, files)
}

fn audit(base: &Path, r: RawAudit) -> Result<AuditConfig> {
    Ok(AuditConfig {
        id: r.id,
        task: r.task,
        instructions: instructions(base, &r.instructions_files)?,
        task_instructions: optional_instructions(base, &r.task_instructions_files)?,
        history: r.history,
        world: r.world,
        prefix_scope: r.prefix_scope,
    })
}

fn single_review(base: &Path, r: &RawSingleReview) -> Result<SingleReviewConfig> {
    Ok(SingleReviewConfig {
        instructions: instructions(base, &r.instructions_files)?,
        task_instructions: optional_instructions(base, &r.task_instructions_files)?,
        history: r.history,
        prefix_scope: r.prefix_scope.clone(),
    })
}

impl ReviewConfigFile {
    pub fn parse(source: &str) -> Result<Self> {
        let file: Self = files::parse(source)?;
        if file.version != REVIEW_CONFIG_VERSION {
            return Err(Error::InvalidConfiguration(format!(
                "unsupported review config version {}; only v{REVIEW_CONFIG_VERSION} is supported",
                file.version
            )));
        }
        Ok(file)
    }
    pub fn load(path: &Path) -> Result<Self> {
        let source = files::read_path(path).map_err(|error| error.at_file(path))?;
        Self::parse(&source).map_err(|error| error.at_file(path))
    }
    pub fn resolve(self, base: &Path) -> Result<CheckedReviewConfig> {
        let c = self;
        let config = ReviewConfig::new(super::ReviewConfigData {
            repetition: c.repetition.resolve(base)?,
            expression_tasks: c
                .expression_tasks
                .into_iter()
                .map(|task| task.resolve(base))
                .collect::<Result<_>>()?,
            audits: c
                .audits
                .into_iter()
                .map(|a| audit(base, a))
                .collect::<Result<_>>()?,
            verification: single_review(base, &c.verification)?,
            revision_continuity: single_review(base, &c.revision_continuity)?,
        });
        config.check()
    }
}

pub fn load_review_config(path: &Path) -> Result<CheckedReviewConfig> {
    ReviewConfigFile::load(path)?
        .resolve(path.parent().unwrap_or_else(|| Path::new(".")))
        .map_err(|error| error.at_file(path))
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRepetition {
    enabled: bool,
    actors: Vec<String>,
    history: HistoryPolicy,
    instructions_files: Vec<PathBuf>,
    revision_guidance_file: PathBuf,
    recent_window: usize,
    focus_window: usize,
    replay_window: usize,
}

impl RawRepetition {
    fn resolve(self, base: &Path) -> Result<super::super::repetition::RepetitionConfig> {
        let (instructions, revision_guidance) = if self.enabled {
            (
                instructions(base, &self.instructions_files)?,
                files::read(base, &self.revision_guidance_file)?,
            )
        } else {
            (String::new(), String::new())
        };
        Ok(super::super::repetition::RepetitionConfig {
            enabled: self.enabled,
            actors: self.actors,
            history: self.history,
            instructions,
            revision_guidance,
            recent_window: self.recent_window,
            focus_window: self.focus_window,
            replay_window: self.replay_window,
        })
    }
}
