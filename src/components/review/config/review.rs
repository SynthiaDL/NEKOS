//! Audit, verification, Voice and Balance prompt sources and review policies.
use super::{
    AuditConfig, BalanceConfig, HistorySelection, ReviewConfig, VerificationConfig, VoiceConfig,
    VoiceRecognitionConfig,
};
use crate::components::review::{AuditId, client::AuditTask};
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
struct RawInput {
    instructions_files: Vec<PathBuf>,
    history_window: usize,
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
    voice_recognition: RawVoice,
    voice_monitor: RawVoiceMonitor,
    balance: crate::components::review::config::balance::BalanceSettings,
    balance_recognition: RawInput,
    audits: Vec<RawAudit>,
    verification: RawVerification,
    revision_continuity: RawAudit,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawVoiceMonitor {
    enabled: bool,
    window: usize,
    rejection_step: f64,
}
impl RawVoiceMonitor {
    fn resolve(self) -> Option<crate::domain::voice_monitor::Config> {
        self.enabled
            .then_some(crate::domain::voice_monitor::Config {
                speech_window: self.window,
                rejection_step: self.rejection_step,
            })
    }
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawVoice {
    instructions_files: Vec<PathBuf>,
    question_file: PathBuf,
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
    pub fn resolve(&self, base: &Path) -> Result<ReviewConfig> {
        let c = self.clone();
        let config = ReviewConfig {
            voice: VoiceConfig {
                recognition: VoiceRecognitionConfig {
                    instructions: instructions(base, &c.voice_recognition.instructions_files)?,
                    question: read(base, &c.voice_recognition.question_file)?,
                },
                monitoring: c.voice_monitor.resolve(),
            },
            balance: BalanceConfig {
                instructions: instructions(base, &c.balance_recognition.instructions_files)?,
                history_window: c.balance_recognition.history_window,
                policy: crate::components::review::config::balance::load_balance(base, &c.balance)?,
            },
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
        config.validate()?;
        Ok(config)
    }
}
pub fn load_review_config(path: &Path) -> Result<ReviewConfig> {
    ReviewConfigFile::load(path)?
        .resolve(path.parent().unwrap_or_else(|| Path::new(".")))
        .map_err(|error| error.at_file(path))
}
