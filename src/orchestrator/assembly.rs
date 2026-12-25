//! Single validation boundary for cross-component runtime configuration and client bindings.
use crate::{
    Result,
    components::{
        adv::{Binding, Catalog},
        options::CheckedOptionsConfig,
        planning::{PlanningTask, config::CheckedPlanningConfig},
        review::{AuditId, config::CheckedReviewConfig},
        writing::config::CheckedWritingConfig,
    },
    config::Error as ConfigError,
};
use nekos_contracts::state::Unchecked;
use nekos_inference::types::StructuredClient;
use strum::VariantArray;

use super::{Clients, config::CheckedWorkflowConfig};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExpressionClientPolicy {
    /// Startup configuration files require client blocks for enabled tasks and allow dormant blocks
    /// for declared disabled tasks.
    EnabledRequiredDeclaredAllowed,
    /// Prepared runtime clients only instantiate enabled expression tasks.
    EnabledOnly,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn check_component_bindings<'a, C>(
    planner: Option<&CheckedPlanningConfig>,
    writer: &CheckedWritingConfig,
    revision_writer: &CheckedWritingConfig,
    review: &CheckedReviewConfig,
    options: &CheckedOptionsConfig,
    catalog: &Catalog,
    adv: Option<&Binding<C>>,
    draft_model: &str,
    has_planning_client: impl Fn(PlanningTask) -> bool,
    audit_client_ids: impl IntoIterator<Item = &'a AuditId>,
    has_audit_client: impl Fn(&AuditId) -> bool,
    expression_client_ids: impl IntoIterator<Item = &'a String>,
    has_expression_client: impl Fn(&str) -> bool,
    expression_policy: ExpressionClientPolicy,
    has_repetition_client: bool,
    has_options_client: bool,
) -> crate::config::Result<()> {
    if let Some(director) = adv.and_then(|binding| binding.director.as_ref())
        && !director.portraits.matches_catalog(catalog)
    {
        return Err(ConfigError::InvalidConfiguration(format!(
            "adv.direction: 立绘与作品 {} 的标识或立绘清单不匹配",
            catalog.id()
        )));
    }
    if writer.draft_task().is_none() {
        return Err(ConfigError::InvalidConfiguration(
            "writer config must provide draft stage prompts".into(),
        ));
    }
    if revision_writer.revision_prompts().is_none() {
        return Err(ConfigError::InvalidConfiguration(
            "revision_writer config must provide revision stage prompts".into(),
        ));
    }
    if let Some(planner) = planner {
        planner.writer_policy(draft_model)?;
        let roster: std::collections::BTreeSet<&str> =
            planner.characters.iter().map(String::as_str).collect();
        if review.repetition.enabled {
            for actor in &review.repetition.actors {
                if !roster.contains(actor.as_str()) {
                    return Err(ConfigError::InvalidConfiguration(format!(
                        "repetition.actors contains unknown character {actor}"
                    )));
                }
            }
        }
        for &task in PlanningTask::VARIANTS {
            if planner.enabled(task) && !has_planning_client(task) {
                return Err(ConfigError::InvalidConfiguration(format!(
                    "missing explicit client for planning.{}",
                    task.configuration_key()
                )));
            }
        }
    }
    for audit in &review.audits {
        if !has_audit_client(&audit.id) {
            return Err(ConfigError::InvalidConfiguration(format!(
                "missing client for audits.{}",
                audit.id
            )));
        }
    }
    for id in audit_client_ids {
        if !review.audits.iter().any(|audit| &audit.id == id) {
            return Err(ConfigError::InvalidConfiguration(format!(
                "unknown audit client audits.{id}"
            )));
        }
    }
    for task in &review.expression_tasks {
        if task.enabled {
            if task.writer_model != draft_model {
                return Err(ConfigError::InvalidConfiguration(format!(
                    "expression_tasks.{}.writer_model {:?} does not match draft model {draft_model:?}",
                    task.id, task.writer_model
                )));
            }
            if let Some(planner) = planner
                && task
                    .ruleset
                    .speakers
                    .iter()
                    .any(|speaker| !planner.characters.contains(speaker))
            {
                return Err(ConfigError::InvalidConfiguration(format!(
                    "expression_tasks.{} has unknown actors",
                    task.id
                )));
            }
        }
        match expression_policy {
            ExpressionClientPolicy::EnabledRequiredDeclaredAllowed => {
                if task.enabled && !has_expression_client(&task.id) {
                    return Err(ConfigError::InvalidConfiguration(format!(
                        "missing expression_tasks.{} client",
                        task.id
                    )));
                }
            }
            ExpressionClientPolicy::EnabledOnly => {
                if task.enabled != has_expression_client(&task.id) {
                    return Err(ConfigError::InvalidConfiguration(format!(
                        "expression task {} client must match enabled state",
                        task.id
                    )));
                }
            }
        }
    }
    for id in expression_client_ids {
        if !review.expression_tasks.iter().any(|task| &task.id == id) {
            return Err(ConfigError::InvalidConfiguration(format!(
                "unknown expression_tasks.{id} client"
            )));
        }
    }
    if review.repetition.enabled && !has_repetition_client {
        return Err(ConfigError::InvalidConfiguration(
            "enabled repetition requires its own client".into(),
        ));
    }
    if options.enabled && !has_options_client {
        return Err(ConfigError::InvalidConfiguration(
            "enabled options requires its own client".into(),
        ));
    }
    Ok(())
}

