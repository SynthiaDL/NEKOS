//! Public turn lifecycle and the single gameplay commit boundary.
pub mod config;
use crate::config::Error as ConfigError;
use crate::domain::Error as DomainError;
use crate::repository::Repository;
use crate::storage::Error as StorageError;
mod clients;
mod planning;
pub use clients::Clients;
mod review;
mod trace;
use planning::{PlanningPipeline, PlanningPrompts};
use review::ReviewPipeline;
use trace::AttemptTrace;

use crate::domain::time::advance_time;
use crate::{
    Result,
    components::review::client::{CorrectorClient, WriterClient},
    components::{
        planning::config::PlanningConfig,
        review::config::{ReviewConfig, WritingConfig},
    },
    contracts::persistence::GenerationAttempt,
    domain::turns::{CommittedContext, CompletedTurn, PendingTurn},
    storage::Storage,
};
use std::{sync::Arc, time::Instant};
use uuid::Uuid;

use crate::components::planning::PlannedWorld;

pub struct Orchestrator<W, C> {
    clients: Clients<W, C>,
    storage: Storage,
    workflow: config::WorkflowConfig,
    planner: Option<PlanningConfig>,
    writer: WritingConfig,
    revision_writer: WritingConfig,
    review: ReviewConfig,
    drama: Option<crate::domain::drama::DramaConfig<crate::domain::drama::ConfigChecked>>,
}

