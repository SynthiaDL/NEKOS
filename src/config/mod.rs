//! Explicit startup configuration, independent of CLI parsing.
mod backends;
mod client;
mod credential;
mod load;
use crate::components::{planning::PlanningTask, review::AuditId};
pub use backends::{
    AntigravityConfig, ClaudeCodeConfig, CodexAppServerConfig, DeepSeekConfig, GeminiConfig,
    LlmBackendsConfig, OpenAiConfig, OpenRouterConfig,
};
pub use client::{
    BackendKind, BackendSettings, CliSettings, CliThinking, ClientChecked, ClientConfig,
    ClientReady, ClientSettings, HttpSettings,
};
pub use credential::{ApiCredential, MissingCredential};
pub use load::RuntimeConfigFile;
use std::{collections::BTreeMap, path::PathBuf};
use strum::VariantArray;

/// Parsed process logging settings, independent of LLM backend connections.
#[derive(Clone, Debug)]
pub struct LoggingConfig {
    pub filter: tracing_subscriber::EnvFilter,
}

#[derive(Clone)]
pub struct StartupData {
    pub database: PathBuf,
    pub workflow: crate::orchestrator::config::WorkflowConfig,
    pub planner: Option<crate::components::planning::config::PlanningConfig>,
    pub drama_designer: Option<
        crate::components::planning::drama::DramaConfig<
            crate::components::planning::drama::ConfigChecked,
        >,
    >,
    pub writer: crate::components::writing::config::WritingConfig,
    pub revision_writer: crate::components::writing::config::WritingConfig,
    pub review: crate::components::review::config::ReviewConfig,
    pub character_canon: String,
    pub player_character: String,
    pub logging: LoggingConfig,
    pub llm_backends: LlmBackendsConfig,
    pub draft: ClientConfig,
    pub revision: ClientConfig,
    pub audits: BTreeMap<AuditId, ClientConfig>,
    pub verification: ClientConfig,
    pub revision_continuity: ClientConfig,
    pub balance: ClientConfig,
    pub voice: ClientConfig,
    pub planning: BTreeMap<PlanningTask, ClientConfig>,
}

impl StartupData {
    pub fn planning_active(&self, task: PlanningTask) -> bool {
        crate::components::planning::config::planning_active(
            self.planner.as_ref(),
            self.drama_designer.as_ref(),
            task,
        )
    }
    fn validate_components(&self) -> Result<()> {
        self.workflow.validate()?;
        crate::components::planning::config::validate_planning_pair(
            self.planner.as_ref(),
            self.drama_designer.as_ref(),
        )?;
        self.review.validate()?;
        for writer in [&self.writer, &self.revision_writer] {
            writer.validate()?;
            if let (Some(styles), Some(planner)) = (&writer.expression_styles, &self.planner) {
                styles.validate_actors(&planner.characters)?;
            }
        }
        Ok(())
    }
}

