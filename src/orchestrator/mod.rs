//! Public turn lifecycle and the single gameplay commit boundary.
use crate::components::context::persistence as context_storage;
use crate::components::expression_frequency::persistence as expression_frequency_storage;
use crate::components::planning::persistence as planning_storage;
use crate::components::turns::persistence as turn_storage;
use crate::components::writing::persistence as writing_storage;
pub mod config;
use crate::config::Error as ConfigError;
use crate::storage::Error as StorageError;
mod clients;
mod planning;
pub use clients::Clients;
mod trace;
mod turn_narrative;
use planning::{PlanningPipeline, PlanningPrompts};
use trace::AttemptTrace;
use turn_narrative::TurnNarrativePipeline;

use crate::Result;
use crate::components::context::StoryContext;
use crate::components::planning::config::CheckedPlanningConfig;
use crate::components::review::config::CheckedReviewConfig;
use crate::components::turns::CompletedTurn;
use crate::components::turns::PendingTurn;
use crate::components::writing::config::CheckedWritingConfig;
use crate::contracts::persistence::GenerationAttempt;
use crate::inference::types::StructuredClient;
use crate::storage::Storage;
use std::time::Instant;
use uuid::Uuid;

use crate::components::planning::PlannedWorld;

pub struct Orchestrator<W, C, P> {
    clients: Clients<W, C, P>,
    storage: Storage,
    workflow: config::CheckedWorkflowConfig,
    planner: Option<CheckedPlanningConfig>,
    writer: CheckedWritingConfig,
    revision_writer: CheckedWritingConfig,
    review: CheckedReviewConfig,
}