impl<W: WriterClient, C: CorrectorClient> Orchestrator<W, C> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        storage: Storage,
        mut clients: Clients<W, C>,
        workflow: config::WorkflowConfig,
        planner: Option<PlanningConfig>,
        drama: Option<crate::domain::drama::DramaConfig<crate::domain::drama::ConfigChecked>>,
        writer: WritingConfig,
        revision_writer: WritingConfig,
        review: ReviewConfig,
    ) -> Result<Self> {
        if let Some(config) = &drama {
            let planner = planner.as_ref().ok_or_else(|| {
                ConfigError::InvalidConfiguration(
                    "drama configuration requires planner characters".into(),
                )
            })?;
            if config.characters() != planner.characters {
                return Err(ConfigError::InvalidConfiguration(
                    "checked drama configuration belongs to a different planner character roster"
                        .into(),
                )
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
        if review.balance.policy.is_some() && clients.balance.is_none() {
            return Err(ConfigError::InvalidConfiguration(
                "enabled Balance requires its own client".into(),
            )
            .into());
        }
        if review.voice.monitoring.is_some() && clients.voice.is_none() {
            return Err(ConfigError::InvalidConfiguration(
                "enabled Voice requires its own client".into(),
            )
            .into());
        }
        clients.planning = clients
            .planning
            .into_iter()
            .map(|(task, client)| {
                (
                    task,
                    crate::inference::ManagedClient::bind(client, storage.clone()),
                )
            })
            .collect();
        Ok(Self {
            clients,
            storage,
            workflow,
            planner,
            writer,
            revision_writer,
            review,
            drama,
        })
    }
    pub fn planner_enabled(&self) -> bool {
        self.planner.is_some()
    }
    #[must_use]
    pub fn with_planning_client(
        mut self,
        task: crate::components::planning::PlanningTask,
        client: Arc<dyn crate::inference::types::StructuredClient>,
    ) -> Self {
        self.clients.planning.insert(
            task,
            crate::inference::ManagedClient::bind(client, self.storage.clone()),
        );
        self
    }

    #[allow(clippy::too_many_lines)]
    pub async fn run_turn(
        &self,
        session_id: &str,
        input: &str,
        request_id: Option<&str>,
    ) -> Result<CompletedTurn> {
        let input = self.resolve_option(session_id, input).await?;
        let request_id = request_id.map_or_else(|| Uuid::now_v7().to_string(), str::to_owned);
        if let Some(existing) = self
            .repository()
            .completed_by_request(session_id, &request_id)
            .await?
        {
            return Ok(existing);
        }
        let initial_context = self.repository().load_context(session_id).await?;
        if self.planner_enabled() {
            self.repository()
                .world_state(&initial_context.session)
                .await?;
            if !self
                .clients
                .planning
                .contains_key(&crate::components::planning::PlanningTask::Interaction)
            {
                return Err(ConfigError::InvalidConfiguration(
                    "planner is enabled but no client is configured".into(),
                )
                .into());
            }
        }
        let session_lease =
            crate::inference::attempt_lease(&self.inference_runtimes(), session_id).await;
        let session_guard = if let Some(guard) = session_lease {
            if let Some(existing) = self
                .repository()
                .completed_by_request(session_id, &request_id)
                .await?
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
        let context = if session_guard.is_some() {
            self.repository().load_context(session_id).await?
        } else {
            initial_context
        };
        if context.session.player_character.trim().is_empty() {
            return Err(DomainError::MissingPlayerCharacter.into());
        }
        let attempt_id = Uuid::now_v7().to_string();
        let started_at = Instant::now();
        self.storage
            .start_attempt(GenerationAttempt {
                id: attempt_id.clone(),
                session_id: session_id.to_owned(),
                request_id: request_id.clone(),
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
        let mut lifecycle = crate::inference::AttemptGuard::new(
            self.inference_runtimes().into_iter().cloned().collect(),
            attempt_id.clone(),
        );
        // Keep world snapshots out of every caller's future.
        let result = Box::pin(self.run_attempt(&context, &input, &request_id, &attempt_id)).await;
        match &result {
            Ok(turn) => tracing::info!(
                attempt_id = %attempt_id,
                turn_id = %turn.turn_id,
                elapsed_ms = started_at.elapsed().as_millis(),
                "turn committed"
            ),
            Err(error) => {
                tracing::warn!(
                    attempt_id = %attempt_id,
                    elapsed_ms = started_at.elapsed().as_millis(),
                    error = %format_args!("{error:#}"),
                    "turn failed; gameplay state was not advanced"
                );
                self.notify_inference_attempt(&attempt_id, None).await;
                if let Err(record_error) = self
                    .storage
                    .fail_attempt(&attempt_id, &format!("{error:#}"))
                    .await
                {
                    tracing::error!(%attempt_id, error = %record_error, "failed to persist generation failure");
                }
            }
        }
        lifecycle.disarm();
        result
    }

    #[allow(clippy::too_many_lines)]
    async fn run_attempt(
        &self,
        context: &CommittedContext,
        input: &str,
        request_id: &str,
        attempt_id: &str,
    ) -> Result<CompletedTurn> {
        let mut trace = AttemptTrace::new(&self.storage, attempt_id, request_id);
        let planning = PlanningPipeline {
            storage: &self.storage,
            prompts: PlanningPrompts {
                planner: self.planner.as_ref(),
                drama_designer: self.drama.as_ref(),
            },
            clients: &self.clients.planning,
        };
        let plan = Box::pin(planning.plan_world(context, input, &mut trace)).await?;
        let review = ReviewPipeline {
            storage: &self.storage,
            clients: &self.clients,
            workflow: &self.workflow,
            writer: &self.writer,
            revision_writer: &self.revision_writer,
            review: &self.review,
        };
        let review::Reviewed {
            writer_model,
            draft: final_result,
            response: final_writer_response,
            balance_labels,
            proposal_rejections,
        } = review
            .generate_reviewed(context, input, request_id, plan.as_ref(), &mut trace)
            .await?;
        let mut world_snapshot = plan.map(|p| p.snapshot);
        if let Some(state) = world_snapshot.as_mut().and_then(|s| s.drama.as_mut()) {
            crate::domain::proposal_feedback::apply(state, &proposal_rejections);
        }
        if !proposal_rejections.is_empty() {
            trace
                .record_stage(
                    "proposal_rejections",
                    "local",
                    "proposal_feedback",
                    &serde_json::to_string(&proposal_rejections)?,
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
        let narrative_start = world_snapshot
            .as_ref()
            .and_then(|s| s.through_time.as_deref())
            .unwrap_or(&context.current_time);
        if crate::domain::world::timestamp(narrative_start)?
            < crate::domain::world::timestamp(&context.current_time)?
        {
            return Err(DomainError::InvalidModelOutput(
                "narrative start precedes committed time; nothing committed".into(),
            )
            .into());
        }
        let end_time = advance_time(narrative_start, final_result.elapsed_minutes)?;
        if let Some(at) = world_snapshot
            .as_ref()
            .and_then(|s| s.through_time.as_ref())
            && crate::domain::world::timestamp(at)? > crate::domain::world::timestamp(&end_time)?
        {
            return Err(DomainError::InvalidModelOutput(
                "audited turn time precedes world timeline; nothing committed".into(),
            )
            .into());
        }
        let completed = self
            .repository()
            .commit_turn(PendingTurn {
                world_snapshot,
                turn_id: pending_turn_id.clone(),
                request_id: request_id.to_owned(),
                session_id: context.session.id.clone(),
                parent_turn_id,
                turn_sequence,
                user_input: input.to_owned(),
                end_time,
                result: final_result,
                usage: trace.into_usage(),
                attempt_id: attempt_id.to_owned(),
                writer_model,
                // Persist visible model history, but not opaque reasoning state. Subsequent turns
                // already receive the committed narrative and should reason afresh from it.
                writer_response: final_writer_response.without_thought_signatures(),
                context_revision: context.session.context_revision,
            })
            .await?;
        if let (Some(config), Some(labels)) = (&self.review.balance.policy, balance_labels)
            && completed.turn_id == pending_turn_id
            && let Err(error) = self
                .repository()
                .save_balance_labels(
                    &config.recognition_fingerprint,
                    &[(completed.turn_id.clone(), labels)].into_iter().collect(),
                )
                .await
        {
            // Only a cache: the next turn recognizes this turn again.
            tracing::warn!(error = %format_args!("{error:#}"), turn_id = %completed.turn_id, "balance labels not cached");
        }
        self.notify_inference_attempt(
            attempt_id,
            (completed.turn_id == pending_turn_id).then_some(completed.turn_id.as_str()),
        )
        .await;
        Ok(completed)
    }

    fn inference_runtimes(&self) -> Vec<&crate::inference::Runtime> {
        self.clients.runtimes()
    }

    async fn notify_inference_attempt(&self, attempt: &str, committed: Option<&str>) {
        for r in self.inference_runtimes() {
            if let Err(e) = r.finish_attempt(attempt, committed).await {
                tracing::warn!(error = %format_args!("{e:#}"),attempt,"backend lifecycle notification failed; next call rebuilds pending context");
            }
        }
    }

    async fn resolve_option(&self, session_id: &str, input: &str) -> Result<String> {
        let trimmed = input.trim();
        let Ok(number) = trimmed.parse::<usize>() else {
            return Ok(input.to_owned());
        };
        if number == 0 {
            return Ok(input.to_owned());
        }
        let options = self.repository().last_options(session_id).await?;
        Ok(options
            .get(number - 1)
            .map_or_else(|| input.to_owned(), |option| option.input.clone()))
    }

    pub fn repository(&self) -> Repository<'_> {
        Repository::new(&self.storage)
    }

    pub fn storage(&self) -> &Storage {
        &self.storage
    }
}
