use super::{
    ClientConfig, Error, LlmBackendsConfig, LoggingConfig, PreparedBinding, PreparedClient, Result,
};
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
    workflow: crate::orchestrator::config::CheckedWorkflowConfig,
    planner: Option<crate::components::planning::config::CheckedPlanningConfig>,
    writer: crate::components::writing::config::CheckedWritingConfig,
    revision_writer: crate::components::writing::config::CheckedWritingConfig,
    review: crate::components::review::config::CheckedReviewConfig,
    player_character: String,
    logging: LoggingConfig,
    llm_backends: LlmBackendsConfig,
    draft: ClientConfig,
    revision: ClientConfig,
    audits: BTreeMap<AuditId, ClientConfig>,
    verification: ClientConfig,
    revision_continuity: ClientConfig,
    expression_frequency: ClientConfig,
    expression_style: ClientConfig,
    repetition: ClientConfig,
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
        self.review
            .expression_style
            .validate_writer(self.draft.model())?;
        self.review
            .expression_frequency
            .validate_writer(self.draft.model())?;
        if let Some(planner) = &self.planner {
            if planner.relationships.groups.iter().any(|group| {
                !planner.characters.contains(&group.counterpart)
                    && group.counterpart != self.player_character
            }) {
                return Err(Error::InvalidConfiguration(
                    "relationship counterpart must be a configured NPC or the player".into(),
                )
                .at_field("relationship_characterizations.group_catalog_file"));
            }
            if let Some(style) = &self.review.expression_style.monitoring {
                style.validate_actors(&planner.characters)?;
            }
            if let Some(frequency) = &self.review.expression_frequency.policy {
                frequency.validate_actors(&planner.characters)?;
            }
        }
        Ok(())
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
    ExpressionFrequency,
    ExpressionStyle,
    Repetition,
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
    pub expression_frequency: Option<PreparedBinding>,
    pub expression_style: Option<PreparedBinding>,
    pub repetition: Option<PreparedBinding>,
    pub planning: BTreeMap<PlanningTask, PreparedBinding>,
}
impl StartupConfig<Unchecked> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        database: PathBuf,
        workflow: crate::orchestrator::config::CheckedWorkflowConfig,
        planner: Option<crate::components::planning::config::CheckedPlanningConfig>,
        writer: crate::components::writing::config::CheckedWritingConfig,
        revision_writer: crate::components::writing::config::CheckedWritingConfig,
        review: crate::components::review::config::CheckedReviewConfig,
        player_character: String,
        logging: LoggingConfig,
        llm_backends: LlmBackendsConfig,
        draft: ClientConfig,
        revision: ClientConfig,
        audits: BTreeMap<AuditId, ClientConfig>,
        verification: ClientConfig,
        revision_continuity: ClientConfig,
        expression_frequency: ClientConfig,
        expression_style: ClientConfig,
        repetition: ClientConfig,
        planning: BTreeMap<PlanningTask, ClientConfig>,
    ) -> Self {
        Self {
            database,
            workflow,
            planner,
            writer,
            revision_writer,
            review,
            player_character,
            logging,
            llm_backends,
            draft,
            revision,
            audits,
            verification,
            revision_continuity,
            expression_frequency,
            expression_style,
            repetition,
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
        if self.review.expression_frequency.policy.is_some() {
            check("expression_frequency".into(), &self.expression_frequency)?;
        }
        if self.review.expression_style.monitoring.is_some() {
            check("expression_style".into(), &self.expression_style)?;
        }
        if self.review.repetition.enabled {
            check("repetition".into(), &self.repetition)?;
        }
        Ok(StartupConfig {
            database: self.database,
            workflow: self.workflow,
            planner: self.planner,
            writer: self.writer,
            revision_writer: self.revision_writer,
            review: self.review,
            player_character: self.player_character,
            logging: self.logging,
            llm_backends: self.llm_backends,
            draft: self.draft,
            revision: self.revision,
            audits: self.audits,
            verification: self.verification,
            revision_continuity: self.revision_continuity,
            expression_frequency: self.expression_frequency,
            expression_style: self.expression_style,
            repetition: self.repetition,
            planning: self.planning,

            state: StartupChecked { _private: () },
        })
    }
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
            StartupClient::ExpressionFrequency
                if self.review.expression_frequency.policy.is_some() =>
            {
                ("expression_frequency".into(), &self.expression_frequency)
            }
            StartupClient::ExpressionStyle if self.review.expression_style.monitoring.is_some() => {
                ("expression_style".into(), &self.expression_style)
            }
            StartupClient::Repetition if self.review.repetition.enabled => {
                ("repetition".into(), &self.repetition)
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
        client
            .clone()
            .prepare_validated(&self.llm_backends)
            .map_err(|error| error.at_field(field))
    }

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
        let (expression_frequency, expression_frequency_binding) =
            if self.review.expression_frequency.policy.is_some() {
                let (config, binding) =
                    prepare("expression_frequency".into(), self.expression_frequency)?;
                (config, Some(binding))
            } else {
                (self.expression_frequency, None)
            };
        let (expression_style, expression_style_binding) =
            if self.review.expression_style.monitoring.is_some() {
                let (config, binding) = prepare("expression_style".into(), self.expression_style)?;
                (config, Some(binding))
            } else {
                (self.expression_style, None)
            };
        let (repetition, repetition_binding) = if self.review.repetition.enabled {
            let (config, binding) = prepare("repetition".into(), self.repetition)?;
            (config, Some(binding))
        } else {
            (self.repetition, None)
        };
        let clients = ClientBindings {
            draft: draft_binding,
            revision: revision_binding,
            verification: verification_binding,
            revision_continuity: revision_continuity_binding,
            audits: audit_bindings,
            planning: planning_bindings,
            expression_frequency: expression_frequency_binding,
            expression_style: expression_style_binding,
            repetition: repetition_binding,
        };
        Ok(StartupConfig {
            database: self.database,
            workflow: self.workflow,
            planner: self.planner,
            writer: self.writer,
            revision_writer: self.revision_writer,
            review: self.review,
            player_character: self.player_character,
            logging: self.logging,
            llm_backends: self.llm_backends,
            draft,
            revision,
            audits,
            verification,
            revision_continuity,
            expression_frequency,
            expression_style,
            repetition,
            planning,

            state: StartupReady { clients },
        })
    }
}
/// Internal transfer of a complete prepared aggregate into the runtime.
pub(crate) type StartupParts = (
    PathBuf,
    crate::orchestrator::config::CheckedWorkflowConfig,
    Option<crate::components::planning::config::CheckedPlanningConfig>,
    crate::components::writing::config::CheckedWritingConfig,
    crate::components::writing::config::CheckedWritingConfig,
    crate::components::review::config::CheckedReviewConfig,
    String,
    ClientBindings,
);
impl StartupConfig<StartupReady> {
    pub fn bindings(&self) -> &ClientBindings {
        &self.state.clients
    }
    pub(crate) fn into_parts(self) -> StartupParts {
        (
            self.database,
            self.workflow,
            self.planner,
            self.writer,
            self.revision_writer,
            self.review,
            self.player_character,
            self.state.clients,
        )
    }
}
