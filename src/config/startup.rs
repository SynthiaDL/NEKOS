use super::{ClientConfig, Error, LlmBackendsConfig, LoggingConfig, PreparedBinding, Result};
use crate::components::{planning::PlanningTask, review::AuditId};
use std::{collections::BTreeMap, path::PathBuf};
use strum::VariantArray;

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
/// Checked client and backend settings cannot be edited independently.
///
/// ```compile_fail
/// use nekos::config::StartupConfig;
/// fn edit(config: &mut StartupConfig) {
///     config.draft().model_mut().clear();
/// }
/// ```
///
/// ```compile_fail
/// use nekos::config::StartupConfig;
/// fn replace_backend(config: &mut StartupConfig) {
///     config.llm_backends().codex_app_server = None;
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

impl<State> StartupConfig<State> {
    fn planning_enabled(&self, task: PlanningTask) -> bool {
        crate::components::planning::config::planning_enabled(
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
    _private: (),
}
pub struct StartupReady {
    clients: ClientBindings,
}
pub struct ClientBindings {
    pub draft: PreparedBinding,
    pub revision: PreparedBinding,
    pub audits: BTreeMap<AuditId, PreparedBinding>,
    pub verification: PreparedBinding,
    pub revision_continuity: PreparedBinding,
    pub balance: Option<PreparedBinding>,
    pub voice: Option<PreparedBinding>,
    pub planning: BTreeMap<PlanningTask, PreparedBinding>,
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
            if p.planning_enabled(task) && !self.planning.contains_key(&task) {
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
        let check = |field: String, c: &ClientConfig| {
            c.validate(&self.llm_backends)
                .map_err(|e| e.at_field(field))
        };
        for (task, client) in &self.planning {
            if self.planning_enabled(*task) {
                check(format!("planning.{}", task.configuration_key()), client)?;
            }
        }
        for (id, client) in &self.audits {
            check(format!("audits.{id}"), client)?;
        }
        check("draft".into(), &self.draft)?;
        check("revision".into(), &self.revision)?;
        check("verification".into(), &self.verification)?;
        check("revision_continuity".into(), &self.revision_continuity)?;
        if self.review.balance.policy.is_some() {
            check("balance".into(), &self.balance)?;
        }
        if self.review.voice.monitoring.is_some() {
            check("voice".into(), &self.voice)?;
        }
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

            state: StartupChecked { _private: () },
        })
    }
}
impl StartupConfig<StartupChecked> {
    pub fn prepare(self) -> Result<StartupConfig<StartupReady>> {
        let prepare = |field: String, client: ClientConfig| {
            client
                .prepare_validated(&self.llm_backends)
                .map(super::PreparedClient::into_binding)
                .map_err(|e| e.at_field(field))
        };
        let enabled_planning = self
            .planning
            .keys()
            .copied()
            .filter(|task| self.planning_enabled(*task))
            .collect::<Vec<_>>();
        let (draft, draft_binding) = prepare("draft".into(), self.draft)?;
        let (revision, revision_binding) = prepare("revision".into(), self.revision)?;
        let (verification, verification_binding) =
            prepare("verification".into(), self.verification)?;
        let (revision_continuity, revision_continuity_binding) =
            prepare("revision_continuity".into(), self.revision_continuity)?;
        let mut audits = BTreeMap::new();
        let mut audit_bindings = BTreeMap::new();
        for (id, client) in self.audits {
            let (config, binding) = prepare(format!("audits.{id}"), client)?;
            // Audit IDs are retained independently by settings and runtime bindings.
            audit_bindings.insert(id.clone(), binding);
            audits.insert(id, config);
        }
        let mut planning = BTreeMap::new();
        let mut planning_bindings = BTreeMap::new();
        for (task, client) in self.planning {
            let config = if enabled_planning.contains(&task) {
                let (config, binding) =
                    prepare(format!("planning.{}", task.configuration_key()), client)?;
                planning_bindings.insert(task, binding);
                config
            } else {
                client
            };
            planning.insert(task, config);
        }
        let (balance, balance_binding) = if self.review.balance.policy.is_some() {
            let (config, binding) = prepare("balance".into(), self.balance)?;
            (config, Some(binding))
        } else {
            (self.balance, None)
        };
        let (voice, voice_binding) = if self.review.voice.monitoring.is_some() {
            let (config, binding) = prepare("voice".into(), self.voice)?;
            (config, Some(binding))
        } else {
            (self.voice, None)
        };
        let clients = ClientBindings {
            draft: draft_binding,
            revision: revision_binding,
            verification: verification_binding,
            revision_continuity: revision_continuity_binding,
            audits: audit_bindings,
            planning: planning_bindings,
            balance: balance_binding,
            voice: voice_binding,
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
            draft,
            revision,
            audits,
            verification,
            revision_continuity,
            balance,
            voice,
            planning,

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
    ClientBindings,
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