impl<W: StructuredClient, C: StructuredClient, P: StructuredClient> Orchestrator<W, C, P> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        storage: Storage,
        clients: Clients<W, C, P>,
        workflow: config::CheckedWorkflowConfig,
        planner: Option<CheckedPlanningConfig>,
        writer: CheckedWritingConfig,
        revision_writer: CheckedWritingConfig,
        review: CheckedReviewConfig,
    ) -> Result<Self> {
        use strum::VariantArray;
        if let Some(planner) = &planner {
            for &task in crate::components::planning::PlanningTask::VARIANTS {
                if planner.enabled(task) && !clients.planning.contains_key(&task) {
                    return Err(ConfigError::InvalidConfiguration(format!(
                        "missing client for planning.{}",
                        task.configuration_key()
                    ))
                    .into());
                }
            }
        }
        for id in clients.audits.keys() {
            if !review.audits.iter().any(|audit| &audit.id == id) {
                return Err(ConfigError::InvalidConfiguration(format!(
                    "unknown audit client audits.{id}"
                ))
                .into());
            }
        }

        for audit in &review.audits {
            if !clients.audits.contains_key(&audit.id) {
                return Err(ConfigError::InvalidConfiguration(format!(
                    "missing client for audit {}",
                    audit.id
                ))
                .into());
            }
        }
        if review.expression_frequency.policy.is_some() && clients.expression_frequency.is_none() {
            return Err(ConfigError::InvalidConfiguration(
                "enabled ExpressionFrequency requires its own client".into(),
            )
            .into());
        }
        if review.expression_style.monitoring.is_some() && clients.expression_style.is_none() {
            return Err(ConfigError::InvalidConfiguration(
                "enabled ExpressionStyle requires its own client".into(),
            )
            .into());
        }
        if review.repetition.enabled && clients.repetition.is_none() {
            return Err(ConfigError::InvalidConfiguration(
                "enabled repetition requires its own client".into(),
            )
            .into());
        }
        Ok(Self::assembled(
            storage,
            clients,
            workflow,
            planner,
            writer,
            revision_writer,
            review,
        ))
    }

    // Only constructors that retain the complete configuration/binding proof enter here.
    #[allow(clippy::too_many_arguments)]
    fn assembled(
        storage: Storage,
        clients: Clients<W, C, P>,
        workflow: config::CheckedWorkflowConfig,
        planner: Option<CheckedPlanningConfig>,
        writer: CheckedWritingConfig,
        revision_writer: CheckedWritingConfig,
        review: CheckedReviewConfig,
    ) -> Self {
        Self {
            clients,
            storage,
            workflow,
            planner,
            writer,
            revision_writer,
            review,
        }
    }
    pub fn planner_enabled(&self) -> bool {
        self.planner.is_some()
    }
    #[must_use]
    pub fn with_planning_client(
        mut self,
        task: crate::components::planning::PlanningTask,
        client: P,
    ) -> Self {
        self.clients.planning.insert(task, client);
        self
    }

    /// Run a caller-identified request; reuse its ID within the session for retries.
    #[allow(clippy::too_many_lines)]
    pub async fn run_turn(
        &self,
        session_id: &str,
        input: &str,
        request_id: &str,
    ) -> Result<CompletedTurn> {
        let input = self.resolve_option(session_id, input).await?;
        if let Some(existing) =
            turn_storage::completed_by_request(&self.storage, session_id, request_id).await?
        {
            return Ok(existing);
        }
        let initial_context = context_storage::load_context(&self.storage, session_id).await?;
        if self.planner_enabled() {
            planning_storage::planning_state(&self.storage, &initial_context.session).await?;
        }
        let backend_session_reuse_lease =
            crate::inference::lock_session_reuse(&self.inference_runtimes(), session_id).await;
        let backend_session_reuse_lock = if let Some(guard) = backend_session_reuse_lease {
            if let Some(existing) =
                turn_storage::completed_by_request(&self.storage, session_id, request_id).await?
            {
                return Ok(existing);
            }
            let current = self.storage.get_session(session_id).await?;
            if current.last_turn_id != initial_context.session.last_turn_id {
                return Err(StorageError::ConcurrentTurnConflict.into());
            }
            Some(guard)
        } else {
            None
        };
        let context = if backend_session_reuse_lock.is_some() {
            context_storage::load_context(&self.storage, session_id).await?
        } else {
            initial_context
        };
        context.require_player()?;
        let attempt_id = Uuid::now_v7().to_string();
        let started_at = Instant::now();
        self.storage
            .start_attempt(GenerationAttempt {
                id: attempt_id.clone(),
                session_id: session_id.to_owned(),
                request_id: request_id.to_owned(),
                parent_turn_id: context.session.last_turn_id.clone(),
                status: crate::contracts::persistence::AttemptStatus::Running,
            })
            .await?;
        tracing::info!(
            attempt_id = %attempt_id,
            session_id = %session_id,
            turn_sequence = context.transcript.len() + 1,
            "turn started"
        );
        let backend_session_cleanup = crate::inference::SessionReuseCleanupGuard::new(
            self.inference_runtimes().into_iter().cloned().collect(),
            attempt_id.clone(),
        );
        // Heap-allocate the attempt future to limit caller future sizes.
        let result = Box::pin(self.run_attempt(context, &input, request_id, &attempt_id)).await;
        match &result {
            Ok((turn, committed)) => {
                backend_session_cleanup.finish(committed.as_deref()).await;
                tracing::info!(
                    attempt_id = %attempt_id,
                    turn_id = %turn.turn_id,
                    elapsed_ms = started_at.elapsed().as_millis(),
                    "turn committed"
                );
            }
            Err(error) => {
                tracing::warn!(
                    attempt_id = %attempt_id,
                    elapsed_ms = started_at.elapsed().as_millis(),
                    error = %format_args!("{error:#}"),
                    "turn failed; gameplay state was not advanced"
                );
                backend_session_cleanup.finish(None).await;
                if let Err(record_error) = self
                    .storage
                    .fail_attempt(&attempt_id, &format!("{error:#}"))
                    .await
                {
                    tracing::error!(%attempt_id, error = %record_error, "failed to persist generation failure");
                }
            }
        }
        result.map(|(turn, _)| turn)
    }

    #[allow(clippy::too_many_lines)]
    async fn run_attempt(
        &self,
        context: StoryContext,
        input: &str,
        request_id: &str,
        attempt_id: &str,
    ) -> Result<(CompletedTurn, Option<String>)> {
        let mut trace = AttemptTrace::new(&self.storage, attempt_id, request_id);
        let planning = PlanningPipeline {
            storage: &self.storage,
            prompts: PlanningPrompts {
                planner: self.planner.as_ref(),
            },
            clients: &self.clients.planning,
        };
        let (context, plan) = Box::pin(planning.plan_world(context, input, &mut trace)).await?;
        let narrative = TurnNarrativePipeline {
            storage: &self.storage,
            draft_client: &self.clients.draft,
            revision_client: &self.clients.revision,
            audit_clients: &self.clients.audits,
            verification_client: &self.clients.verification,
            revision_continuity_client: &self.clients.revision_continuity,
            expression_frequency_client: self.clients.expression_frequency.as_deref(),
            expression_style_client: self.clients.expression_style.as_deref(),
            repetition_client: self.clients.repetition.as_deref(),
            workflow: &self.workflow,
            writer: &self.writer,
            revision_writer: &self.revision_writer,
            review: &self.review,
        };
        let turn_narrative::TurnNarrative {
            plan,
            writer_model,
            draft: final_result,
            response: final_writer_response,
            expression_frequency_labels,
            proposal_rejections,
        } = narrative
            .generate(&context, input, request_id, plan, &mut trace)
            .await?;
        if !proposal_rejections.is_empty() {
            trace
                .record_stage(
                    "proposal_rejections",
                    "local",
                    "proposal_feedback",
                    serde_json::to_string(&proposal_rejections)?,
                    crate::inference::types::ModelMetrics::default(),
                )
                .await?;
        }
        let pending_turn_id = Uuid::now_v7().to_string();
        let parent_turn_id = context.session.last_turn_id.clone();
        let turn_sequence = context
            .transcript
            .last()
            .map_or(1, |entry| entry.turn.turn_sequence + 1);
        let prepared = crate::components::turns::PreparedTurn::new(&context, final_result, plan)?;
        let completed = turn_storage::commit_turn(
            &self.storage,
            PendingTurn {
                content: prepared,
                turn_id: pending_turn_id.clone(),
                request_id: request_id.to_owned(),
                session_id: context.session.id.clone(),
                parent_turn_id,
                turn_sequence,
                user_input: input.to_owned(),
                usage: trace.into_usage(),
                attempt_id: attempt_id.to_owned(),
                writer_model,
                // Persist visible model history, but not opaque reasoning state. Subsequent turns
                // already receive the committed narrative and should reason afresh from it.
                writer_response: final_writer_response.without_thought_signatures(),
                context_revision: context.session.context_revision,
            },
        )
        .await?;
        if let (Some(config), Some(labels)) = (
            &self.review.expression_frequency.policy,
            expression_frequency_labels,
        ) && completed.turn_id == pending_turn_id
            && let Err(error) = expression_frequency_storage::save_expression_frequency_labels(
                &self.storage,
                config.recognition_fingerprint(),
                &[(completed.turn_id.clone(), labels)].into_iter().collect(),
            )
            .await
        {
            // Only a cache: the next turn recognizes this turn again.
            tracing::warn!(error = %format_args!("{error:#}"), turn_id = %completed.turn_id, "expression_frequency labels not cached");
        }
        let committed = (completed.turn_id == pending_turn_id).then_some(pending_turn_id);
        Ok((completed, committed))
    }

    fn inference_runtimes(&self) -> Vec<&crate::inference::Runtime> {
        self.clients.runtimes()
    }

    async fn resolve_option(&self, session_id: &str, input: &str) -> Result<String> {
        let trimmed = input.trim();
        let Ok(number) = trimmed.parse::<usize>() else {
            return Ok(input.to_owned());
        };
        if number == 0 {
            return Ok(input.to_owned());
        }
        let options = writing_storage::last_options(&self.storage, session_id).await?;
        Ok(options
            .get(number - 1)
            .map_or_else(|| input.to_owned(), |option| option.input.clone()))
    }

    pub fn storage(&self) -> &Storage {
        &self.storage
    }
}

