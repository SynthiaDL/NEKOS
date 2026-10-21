//! Explicit startup configuration, independent of CLI parsing.
mod backends;
mod client;
mod credential;
mod load;
use crate::components::planning::PlanningTask;
pub use backends::{
    AntigravityConfig, ClaudeCodeConfig, CodexAppServerConfig, DeepSeekConfig, GeminiConfig,
    LlmBackendsConfig, OpenAiConfig, OpenRouterConfig,
};
pub use client::{BackendKind, ClientChecked, ClientConfig, ClientReady, ClientSettings};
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
    pub prompt_config_path: PathBuf,
    pub prompts: crate::prompt_config::BehaviorConfig,
    pub character_canon: String,
    pub player_character: String,
    pub logging: LoggingConfig,
    pub llm_backends: LlmBackendsConfig,
    pub draft: ClientConfig,
    pub revision: ClientConfig,
    pub audits: BTreeMap<String, ClientConfig>,
    pub verification: ClientConfig,
    pub revision_continuity: ClientConfig,
    pub balance: ClientConfig,
    pub voice: ClientConfig,
    pub planning: BTreeMap<PlanningTask, ClientConfig>,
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
    pub audits: BTreeMap<String, ClientConfig<State>>,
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
        let p = &self.data.prompts;
        for &task in PlanningTask::VARIANTS {
            if p.planning_active(task) && !self.data.planning.contains_key(&task) {
                return Err(Error::InvalidConfiguration(format!(
                    "missing explicit client for planning.{}",
                    task.configuration_key()
                )));
            }
        }
        for a in &p.corrector.audits {
            if !self.data.audits.contains_key(&a.name) {
                return Err(Error::InvalidConfiguration(format!(
                    "missing client for audits.{}",
                    a.name
                )));
            }
        }
        for name in self.data.audits.keys() {
            if !p.corrector.audits.iter().any(|a| &a.name == name) {
                return Err(Error::InvalidConfiguration(format!(
                    "unknown audit client audits.{name}"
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
                .map(|(n, c)| Ok((n.clone(), check(format!("audits.{n}"), c)?)))
                .collect::<Result<_>>()?,
            draft: check("draft".into(), &self.data.draft)?,
            revision: check("revision".into(), &self.data.revision)?,
            verification: check("verification".into(), &self.data.verification)?,
            revision_continuity: check(
                "revision_continuity".into(),
                &self.data.revision_continuity,
            )?,
            balance: p
                .corrector
                .balance
                .policy
                .is_some()
                .then(|| check("balance".into(), &self.data.balance))
                .transpose()?,
            voice: p
                .corrector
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
                .map(|(n, c)| {
                    Ok((
                        n.clone(),
                        c.prepare().map_err(|e| e.at_field(format!("audits.{n}")))?,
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

pub mod catalogs;