use crate::contracts::state::Unchecked;
/// Only checked startup configurations cross the loading boundary.
pub struct StartupConfig<State = StartupChecked> {
    data: StartupData,
    state: State,
}
pub struct StartupChecked {
    clients: ClientBindings<ClientChecked>,
}
pub struct StartupReady {
    clients: ClientBindings<ClientReady>,
}
pub struct ClientBindings<State> {
    pub draft: ClientConfig<State>,
    pub revision: ClientConfig<State>,
    pub audits: BTreeMap<AuditId, ClientConfig<State>>,
    pub verification: ClientConfig<State>,
    pub revision_continuity: ClientConfig<State>,
    pub balance: Option<ClientConfig<State>>,
    pub voice: Option<ClientConfig<State>>,
    pub planning: BTreeMap<PlanningTask, ClientConfig<State>>,
}
impl<State> std::ops::Deref for StartupConfig<State> {
    type Target = StartupData;
    fn deref(&self) -> &StartupData {
        &self.data
    }
}
impl<State> StartupConfig<State> {
    pub fn into_data(self) -> StartupData {
        self.data
    }
}
impl StartupConfig<Unchecked> {
    pub fn new(data: StartupData) -> Self {
        Self {
            data,
            state: Unchecked,
        }
    }
    pub fn check(self) -> Result<StartupConfig<StartupChecked>> {
        self.data.validate_components()?;
        let p = &self.data;
        for &task in PlanningTask::VARIANTS {
            if p.planning_active(task) && !self.data.planning.contains_key(&task) {
                return Err(Error::InvalidConfiguration(format!(
                    "missing explicit client for planning.{}",
                    task.configuration_key()
                )));
            }
        }
        for a in &p.review.audits {
            if !self.data.audits.contains_key(&a.id) {
                return Err(Error::InvalidConfiguration(format!(
                    "missing client for audits.{}",
                    a.id
                )));
            }
        }
        for id in self.data.audits.keys() {
            if !p.review.audits.iter().any(|a| &a.id == id) {
                return Err(Error::InvalidConfiguration(format!(
                    "unknown audit client audits.{id}"
                )));
            }
        }
        let backends = std::sync::Arc::new(self.data.llm_backends.clone());
        let check = |field: String, c: &ClientConfig| {
            c.clone()
                .check_with(backends.clone())
                .map_err(|e| e.at_field(field))
        };
        let clients = ClientBindings {
            planning: self
                .data
                .planning
                .iter()
                .filter(|(t, _)| p.planning_active(**t))
                .map(|(t, c)| Ok((*t, check(format!("planning.{}", t.configuration_key()), c)?)))
                .collect::<Result<_>>()?,
            audits: self
                .data
                .audits
                .iter()
                .map(|(id, c)| Ok((id.clone(), check(format!("audits.{id}"), c)?)))
                .collect::<Result<_>>()?,
            draft: check("draft".into(), &self.data.draft)?,
            revision: check("revision".into(), &self.data.revision)?,
            verification: check("verification".into(), &self.data.verification)?,
            revision_continuity: check(
                "revision_continuity".into(),
                &self.data.revision_continuity,
            )?,
            balance: p
                .review
                .balance
                .policy
                .is_some()
                .then(|| check("balance".into(), &self.data.balance))
                .transpose()?,
            voice: p
                .review
                .voice
                .monitoring
                .is_some()
                .then(|| check("voice".into(), &self.data.voice))
                .transpose()?,
        };
        Ok(StartupConfig {
            data: self.data,
            state: StartupChecked { clients },
        })
    }
}
impl StartupConfig<StartupChecked> {
    pub fn clients(&self) -> &ClientBindings<ClientChecked> {
        &self.state.clients
    }
    pub fn prepare(self) -> Result<StartupConfig<StartupReady>> {
        let c = self.state.clients;
        let clients = ClientBindings {
            draft: c.draft.prepare().map_err(|e| e.at_field("draft"))?,
            revision: c.revision.prepare().map_err(|e| e.at_field("revision"))?,
            verification: c
                .verification
                .prepare()
                .map_err(|e| e.at_field("verification"))?,
            revision_continuity: c
                .revision_continuity
                .prepare()
                .map_err(|e| e.at_field("revision_continuity"))?,
            audits: c
                .audits
                .into_iter()
                .map(|(id, c)| {
                    Ok((
                        id.clone(),
                        c.prepare()
                            .map_err(|e| e.at_field(format!("audits.{id}")))?,
                    ))
                })
                .collect::<Result<_>>()?,
            planning: c
                .planning
                .into_iter()
                .map(|(t, c)| {
                    Ok((
                        t,
                        c.prepare().map_err(|e| {
                            e.at_field(format!("planning.{}", t.configuration_key()))
                        })?,
                    ))
                })
                .collect::<Result<_>>()?,
            balance: c
                .balance
                .map(ClientConfig::prepare)
                .transpose()
                .map_err(|e| e.at_field("balance"))?,
            voice: c
                .voice
                .map(ClientConfig::prepare)
                .transpose()
                .map_err(|e| e.at_field("voice"))?,
        };
        Ok(StartupConfig {
            data: self.data,
            state: StartupReady { clients },
        })
    }
}
impl StartupConfig<StartupReady> {
    pub fn into_parts(self) -> (StartupData, ClientBindings<ClientReady>) {
        (self.data, self.state.clients)
    }
}

mod error;
pub use error::{Error, Result};

pub mod files;
