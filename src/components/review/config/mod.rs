//! Runtime settings and history selection owned by writing and review capabilities.
pub mod balance;
pub mod expression;
pub mod review;
pub mod writing;
use super::{AuditId, client::AuditTask};
use crate::config::{Error, Result};
use serde::Deserialize;
#[derive(Debug, Clone)]
pub struct WritingConfig {
    pub instructions: String,
    pub expression_styles: Option<crate::domain::expression::ExpressionConfig>,
    pub suggested_options_enabled: bool,
    pub thinking_enabled: bool,
    pub revision_thought_signatures: bool,
    pub turn_reminder: Option<String>,
}
#[derive(Debug, Clone)]
pub struct ReviewConfig {
    pub voice: VoiceConfig,
    pub balance: BalanceConfig,
    pub audits: Vec<AuditConfig>,
    pub verification: VerificationConfig,
    pub revision_continuity: AuditConfig,
}
#[derive(Debug, Clone)]
pub struct VoiceRecognitionConfig {
    pub instructions: String,
    pub question: String,
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditConfig {
    pub id: AuditId,
    pub task: AuditTask,
    pub instructions: String,
    pub question: String,
    pub history: HistorySelection,
}
impl ReviewConfig {
    pub fn continuity(&self) -> Result<&AuditConfig> {
        let mut tasks = self
            .audits
            .iter()
            .filter(|p| p.task == AuditTask::Continuity);
        let task = tasks
            .next()
            .ok_or_else(|| Error::InvalidConfiguration("missing continuity audit task".into()))?;
        if tasks.next().is_some() {
            return Err(Error::InvalidConfiguration(
                "duplicate continuity audit task".into(),
            ));
        }
        Ok(task)
    }
}
#[derive(Debug, Clone)]
pub struct VerificationConfig {
    pub question: String,
    pub instructions: String,
    pub history: HistorySelection,
}
/// Selection of committed transcript only; each function owns its selection.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
pub enum HistorySelection {
    Full,
    Recent { turns: usize },
}
impl HistorySelection {
    pub fn is_valid(self) -> bool {
        match self {
            Self::Full => true,
            Self::Recent { turns } => turns > 0 && turns <= 1000,
        }
    }
    pub fn start_index(self, history_len: usize) -> usize {
        match self {
            Self::Full => 0,
            Self::Recent { turns } => history_len.saturating_sub(turns),
        }
    }
    pub fn select<T>(self, history: &[T]) -> &[T] {
        &history[self.start_index(history.len())..]
    }
}

#[derive(Debug, Clone)]
pub struct VoiceConfig {
    pub recognition: VoiceRecognitionConfig,
    pub monitoring: Option<crate::domain::voice_monitor::Config>,
}
#[derive(Debug, Clone)]
pub struct BalanceConfig {
    pub instructions: String,
    pub history_window: usize,
    pub policy: Option<crate::domain::balance::Config>,
}

impl WritingConfig {
    pub fn validate(&self) -> Result<()> {
        if self.instructions.trim().is_empty() {
            return Err(Error::InvalidConfiguration(
                "writer instructions must not be empty".into(),
            ));
        }
        Ok(())
    }
}

impl ReviewConfig {
    pub fn validate(&self) -> Result<()> {
        self.continuity()?;
        let mut ids = std::collections::BTreeSet::new();
        for a in self.audits.iter().chain([&self.revision_continuity]) {
            if a.instructions.trim().is_empty()
                || a.question.trim().is_empty()
                || !a.history.is_valid()
            {
                return Err(Error::InvalidConfiguration(
                    "audit requires instructions, question and positive history_window".into(),
                ));
            }
        }
        for a in &self.audits {
            if !ids.insert(&a.id) {
                return Err(Error::InvalidConfiguration(format!(
                    "duplicate audit id {}",
                    a.id
                )));
            }
        }
        if self.revision_continuity.task != AuditTask::Continuity {
            return Err(Error::InvalidConfiguration(
                "revision continuity must declare continuity task".into(),
            ));
        }
        if let Some(v) = &self.voice.monitoring {
            v.validate()?;
        }
        if self.balance.instructions.trim().is_empty()
            || self.verification.instructions.trim().is_empty()
            || self.verification.question.trim().is_empty()
            || self.balance.history_window == 0
            || !self.verification.history.is_valid()
        {
            return Err(Error::InvalidConfiguration(
                "review functions require instructions and positive windows".into(),
            ));
        }
        Ok(())
    }
}
