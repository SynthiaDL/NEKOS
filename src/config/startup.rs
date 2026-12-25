use super::{
    CheckedLlmBackendsConfig, ClientConfig, Error, LoggingConfig, PreparedBinding, PreparedClient,
    Result,
};
use crate::components::adv::Binding;
use crate::components::{planning::PlanningTask, review::AuditId};
use std::{collections::BTreeMap, path::PathBuf};

use nekos_contracts::state::Unchecked;
/// Startup settings become readable only after complete validation.
///
/// ```compile_fail
/// use nekos::config::StartupConfig;
/// use nekos_contracts::state::Unchecked;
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
/// Prepared settings and client bindings stay together until consumed by the runtime.
///
/// ```compile_fail
/// use nekos::config::{StartupConfig, StartupReady};
/// fn split_prepared(config: StartupConfig<StartupReady>) {
///     let _ = config.into_parts();
/// }
/// ```
#[derive(accessory::Accessors)]
#[access(get, bounds(State: StartupValidatedState))]
pub struct StartupConfig<State = StartupChecked> {
    database: PathBuf,
    scenes: PathBuf,
    catalog: std::sync::Arc<crate::components::adv::Catalog>,
    workflow: crate::orchestrator::config::CheckedWorkflowConfig,
    planner: Option<crate::components::planning::config::CheckedPlanningConfig>,
    writer: crate::components::writing::config::CheckedWritingConfig,
    revision_writer: crate::components::writing::config::CheckedWritingConfig,
    review: crate::components::review::config::CheckedReviewConfig,
    options: crate::components::options::CheckedOptionsConfig,
    player_character: String,
    logging: LoggingConfig,
    llm_backends: CheckedLlmBackendsConfig,
    draft: ClientConfig,
    revision: ClientConfig,
    audits: BTreeMap<AuditId, ClientConfig>,
    verification: ClientConfig,
    revision_continuity: ClientConfig,
    expression_tasks: BTreeMap<String, ClientConfig>,
    repetition: ClientConfig,
    options_client: ClientConfig,
    adv: Option<Binding<ClientConfig>>,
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
        self.planner
            .as_ref()
            .is_some_and(|planner| planner.enabled(task))
    }
    fn validate_components(&self) -> Result<()> {
        if let Some(planner) = &self.planner
            && planner.relationships.enabled
            && planner.relationships.groups.iter().any(|group| {
                !planner.characters.contains(&group.counterpart)
                    && group.counterpart != self.player_character
            })
        {
            return Err(Error::InvalidConfiguration(
                "relationship counterpart must be a configured NPC or the player".into(),
            )
            .at_field("relationship_characterizations.group_catalog_file"));
        }
        crate::orchestrator::check_component_bindings(
            self.planner.as_ref(),
            &self.writer,
            &self.revision_writer,
            &self.review,
            &self.options,
            &self.catalog,
            self.adv.as_ref(),
            self.draft.model(),
            |task| self.planning.contains_key(&task),
            self.audits.keys(),
            |id| self.audits.contains_key(id),
            self.expression_tasks.keys(),
            |id| self.expression_tasks.contains_key(id),
            crate::orchestrator::ExpressionClientPolicy::EnabledRequiredDeclaredAllowed,
            true,
            true,
        )
    }
}
impl<State: StartupValidatedState> StartupConfig<State> {
    pub fn drama_designer(
        &self,
    ) -> Option<&crate::components::planning::DramaConfig<crate::components::planning::ConfigChecked>>
    {
        self.planner.as_ref().and_then(|planner| planner.drama())
    }
}

