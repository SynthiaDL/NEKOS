//! Audit, verification, `ExpressionStyle` and `ExpressionFrequency` prompt sources and review policies.
use super::{AuditConfig, CheckedReviewConfig, ReviewConfig, VerificationConfig};
use crate::components::{
    context::HistorySelection,
    expression_frequency::config::RawExpressionFrequencyRecognition,
    expression_style::config::{
        ExpressionStyleConfig, RawExpressionStyle, RawExpressionStyleMonitor,
    },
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
    history_window: HistoryWindow,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawVerification {
    instructions_files: Vec<PathBuf>,
    question_file: PathBuf,
    history_window: HistoryWindow,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewConfigFile {
    version: u32,
    repetition: RawRepetition,
    expression_style_recognition: RawExpressionStyle,
    expression_style_monitor: RawExpressionStyleMonitor,
    expression_frequency: crate::components::expression_frequency::config::RawExpressionFrequency,
    expression_frequency_recognition: RawExpressionFrequencyRecognition,
    audits: Vec<RawAudit>,
    verification: RawVerification,
    revision_continuity: RawAudit,
}
#[derive(Clone, Deserialize)]
#[serde(untagged)]
enum HistoryWindow {
    Mode(String),
    Recent(usize),
}
impl HistoryWindow {
    fn resolve(&self) -> Result<HistorySelection> {
        match self {
            Self::Mode(s) if s == "full" => Ok(HistorySelection::Full),
            Self::Recent(n) if *n > 0 && *n <= 1000 => Ok(HistorySelection::Recent { turns: *n }),
            _ => Err(Error::InvalidConfiguration(
                "history_window must be full or a number in 1..1000".into(),
            )),
        }
    }
}

fn audit(base: &Path, r: RawAudit) -> Result<AuditConfig> {
    Ok(AuditConfig {
        id: r.id,
        task: r.task,
        instructions: instructions(base, &r.instructions_files)?,
        question: read(base, &r.question_file)?,
        history: r.history_window.resolve()?,
    })
}
impl ReviewConfigFile {
    pub fn parse(source: &str) -> Result<Self> {
        let file: Self = files::parse(source)?;
        if file.version != 2 {
            return Err(Error::InvalidConfiguration(format!(
                "unsupported review config version {}; only v2 is supported",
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
            expression_style: ExpressionStyleConfig {
                writer_model: c.expression_style_monitor.writer_model.clone(),
                recognition: c.expression_style_recognition.resolve(base)?,
                monitoring: c.expression_style_monitor.resolve(base)?,
            },
            expression_frequency: c
                .expression_frequency_recognition
                .resolve(base, &c.expression_frequency)?,
            audits: c
                .audits
                .into_iter()
                .map(|a| audit(base, a))
                .collect::<Result<_>>()?,
            verification: VerificationConfig {
                question: read(base, &c.verification.question_file)?,
                instructions: instructions(base, &c.verification.instructions_files)?,
                history: c.verification.history_window.resolve()?,
            },
            revision_continuity: audit(base, c.revision_continuity)?,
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
    episode_window: usize,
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
            episode_window: self.episode_window,
        })
    }
}
