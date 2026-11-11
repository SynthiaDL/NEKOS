//! Review, verification, repetition and expression-task configuration loading.
use super::{AuditConfig, CheckedReviewConfig, ReviewConfig, SingleReviewConfig};
use crate::components::{
    context::HistorySelection,
    expression_tasks::config::RawTask,
    review::{AuditId, client::AuditTask},
};
use crate::{
    components::prompt::instructions,
    config::{
        Error, Result,
        files::{self, read},
    },
};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAudit {
    id: AuditId,
    task: AuditTask,
    instructions_files: Vec<PathBuf>,
    question_file: PathBuf,
    history_window: HistorySelection,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSingleReview {
    instructions_files: Vec<PathBuf>,
    question_file: PathBuf,
    history_window: HistorySelection,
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

fn audit(base: &Path, r: RawAudit) -> Result<AuditConfig> {
    Ok(AuditConfig {
        id: r.id,
        task: r.task,
        instructions: instructions(base, &r.instructions_files)?,
        question: read(base, &r.question_file)?,
        history: r.history_window,
    })
}

fn single_review(base: &Path, r: &RawSingleReview) -> Result<SingleReviewConfig> {
    Ok(SingleReviewConfig {
        question: read(base, &r.question_file)?,
        instructions: instructions(base, &r.instructions_files)?,
        history: r.history_window,
    })
}

impl ReviewConfigFile {
    pub fn parse(source: &str) -> Result<Self> {
        let file: Self = files::parse(source)?;
        if file.version != 4 {
            return Err(Error::InvalidConfiguration(format!(
                "unsupported review config version {}; only v4 is supported",
                file.version
            )));
        }
        Ok(file)
    }
    pub fn load(path: &Path) -> Result<Self> {
        let source = read(Path::new("."), path).map_err(|error| error.at_file(path))?;
        Self::parse(&source).map_err(|error| error.at_file(path))
    }
    pub fn resolve(self, base: &Path) -> Result<CheckedReviewConfig> {
        let c = self;
        let config = ReviewConfig {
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
        };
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
    question_file: PathBuf,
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
            question: read(base, &self.question_file)?,
            recent_window: self.recent_window,
            focus_window: self.focus_window,
            replay_window: self.replay_window,
        })
    }
}