/// Select one explicitly configured startup capability without detaching its validation proof.
#[derive(Debug, Clone)]
pub enum StartupClient {
    Draft,
    Revision,
    Audit(AuditId),
    Verification,
    RevisionContinuity,
    ExpressionTask(String),
    Repetition,
    Options,
    Adv,
    AdvDirection,
    Planning(PlanningTask),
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
    pub expression_tasks: BTreeMap<String, PreparedBinding>,
    pub repetition: Option<PreparedBinding>,
    pub options: Option<PreparedBinding>,
    pub adv: Option<Binding<PreparedBinding>>,
    pub planning: BTreeMap<PlanningTask, PreparedBinding>,
}
impl StartupConfig<Unchecked> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        database: PathBuf,
        scenes: PathBuf,
        catalog: std::sync::Arc<crate::components::adv::Catalog>,
        workflow: crate::orchestrator::config::CheckedWorkflowConfig,
        planner: Option<crate::components::planning::config::CheckedPlanningConfig>,
        writer: crate::components::writing::config::CheckedWritingConfig,
        revision_writer: crate::components::writing::config::CheckedWritingConfig,
        review: crate::components::review::config::CheckedReviewConfig,
        options: crate::components::options::CheckedOptionsConfig,
        player_character: String,
        logging: LoggingConfig,
        llm_backends: CheckedLlmBackendsConfig,
        draft: ClientConfig,
        revision: ClientConfig,
        audits: BTreeMap<AuditId, ClientConfig>,
        verification: ClientConfig,
        revision_continuity: ClientConfig,
        expression_tasks: BTreeMap<String, ClientConfig>,
        repetition: ClientConfig,
        options_client: ClientConfig,
        adv: Option<Binding<ClientConfig>>,
        planning: BTreeMap<PlanningTask, ClientConfig>,
    ) -> Self {
        Self {
            database,
            scenes,
            catalog,
            workflow,
            planner,
            writer,
            revision_writer,
            review,
            options,
            player_character,
            logging,
            llm_backends,
            draft,
            revision,
            audits,
            verification,
            revision_continuity,
            expression_tasks,
            repetition,
            options_client,
            adv,
            planning,
            state: Unchecked,
        }
    }
    pub fn check(self) -> Result<StartupConfig<StartupChecked>> {
        self.validate_components()?;
        for (task, client) in &self.planning {
            if self.planning_enabled(*task) {
                let planner = self
                    .planner
                    .as_ref()
                    .expect("enabled planning task requires planner config");
                check_client_history(
                    &self.llm_backends,
                    format!("planning.{}", task.configuration_key()),
                    client,
                    planner.task_history(*task),
                )?;
            }
        }
        for (id, client) in &self.audits {
            let audit = self
                .review
                .audits
                .iter()
                .find(|audit| &audit.id == id)
                .expect("validated audit binding");
            check_client_history(
                &self.llm_backends,
                format!("audits.{id}"),
                client,
                audit.history,
            )?;
        }
        check_client_history(
            &self.llm_backends,
            "draft".into(),
            &self.draft,
            self.writer.history,
        )?;
        check_client_history(
            &self.llm_backends,
            "revision".into(),
            &self.revision,
            self.revision_writer.history,
        )?;
        check_client_history(
            &self.llm_backends,
            "verification".into(),
            &self.verification,
            self.review.verification.history,
        )?;
        check_client_history(
            &self.llm_backends,
            "revision_continuity".into(),
            &self.revision_continuity,
            self.review.revision_continuity.history,
        )?;
        for task in &self.review.expression_tasks {
            if task.enabled {
                check_client_history(
                    &self.llm_backends,
                    format!("expression_tasks.{}", task.id),
                    &self.expression_tasks[&task.id],
                    task.history,
                )?;
            }
        }
        if self.review.repetition.enabled {
            check_client_history(
                &self.llm_backends,
                "repetition".into(),
                &self.repetition,
                self.review.repetition.history,
            )?;
        }
        if self.options.enabled {
            check_client_history(
                &self.llm_backends,
                "options".into(),
                &self.options_client,
                self.options.history,
            )?;
        }
        if let Some(adv) = &self.adv {
            check_client_history(&self.llm_backends, "adv.client".into(), &adv.client, None)?;
            if let Some(d) = &adv.director {
                check_client_history(
                    &self.llm_backends,
                    "adv.direction.client".into(),
                    &d.client,
                    None,
                )?;
            }
            if let Some(paint) = adv.painting() {
                self.llm_backends
                    .context_policy(super::BackendKind::CodexAppServer, paint.model())
                    .map_err(|e| e.at_field("adv.images.codex_model"))?;
            }
        }
        Ok(StartupConfig {
            database: self.database,
            scenes: self.scenes,
            catalog: self.catalog,
            workflow: self.workflow,
            planner: self.planner,
            writer: self.writer,
            revision_writer: self.revision_writer,
            review: self.review,
            options: self.options,
            player_character: self.player_character,
            logging: self.logging,
            llm_backends: self.llm_backends,
            draft: self.draft,
            revision: self.revision,
            audits: self.audits,
            verification: self.verification,
            revision_continuity: self.revision_continuity,
            expression_tasks: self.expression_tasks,
            repetition: self.repetition,
            options_client: self.options_client,
            adv: self.adv,
            planning: self.planning,

            state: StartupChecked { _private: () },
        })
    }
}

