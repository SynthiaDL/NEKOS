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
    ClientReady, ClientValidatedState, HttpSettings,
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

use crate::contracts::state::Unchecked;
/// Startup settings become readable only after complete validation.
///
/// ```compile_fail
/// use nekos::{config::StartupConfig, contracts::state::Unchecked};
/// fn read_unchecked(config: &StartupConfig<Unchecked>) {
///     let _ = config.workflow();
/// }
/// ```
///
/// Owned settings and client bindings can be split only after preparation.
///
/// ```compile_fail
/// use nekos::config::StartupConfig;
/// fn split_before_preparation(config: StartupConfig) {
///     let _ = config.into_parts();
/// }
/// ```
#[derive(accessory::Accessors)]
#[access(get, bounds(State: StartupValidatedState))]
pub struct StartupConfig<State = StartupChecked> {
    database: PathBuf,
    workflow: crate::orchestrator::config::WorkflowConfig,
    planner: Option<crate::components::planning::config::PlanningConfig>,
    drama_designer: Option<
        crate::components::planning::drama::DramaConfig<
            crate::components::planning::drama::ConfigChecked,
        >,
    >,
    writer: crate::components::writing::config::WritingConfig,
    revision_writer: crate::components::writing::config::WritingConfig,
    review: crate::components::review::config::ReviewConfig,
    character_canon: String,
    player_character: String,
    logging: LoggingConfig,
    llm_backends: LlmBackendsConfig,
    draft: ClientConfig,
    revision: ClientConfig,
    audits: BTreeMap<AuditId, ClientConfig>,
    verification: ClientConfig,
    revision_continuity: ClientConfig,
    balance: ClientConfig,
    voice: ClientConfig,
    planning: BTreeMap<PlanningTask, ClientConfig>,
    #[access(skip)]
    state: State,
}
mod startup_state {
    pub trait Sealed {}
}
/// Startup states whose component and client configuration has been checked.
pub trait StartupValidatedState: startup_state::Sealed {}
impl startup_state::Sealed for StartupChecked {}
impl startup_state::Sealed for StartupReady {}
impl StartupValidatedState for StartupChecked {}
impl StartupValidatedState for StartupReady {}