/// Marker proving cross-component roster and client bindings have been checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AssemblyChecked {
    _private: (),
}

/// Orchestrator inputs with typestate tracking cross-component binding validation.
pub struct OrchestratorAssembly<W, R, P, State = Unchecked> {
    pub(super) clients: Clients<W, R, P>,
    pub(super) workflow: CheckedWorkflowConfig,
    pub(super) planner: Option<CheckedPlanningConfig>,
    pub(super) writer: CheckedWritingConfig,
    pub(super) revision_writer: CheckedWritingConfig,
    pub(super) review: CheckedReviewConfig,
    pub(super) options: CheckedOptionsConfig,
    _state: State,
}

impl<W: StructuredClient, R: StructuredClient, P: StructuredClient>
    OrchestratorAssembly<W, R, P, Unchecked>
{
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        clients: Clients<W, R, P>,
        workflow: CheckedWorkflowConfig,
        planner: Option<CheckedPlanningConfig>,
        writer: CheckedWritingConfig,
        revision_writer: CheckedWritingConfig,
        review: CheckedReviewConfig,
        options: CheckedOptionsConfig,
    ) -> Self {
        Self {
            clients,
            workflow,
            planner,
            writer,
            revision_writer,
            review,
            options,
            _state: Unchecked,
        }
    }

    pub fn check(self) -> Result<OrchestratorAssembly<W, R, P, AssemblyChecked>> {
        check_component_bindings(
            self.planner.as_ref(),
            &self.writer,
            &self.revision_writer,
            &self.review,
            &self.options,
            &self.clients.catalog,
            self.clients.adv.as_ref(),
            self.clients.draft.model_name(),
            |task| self.clients.planning.contains_key(&task),
            self.clients.audits.keys(),
            |id| self.clients.audits.contains_key(id),
            self.clients.expression_tasks.keys(),
            |id| self.clients.expression_tasks.contains_key(id),
            ExpressionClientPolicy::EnabledOnly,
            self.clients.repetition.is_some(),
            self.clients.options.is_some(),
        )?;
        if self
            .clients
            .adv
            .as_ref()
            .is_some_and(|b| b.painting().is_some() != b.image_client().is_some())
        {
            return Err(ConfigError::InvalidConfiguration(
                "adv.images requires a prepared image client".into(),
            )
            .into());
        }
        Ok(OrchestratorAssembly {
            clients: self.clients,
            workflow: self.workflow,
            planner: self.planner,
            writer: self.writer,
            revision_writer: self.revision_writer,
            review: self.review,
            options: self.options,
            _state: AssemblyChecked { _private: () },
        })
    }
}
