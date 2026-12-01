//! Review, verification, repetition and expression-task configuration loading.
use super::{
    AuditConfig, AuditWorldMode, CheckedReviewConfig, EphemeralBaseScope, ReviewConfig,
    SingleReviewConfig,
};
use crate::components::{
    context::HistorySelection,
    expression_tasks::config::RawTask,
    review::{AuditId, client::AuditTask},
};
use crate::{
    components::prompt::instructions,
    config::{Error, Result, files},
};

use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAudit {
    id: AuditId,
    task: AuditTask,
    instructions_files: Vec<PathBuf>,
    task_instructions_files: Vec<PathBuf>,
    history_window: HistorySelection,
    world: AuditWorldMode,
    ephemeral_base_scope: EphemeralBaseScope,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSingleReview {
    instructions_files: Vec<PathBuf>,
    task_instructions_files: Vec<PathBuf>,
    history_window: HistorySelection,
    ephemeral_base_scope: EphemeralBaseScope,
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
        history: r.history_window,
        world: r.world,
        ephemeral_base_scope: r.ephemeral_base_scope,
    })
}

fn single_review(base: &Path, r: &RawSingleReview) -> Result<SingleReviewConfig> {
    Ok(SingleReviewConfig {
        instructions: instructions(base, &r.instructions_files)?,
        task_instructions: optional_instructions(base, &r.task_instructions_files)?,
        history: r.history_window,
        ephemeral_base_scope: r.ephemeral_base_scope.clone(),
    })
}

impl ReviewConfigFile {
    pub fn parse(source: &str) -> Result<Self> {
        let file: Self = files::parse(source)?;
        if file.version != 8 {
            return Err(Error::InvalidConfiguration(format!(
                "unsupported review config version {}; only v8 is supported",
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
    instructions_files: Vec<PathBuf>,
    revision_guidance_file: PathBuf,
    recent_window: usize,
    focus_window: usize,
    replay_window: usize,
}

impl RawRepetition {
    fn resolve(self, base: &Path) -> Result<super::super::repetition::RepetitionConfig> {
        Ok(super::super::repetition::RepetitionConfig {
            enabled: self.enabled,
            actors: self.actors,
            instructions: instructions(base, &self.instructions_files)?,
            revision_guidance: files::read(base, &self.revision_guidance_file)?,
            recent_window: self.recent_window,
            focus_window: self.focus_window,
            replay_window: self.replay_window,
        })
    }
}