fn check_client_history(
    backends: &CheckedLlmBackendsConfig,
    field: String,
    client: &ClientConfig,
    history: impl Into<Option<crate::components::context::HistoryPolicy>>,
) -> Result<()> {
    let policy = client
        .validate(backends)
        .map_err(|e| e.at_field(field.clone()))?;
    if let Some(history) = history.into() {
        history
            .check_against_context_limit(policy.error_tokens())
            .map_err(|message| Error::InvalidConfiguration(message).at_field(field))?;
    }
    Ok(())
}
impl StartupConfig<StartupChecked> {
    /// Prepare one enabled binding already checked with this immutable startup configuration.
    pub fn prepare_selected_client(&self, selected: StartupClient) -> Result<PreparedClient> {
        let (field, client) = match selected {
            StartupClient::Draft => ("draft".into(), &self.draft),
            StartupClient::Revision => ("revision".into(), &self.revision),
            StartupClient::Verification => ("verification".into(), &self.verification),
            StartupClient::RevisionContinuity => {
                ("revision_continuity".into(), &self.revision_continuity)
            }
            StartupClient::ExpressionTask(id) => {
                let field = format!("expression_tasks.{id}");
                let task = self
                    .review
                    .expression_tasks
                    .iter()
                    .find(|t| t.id == id)
                    .ok_or_else(|| {
                        Error::InvalidConfiguration(format!(
                            "unknown expression task client {field}"
                        ))
                    })?;
                if !task.enabled {
                    return Err(Error::InvalidConfiguration(format!(
                        "selected startup client is disabled: {field}"
                    )));
                }
                (field, &self.expression_tasks[&id])
            }
            StartupClient::Repetition if self.review.repetition.enabled => {
                ("repetition".into(), &self.repetition)
            }
            StartupClient::AdvDirection => (
                "adv.direction.client".into(),
                &self
                    .adv
                    .as_ref()
                    .and_then(|b| b.director.as_ref())
                    .ok_or_else(|| {
                        Error::InvalidConfiguration(
                            "selected startup client is disabled: adv.direction".into(),
                        )
                    })?
                    .client,
            ),
            StartupClient::Adv => (
                "adv.client".into(),
                &self
                    .adv
                    .as_ref()
                    .ok_or_else(|| {
                        Error::InvalidConfiguration(
                            "selected startup client is disabled: adv".into(),
                        )
                    })?
                    .client,
            ),
            StartupClient::Options if self.options.enabled => {
                ("options".into(), &self.options_client)
            }
            StartupClient::Audit(id) => {
                let field = format!("audits.{id}");
                let client = self.audits.get(&id).ok_or_else(|| {
                    Error::InvalidConfiguration(format!("unknown audit client {field}"))
                })?;
                (field, client)
            }
            StartupClient::Planning(task) if self.planning_enabled(task) => (
                format!("planning.{}", task.configuration_key()),
                &self.planning[&task],
            ),
            disabled => {
                return Err(Error::InvalidConfiguration(format!(
                    "selected startup client is disabled: {disabled:?}"
                )));
            }
        };
        super::client::PreparedBackends::default()
            .prepare_validated(client.clone(), &self.llm_backends)
            .map_err(|error| error.at_field(field))
    }