impl StartupConfig<Unchecked> {
    fn planning_active(&self, task: PlanningTask) -> bool {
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
impl StartupConfig<Unchecked> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        database: PathBuf,
        workflow: crate::orchestrator::config::WorkflowConfig,
        planner: Option<crate::components::planning::config::PlanningConfig>,
        drama_designer: Option<
            crate::components::planning::drama::DramaConfig<
                crate::components::planning::drama::ConfigChecked,
            >,
        >,
        writer: crate::components::writing::config::WritingConfig,
        revision_writer: crate::components::writing::config::WritingConfig,
        review: crate::components::review::config::ReviewConfig,
        character_canon: String,
        player_character: String,
        logging: LoggingConfig,
        llm_backends: LlmBackendsConfig,
        draft: ClientConfig,
        revision: ClientConfig,
        audits: BTreeMap<AuditId, ClientConfig>,
        verification: ClientConfig,
        revision_continuity: ClientConfig,
        balance: ClientConfig,
        voice: ClientConfig,
        planning: BTreeMap<PlanningTask, ClientConfig>,
    ) -> Self {
        Self {
            database,
            workflow,
            planner,
            drama_designer,
            writer,
            revision_writer,
            review,
            character_canon,
            player_character,
            logging,
            llm_backends,
            draft,
            revision,
            audits,
            verification,
            revision_continuity,
            balance,
            voice,
            planning,
            state: Unchecked,
        }
    }
    pub fn check(self) -> Result<StartupConfig<StartupChecked>> {
        self.validate_components()?;
        let p = &self;
        for &task in PlanningTask::VARIANTS {
            if p.planning_active(task) && !self.planning.contains_key(&task) {
                return Err(Error::InvalidConfiguration(format!(
                    "missing explicit client for planning.{}",
                    task.configuration_key()
                )));
            }
        }
        for a in &p.review.audits {
            if !self.audits.contains_key(&a.id) {
                return Err(Error::InvalidConfiguration(format!(
                    "missing client for audits.{}",
                    a.id
                )));
            }
        }
        for id in self.audits.keys() {
            if !p.review.audits.iter().any(|a| &a.id == id) {
                return Err(Error::InvalidConfiguration(format!(
                    "unknown audit client audits.{id}"
                )));
            }
        }
        let backends = std::sync::Arc::new(self.llm_backends.clone());
        let check = |field: String, c: &ClientConfig| {
            c.clone()
                .check_with(backends.clone())
                .map_err(|e| e.at_field(field))
        };
        let clients = ClientBindings {
            planning: self
                .planning
                .iter()
                .filter(|(t, _)| p.planning_active(**t))
                .map(|(t, c)| Ok((*t, check(format!("planning.{}", t.configuration_key()), c)?)))
                .collect::<Result<_>>()?,
            audits: self
                .audits
                .iter()
                .map(|(id, c)| Ok((id.clone(), check(format!("audits.{id}"), c)?)))
                .collect::<Result<_>>()?,
            draft: check("draft".into(), &self.draft)?,
            revision: check("revision".into(), &self.revision)?,
            verification: check("verification".into(), &self.verification)?,
            revision_continuity: check("revision_continuity".into(), &self.revision_continuity)?,
            balance: p
                .review
                .balance
                .policy
                .is_some()
                .then(|| check("balance".into(), &self.balance))
                .transpose()?,
            voice: p
                .review
                .voice
                .monitoring
                .is_some()
                .then(|| check("voice".into(), &self.voice))
                .transpose()?,
        };
        Ok(StartupConfig {
            database: self.database,
            workflow: self.workflow,
            planner: self.planner,
            drama_designer: self.drama_designer,
            writer: self.writer,
            revision_writer: self.revision_writer,
            review: self.review,
            character_canon: self.character_canon,
            player_character: self.player_character,
            logging: self.logging,
            llm_backends: self.llm_backends,
            draft: self.draft,
            revision: self.revision,
            audits: self.audits,
            verification: self.verification,
            revision_continuity: self.revision_continuity,
            balance: self.balance,
            voice: self.voice,
            planning: self.planning,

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
            database: self.database,
            workflow: self.workflow,
            planner: self.planner,
            drama_designer: self.drama_designer,
            writer: self.writer,
            revision_writer: self.revision_writer,
            review: self.review,
            character_canon: self.character_canon,
            player_character: self.player_character,
            logging: self.logging,
            llm_backends: self.llm_backends,
            draft: self.draft,
            revision: self.revision,
            audits: self.audits,
            verification: self.verification,
            revision_continuity: self.revision_continuity,
            balance: self.balance,
            voice: self.voice,
            planning: self.planning,

            state: StartupReady { clients },
        })
    }
}
/// Owned settings required by the CLI after startup preparation.
pub type StartupParts = (
    PathBuf,
    crate::orchestrator::config::WorkflowConfig,
    Option<crate::components::planning::config::PlanningConfig>,
    Option<
        crate::components::planning::drama::DramaConfig<
            crate::components::planning::drama::ConfigChecked,
        >,
    >,
    crate::components::writing::config::WritingConfig,
    crate::components::writing::config::WritingConfig,
    crate::components::review::config::ReviewConfig,
    String,
    String,
    ClientBindings<ClientReady>,
);
impl StartupConfig<StartupReady> {
    pub fn into_parts(self) -> StartupParts {
        (
            self.database,
            self.workflow,
            self.planner,
            self.drama_designer,
            self.writer,
            self.revision_writer,
            self.review,
            self.character_canon,
            self.player_character,
            self.state.clients,
        )
    }
}

mod error;
pub use error::{Error, Result};

pub mod files;
