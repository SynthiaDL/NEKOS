//! Explicit startup configuration, independent of CLI parsing.
mod client;
mod load;
use crate::components::planning::PlanningTask;
pub use client::{BackendConfig, ClientConfig, ClientPurpose, Infrastructure};
pub use load::RuntimeFile;
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigurationSource {
    File { path: PathBuf, field: String },
    Environment { name: String },
}

pub struct StartupConfig {
    pub database: PathBuf,
    pub prompt_config: PathBuf,
    pub prompts: crate::prompt_config::PromptConfig,
    pub character_canon: String,
    pub player_character: String,
    pub infrastructure: Infrastructure,
    pub draft: ClientConfig,
    pub revision: ClientConfig,
    pub audits: BTreeMap<String, ClientConfig>,
    pub verification: ClientConfig,
    pub revision_continuity: ClientConfig,
    pub balance: ClientConfig,
    pub voice: ClientConfig,
    pub planning: BTreeMap<PlanningTask, ClientConfig>,
    pub sources: BTreeMap<String, ConfigurationSource>,
}

impl StartupConfig {
    pub fn planning_active(
        &self,
        task: PlanningTask,
        p: &crate::prompt_config::PromptConfig,
    ) -> bool {
        if p.planner.is_none() {
            return false;
        }
        if task == PlanningTask::Background {
            return true;
        }
        let Some(d) = p.drama_designer.as_ref().filter(|d| d.enabled) else {
            return false;
        };
        match task {
            PlanningTask::Characterizations => d.characterizations.enabled,
            PlanningTask::Coupling => d.intervention.activity_coupling.enabled,
            PlanningTask::OpeningReview | PlanningTask::OpeningRevision => {
                d.event_designer.opening_review_enabled
            }
            _ => true,
        }
    }
    pub fn validate_prompts(
        &self,
        p: &crate::prompt_config::PromptConfig,
    ) -> crate::config::Result<()> {
        use PlanningTask::{
            Background, Characterizations, Coupling, Events, Interaction, Metrics, Opening,
            OpeningReview, OpeningRevision, Payoff, Persona, Setups,
        };
        for task in [
            Background,
            Persona,
            Interaction,
            Events,
            Metrics,
            Characterizations,
            Coupling,
            Setups,
            Opening,
            Payoff,
            OpeningReview,
            OpeningRevision,
        ] {
            if self.planning_active(task, p) && !self.planning.contains_key(&task) {
                return Err(crate::config::Error::InvalidConfiguration(format!(
                    "missing explicit client for {task:?}"
                )));
            }
        }
        for a in &p.corrector.audits {
            if !self.audits.contains_key(&a.name) {
                return Err(crate::config::Error::InvalidConfiguration(format!(
                    "missing client for audit {}",
                    a.name
                )));
            }
        }
        for name in self.audits.keys() {
            if !p.corrector.audits.iter().any(|a| &a.name == name) {
                return Err(crate::config::Error::InvalidConfiguration(format!(
                    "unknown audit client {name}"
                )));
            }
        }
        for c in self
            .planning
            .iter()
            .filter(|(t, _)| self.planning_active(**t, p))
            .map(|(_, c)| c)
            .chain(self.audits.values())
            .chain([
                &self.draft,
                &self.revision,
                &self.verification,
                &self.revision_continuity,
            ])
            .chain(p.corrector.balance.is_some().then_some(&self.balance))
            .chain(p.corrector.voice_monitor.is_some().then_some(&self.voice))
        {
            c.validate(&self.infrastructure)?;
        }
        Ok(())
    }
}

mod error;
pub use error::{Error, Result};