    pub fn prepare(self) -> Result<StartupConfig<StartupReady>> {
        let mut backends = super::client::PreparedBackends::default();
        let mut prepare = |field: String, client: ClientConfig| {
            backends
                .prepare_validated(client, &self.llm_backends)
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
        let mut expression_tasks = BTreeMap::new();
        let mut expression_bindings = BTreeMap::new();
        for (id, client) in self.expression_tasks {
            let config = if self
                .review
                .expression_tasks
                .iter()
                .any(|t| t.id == id && t.enabled)
            {
                let (config, binding) = prepare(format!("expression_tasks.{id}"), client)?;
                expression_bindings.insert(id.clone(), binding);
                config
            } else {
                client
            };
            expression_tasks.insert(id, config);
        }
        let (repetition, repetition_binding) = if self.review.repetition.enabled {
            let (config, binding) = prepare("repetition".into(), self.repetition)?;
            (config, Some(binding))
        } else {
            (self.repetition, None)
        };
        let (options_client, options_binding) = if self.options.enabled {
            let (config, binding) = prepare("options".into(), self.options_client)?;
            (config, Some(binding))
        } else {
            (self.options_client, None)
        };
        let (adv, adv_binding) = if let Some(selection) = self.adv {
            let prepared = selection.clone().try_map(|field, client| {
                prepare(field.into(), client).map(|(_, binding)| binding)
            })?;
            let prepared = if let Some(paint) = prepared.painting() {
                let policy = self
                    .llm_backends
                    .context_policy(super::BackendKind::CodexAppServer, paint.model())?;
                let backend = self
                    .llm_backends
                    .codex_app_server()
                    .expect("validated image binding");
                backends
                    .codex_environment(backend)
                    .and_then(|env| prepared.prepare_images(env, policy))
                    .map_err(|e| e.at_field("adv.images"))?
            } else {
                prepared
            };
            (Some(selection), Some(prepared))
        } else {
            (None, None)
        };
        let clients = ClientBindings {
            adv: adv_binding,
            draft: draft_binding,
            revision: revision_binding,
            verification: verification_binding,
            revision_continuity: revision_continuity_binding,
            audits: audit_bindings,
            planning: planning_bindings,
            expression_tasks: expression_bindings,
            repetition: repetition_binding,
            options: options_binding,
        };
        Ok(StartupConfig {
            database: self.database,
            scenes: self.scenes,
            catalog: self.catalog,
            workflow: self.workflow,
            planner: self.planner,
            writer: self.writer,
            revision_writer: self.revision_writer,
            review: self.review,
            options: self.options,
            player_character: self.player_character,
            logging: self.logging,
            llm_backends: self.llm_backends,
            draft,
            revision,
            audits,
            verification,
            revision_continuity,
            expression_tasks,
            repetition,
            options_client,
            adv,
            planning,

            state: StartupReady { clients },
        })
    }
}
/// Internal transfer of a complete prepared aggregate into the runtime.
pub(crate) struct PreparedStartupParts {
    pub(crate) workflow: crate::orchestrator::config::CheckedWorkflowConfig,
    pub(crate) planner: Option<crate::components::planning::config::CheckedPlanningConfig>,
    pub(crate) writer: crate::components::writing::config::CheckedWritingConfig,
    pub(crate) revision_writer: crate::components::writing::config::CheckedWritingConfig,
    pub(crate) review: crate::components::review::config::CheckedReviewConfig,
    pub(crate) options: crate::components::options::CheckedOptionsConfig,
    pub(crate) bindings: ClientBindings,
}
impl StartupConfig<StartupReady> {
    pub fn bindings(&self) -> &ClientBindings {
        &self.state.clients
    }
    pub(crate) fn into_parts(self) -> PreparedStartupParts {
        PreparedStartupParts {
            workflow: self.workflow,
            planner: self.planner,
            writer: self.writer,
            revision_writer: self.revision_writer,
            review: self.review,
            options: self.options,
            bindings: self.state.clients,
        }
    }
}
