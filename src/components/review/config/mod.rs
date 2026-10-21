//! Audit contracts and the review workflow's explicitly configured capability collection.
pub mod review;
use super::{AuditId, client::AuditTask};
use crate::{
    components::{
        balance::config::BalanceConfig, context::HistorySelection, voice::config::VoiceConfig,
    },
    config::{Error, Result},
};
use serde::Deserialize;
#[derive(Debug, Clone)]
pub struct ReviewConfig {
    pub voice: VoiceConfig,
    pub balance: BalanceConfig,
    pub audits: Vec<AuditConfig>,
    pub verification: VerificationConfig,
    pub revision_continuity: AuditConfig,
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
        self.voice.validate()?;
        self.balance.validate()?;
        if self.verification.instructions.trim().is_empty()
            || self.verification.question.trim().is_empty()
            || !self.verification.history.is_valid()
        {
            return Err(Error::InvalidConfiguration(
                "review functions require instructions and positive windows".into(),
            ));
        }
        Ok(())
    }
}