impl
    Orchestrator<
        crate::inference::types::ConfiguredClient<crate::inference::InferenceClient>,
        crate::inference::types::ConfiguredClient<crate::inference::InferenceClient>,
        crate::inference::types::ConfiguredClient<crate::inference::InferenceClient>,
    >
{
    /// Consume a fully prepared startup aggregate without rechecking its static contracts.
    pub fn from_startup(
        storage: Storage,
        config: crate::config::StartupConfig<crate::config::StartupReady>,
    ) -> Result<Self> {
        let (_, workflow, planner, writer, revision_writer, review, _, bindings) =
            config.into_parts();
        let clients = Clients {
            draft: bindings.draft.build_structured(Some(&storage))?,
            revision: bindings.revision.build_structured(Some(&storage))?,
            audits: bindings
                .audits
                .into_iter()
                .map(|(id, binding)| Ok((id, binding.build_structured(Some(&storage))?)))
                .collect::<Result<_>>()?,
            verification: bindings.verification.build_structured(Some(&storage))?,
            revision_continuity: bindings
                .revision_continuity
                .build_structured(Some(&storage))?,
            expression_frequency: bindings
                .expression_frequency
                .map(|binding| {
                    binding
                        .build_structured(Some(&storage))
                        .map(|client| Box::new(client) as Box<dyn StructuredClient>)
                })
                .transpose()?,
            expression_style: bindings
                .expression_style
                .map(|binding| {
                    binding
                        .build_structured(Some(&storage))
                        .map(|client| Box::new(client) as Box<dyn StructuredClient>)
                })
                .transpose()?,
            repetition: bindings
                .repetition
                .map(|binding| {
                    binding
                        .build_structured(Some(&storage))
                        .map(|client| Box::new(client) as Box<dyn StructuredClient>)
                })
                .transpose()?,
            planning: bindings
                .planning
                .into_iter()
                .map(|(task, binding)| Ok((task, binding.build_structured(Some(&storage))?)))
                .collect::<Result<_>>()?,
        };
        Ok(Self::assembled(
            storage,
            clients,
            workflow,
            planner,
            writer,
            revision_writer,
            review,
        ))
    }
}
