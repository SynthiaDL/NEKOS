//! Public turn lifecycle and the single gameplay commit boundary.
use crate::components::context::persistence as context_storage;
use crate::components::expression_tasks::persistence as expression_storage;
use crate::components::planning::persistence as planning_storage;
use crate::components::turns::persistence as turn_storage;
mod adv;
mod painting;
pub use painting::{BranchImages, ImageAccess, ImageState};
mod assembly;
pub mod config;
use crate::config::Error as ConfigError;
pub use assembly::{AssemblyChecked, OrchestratorAssembly};
pub(crate) use assembly::{ExpressionClientPolicy, check_component_bindings};
use nekos_storage::Error as StorageError;
mod clients;
mod session_cache;
pub use session_cache::SessionSnapshot;
mod planning;
mod prewarm;
pub use clients::Clients;
pub use prewarm::{ForegroundSession, PrewarmWorker};
mod trace;
mod turn_narrative;
use planning::PlanningPipeline;
use trace::{AttemptTrace, LocalDiagnosticStage};
pub use trace::{ContextWarningNotice, LocalDiagnosticKind, find_context_limit_error};
use turn_narrative::TurnNarrativePipeline;

use crate::Result;
use crate::components::context::StoryContext;
use crate::components::options::{
    CheckedOptionSet, CheckedOptionsConfig, CheckedStoredOptions, GenerateOptionsError,
    GeneratedOptions, generate_options, persistence as options_storage,
};
use crate::components::planning::config::CheckedPlanningConfig;
use crate::components::review::config::CheckedReviewConfig;
use crate::components::turns::CompletedTurn;
use crate::components::turns::PendingTurn;
use crate::components::writing::config::CheckedWritingConfig;
use nekos_contracts::persistence::{AttemptKind, CheckedGenerationAttempt};
use nekos_inference::AttemptCompletion;
use nekos_inference::types::StructuredClient;
use nekos_storage::Storage;
use std::time::Instant;
use uuid::Uuid;

use crate::components::planning::PlannedWorld;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnProgress {
    WorldRecognition,
    WorldSettlement,
    WorldUpdate,
    CastingAndCharacterization,
    AdvSelection,
    AdvDirection,
    AdvSelectionRepair { round: usize, max_rounds: usize },
    AdvDirectionRepair { round: usize, max_rounds: usize },
    AdvExpressionRepair { round: usize, max_rounds: usize },
    OptionsGeneration,
    DraftGeneration,
    ReviewProgress { completed: usize, total: usize },
    Revision { round: usize, max_rounds: usize },
    Committing,
}

impl TurnProgress {
    pub fn description(&self) -> String {
        match self {
            Self::WorldSettlement => "正在核对已提交的现场变化和伏笔…".into(),
            Self::WorldUpdate => "正在推进后台行动与本轮现场…".into(),
            Self::WorldRecognition => "正在识别世界状态...".to_owned(),
            Self::CastingAndCharacterization => "正在进行选角与角色化...".to_owned(),
            Self::AdvSelection => "正在为终稿选择 ADV 背景…".into(),
            Self::AdvDirection => "正在为终稿安排镜头和人物表情…".into(),
            Self::AdvSelectionRepair { round, max_rounds } => {
                format!("正在修正 ADV 判景（{round}/{max_rounds}）…")
            }
            Self::AdvDirectionRepair { round, max_rounds } => {
                format!("正在修正立绘分镜（{round}/{max_rounds}）…")
            }
            Self::AdvExpressionRepair { round, max_rounds } => {
                format!("正在修正人物表情（{round}/{max_rounds}）…")
            }
            Self::OptionsGeneration => "正在生成建议选项...".to_owned(),
            Self::DraftGeneration => "正在生成正文初稿...".to_owned(),
            Self::ReviewProgress { completed, total } => {
                format!("正在进行并发审校 ({completed}/{total})...")
            }
            Self::Revision { round, max_rounds } => {
                format!("正在进行第 {round}/{max_rounds} 轮返修与验证...")
            }
            Self::Committing => "正在提交保存本轮结果...".to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnExecution {
    pub turn: CompletedTurn,
    pub context_warnings: Vec<ContextWarningNotice>,
}

#[derive(Debug, Clone)]
pub struct OptionsExecution {
    pub options: CheckedStoredOptions,
    pub context_warnings: Vec<ContextWarningNotice>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("本轮生成已取消")]
pub struct TurnCancelled;

pub struct Orchestrator<W, R, P> {
    image_queue: Option<painting::Queue>,
    bindings_identity: std::sync::Arc<()>,
    configured_backend_strategies: Vec<DebugBackendCacheStrategy>,
    clients: Clients<W, R, P>,
    storage: Storage,
    workflow: config::CheckedWorkflowConfig,
    planner: Option<CheckedPlanningConfig>,
    writer: CheckedWritingConfig,
    revision_writer: CheckedWritingConfig,
    review: CheckedReviewConfig,
    options: CheckedOptionsConfig,
}

impl<W: StructuredClient, R: StructuredClient, P: StructuredClient> Orchestrator<W, R, P> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        storage: Storage,
        clients: Clients<W, R, P>,
        workflow: config::CheckedWorkflowConfig,
        planner: Option<CheckedPlanningConfig>,
        writer: CheckedWritingConfig,
        revision_writer: CheckedWritingConfig,
        review: CheckedReviewConfig,
        options: CheckedOptionsConfig,
    ) -> Result<Self> {
        let checked = OrchestratorAssembly::new(
            clients,
            workflow,
            planner,
            writer,
            revision_writer,
            review,
            options,
        )
        .check()?;
        Self::from_assembly(storage, checked)
    }

    pub fn from_assembly(
        storage: Storage,
        assembly: OrchestratorAssembly<W, R, P, AssemblyChecked>,
    ) -> Result<Self> {
        Self::assembled(
            storage,
            assembly.clients,
            assembly.workflow,
            assembly.planner,
            assembly.writer,
            assembly.revision_writer,
            assembly.review,
            assembly.options,
        )
    }

    // Only constructors that retain the complete configuration/binding proof enter here.
    #[allow(clippy::too_many_arguments)]
    fn assembled(
        storage: Storage,
        clients: Clients<W, R, P>,
        workflow: config::CheckedWorkflowConfig,
        planner: Option<CheckedPlanningConfig>,
        writer: CheckedWritingConfig,
        revision_writer: CheckedWritingConfig,
        review: CheckedReviewConfig,
        options: CheckedOptionsConfig,
    ) -> Result<Self> {
        let image_queue = clients
            .adv
            .as_ref()
            .and_then(|binding| binding.painting().zip(binding.image_client()))
            .map(|(settings, client)| {
                painting::Queue::new(storage.clone(), settings.clone(), client.clone())
            })
            .transpose()?;
        let recorder = std::sync::Arc::new(trace::PrewarmTrace(storage.clone()));
        for runtime in clients.runtimes() {
            runtime.register_prewarm_recorder(recorder.clone());
        }
        Ok(Self {
            image_queue,
            bindings_identity: std::sync::Arc::new(()),
            configured_backend_strategies: Vec::new(),
            clients,
            storage,
            workflow,
            planner,
            writer,
            revision_writer,
            review,
            options,
        })
    }
    pub fn image_access(&self) -> ImageAccess {
        ImageAccess::new(&self.storage, self.image_queue.as_ref())
    }
    pub fn catalog(&self) -> &std::sync::Arc<crate::components::adv::Catalog> {
        &self.clients.catalog
    }

    pub fn portraits(&self) -> Option<std::sync::Arc<crate::components::adv::Portraits>> {
        self.clients
            .adv
            .as_ref()?
            .director
            .as_ref()
            .map(|d| d.portraits.clone())
    }
    pub async fn retry_images(&self, session: &ForegroundSession, turn: &str) -> Result<()> {
        let queue = self
            .image_queue
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("独立出图未启用"))?;
        let snapshot = self.read_foreground_snapshot(session).await?;
        let jobs = snapshot
            .adv
            .get(turn)
            .into_iter()
            .flat_map(crate::components::adv::CheckedTrack::jobs)
            .filter(|job| !job.predicted())
            .cloned()
            .collect::<Vec<_>>();
        anyhow::ensure!(!jobs.is_empty(), "这轮没有已到达的自定义背景");
        anyhow::ensure!(
            jobs.iter()
                .all(|job| job.permits_player(&snapshot.story.session.player_character)),
            "空景包含当前主控名，无法重试"
        );
        queue.submit(session.owner(), turn, jobs, true).await;
        Ok(())
    }
    pub async fn release_images(&self, session: &str) {
        if let Some(queue) = &self.image_queue {
            queue.stop(Some(session)).await;
        }
    }
    pub fn planner_enabled(&self) -> bool {
        self.planner.is_some()
    }

    pub fn character_names(&self) -> &[String] {
        self.planner
            .as_ref()
            .map_or(&[], |config| config.planner().characters.as_slice())
    }

    #[must_use]
    pub fn with_planning_client(
        mut self,
        task: crate::components::planning::PlanningTask,
        client: P,
    ) -> Self {
        self.bindings_identity = std::sync::Arc::new(());
        self.clients.planning.insert(task, client);
        self
    }

    pub fn own_session(&self, id: &str) -> Result<std::sync::Arc<nekos_storage::SessionOwner>> {
        Ok(self.storage.own_session(id)?)
    }

    pub fn open_foreground(&self, session: &str) -> Result<ForegroundSession> {
        // A one-shot library call can leave a picture worker holding the OS
        // lease. Only this runtime may reclaim its unique foreground capability.
        if let Some(owner) = self.image_queue.as_ref().and_then(|q| q.owner(session)) {
            return ForegroundSession::claim(owner);
        }
        ForegroundSession::claim(self.own_session(session)?)
    }

    /// Run a caller-identified request; reuse its ID within the session for retries.
    pub async fn run_turn(
        &self,
        session_id: &str,
        input: &str,
        request_id: &str,
    ) -> Result<CompletedTurn> {
        self.run_turn_cancellable(session_id, input, request_id, &|_| {}, None)
            .await
    }

    pub async fn run_turn_with_progress(
        &self,
        session_id: &str,
        input: &str,
        request_id: &str,
        progress: &(dyn Fn(TurnProgress) + Send + Sync),
    ) -> Result<CompletedTurn> {
        self.run_turn_cancellable(session_id, input, request_id, progress, None)
            .await
    }

    pub async fn run_turn_cancellable(
        &self,
        session_id: &str,
        input: &str,
        request_id: &str,
        progress: &(dyn Fn(TurnProgress) + Send + Sync),
        cancel: Option<tokio::sync::oneshot::Receiver<()>>,
    ) -> Result<CompletedTurn> {
        self.run_turn_execution(session_id, input, request_id, progress, cancel)
            .await
            .map(|outcome| outcome.turn)
    }

    pub async fn run_turn_execution(
        &self,
        session_id: &str,
        input: &str,
        request_id: &str,
        progress: &(dyn Fn(TurnProgress) + Send + Sync),
        cancel: Option<tokio::sync::oneshot::Receiver<()>>,
    ) -> Result<TurnExecution> {
        let mut session = self.open_foreground(session_id)?;
        let result = self
            .run_turn_in(&mut session, input, request_id, progress, cancel)
            .await;
        session.close().await;
        result
    }

    pub async fn run_turn_in(
        &self,
        session: &mut ForegroundSession,
        input: &str,
        request_id: &str,
        progress: &(dyn Fn(TurnProgress) + Send + Sync),
        cancel: Option<tokio::sync::oneshot::Receiver<()>>,
    ) -> Result<TurnExecution> {
        self.run_submitted_turn_in(session, input, request_id, progress, cancel, Instant::now())
            .await
    }

    /// Preserve the command's submission time when resolving an option or retry requires I/O.
    pub async fn run_submitted_turn_in(
        &self,
        session: &mut ForegroundSession,
        input: &str,
        request_id: &str,
        progress: &(dyn Fn(TurnProgress) + Send + Sync),
        cancel: Option<tokio::sync::oneshot::Receiver<()>>,
        submitted_at: Instant,
    ) -> Result<TurnExecution> {
        let owner = session.checked_owner(&self.storage)?;
        let result = Box::pin(async {
            let session_id = owner.session_id();
            if let Some(existing) =
                turn_storage::completed_by_request(&self.storage, session_id, request_id).await?
            {
                return Ok(TurnExecution {
                    turn: existing,
                    context_warnings: Vec::new(),
                });
            }
            let snapshot = self.foreground_snapshot(session).await?;
            let initial_context = snapshot.story.clone();
            let attempt_id = Uuid::now_v7().to_string();
            let start_attempt = || self.storage.start_attempt(CheckedGenerationAttempt::running(
                attempt_id.clone(), session_id.to_owned(), request_id.to_owned(),
                initial_context.session.last_turn_id.clone(), AttemptKind::Turn,
            ));
            let boundary = initial_context.session.boundary();
            self.prepare_groups(session, &initial_context).await?;
            let prewarm = session.take_recognition(&boundary);
            let writer_worker = session.writer_worker(&boundary);
            if self.storage.boundary(session_id).await? != boundary {
                return Err(StorageError::ConcurrentTurnConflict.into());
            }
            initial_context.require_player()?;
            let root_session_id = self
                .storage
                .root_session_id(&initial_context.session.id)
                .await?;
            let started_at = Instant::now();
            start_attempt().await?;
            let context = initial_context;
            tracing::info!(
                attempt_id = %attempt_id,
                session_id = %session_id,
                turn_sequence = context.next_turn_number(),
                "turn started"
            );
            let backend_session_cleanup = nekos_inference::SessionReuseCleanupGuard::new(
                self.inference_runtimes().into_iter().cloned().collect(),
                attempt_id.clone(),
                &session.lanes,
            );

            let mut trace = AttemptTrace::new(&self.storage, &attempt_id, request_id);

            let (prewarmed, lifecycle) = prewarm.map(|entry| (entry.outputs, Some(entry.lifecycle))).unwrap_or_default();
            let (ready_wish, wish_lifecycle) = session.take_wish(&context, &root_session_id)
                .map(|(wish, lifecycle)| (Some(wish), lifecycle)).unwrap_or_default();
            let model_future = Box::pin(self.generate_turn_models(
                &snapshot,
                input,
                request_id,
                &root_session_id,
                prewarm::SubmittedRecognitions { submitted_at, outputs: prewarmed },
                ready_wish,
                writer_worker,
                &session.lanes,
                &session.groups,
                session.background_group.as_ref(),
                progress,
                &mut trace,
            ));

            // `cancel_rx` is consumed inside this `if let` block and dropped as soon as model
            // generation finishes, closing the channel before local commit begins.
            let model_result = if let Some(mut cancel_rx) = cancel {
                tokio::select! {
                    biased;
                    _ = &mut cancel_rx => {
                        Err(crate::Error::from(TurnCancelled))
                    }
                    res = model_future => res,
                }
            } else {
                model_future.await
            };

            let result = match model_result {
                Ok(artifacts) => {
                    drop(snapshot);
                    progress(TurnProgress::Committing);
                    Box::pin(self.commit_turn_artifacts(
                        &mut session.cache,
                        &owner,
                        context,
                        input,
                        request_id,
                        &attempt_id,
                        trace,
                        artifacts,
                    ))
                    .await
                }
                Err(err) if err.downcast_ref::<TurnCancelled>().is_some() => {
                    backend_session_cleanup
                        .finish(AttemptCompletion::Aborted)
                        .await;
                    if let Some(lifecycle) = lifecycle { lifecycle.finish(None).await; }
                    if let Some(lifecycle) = wish_lifecycle {
                        lifecycle.finish(None).await;
                    }
                    if let Err(record_error) = self.storage.cancel_attempt(&attempt_id).await {
                        tracing::error!(%attempt_id, error = %record_error, "failed to persist cancelled attempt");
                    }
                    return Err(err);
                }
                Err(err) => {
                    let stage = find_context_limit_error(&err).and_then(|ctx| ctx.lane.as_deref()).unwrap_or("turn");
                    if let Err(record_error) = trace.record_context_limit_error(stage, &err).await {
                        tracing::error!(%attempt_id, error = %record_error, "failed to persist context limit diagnostic stage");
                    }
                    Err(err)
                }
            };

            match &result {
                Ok(outcome) => {
                    let completion = outcome
                        .committed_turn_id
                        .as_deref()
                        .map_or(AttemptCompletion::Aborted, AttemptCompletion::TurnCommitted);
                    let history_outcome = outcome.committed_turn_id.is_some().then(|| {
                        crate::components::writing::history_lane_outcome(
                            outcome.writer_committed_history.as_deref(),
                        )
                    });
                    backend_session_cleanup
                        .finish_with_history(completion, history_outcome.as_slice())
                        .await;
                    tracing::info!(
                        attempt_id = %attempt_id,
                        turn_id = %outcome.turn.turn_id,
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
                    backend_session_cleanup
                        .finish(AttemptCompletion::Aborted)
                        .await;
                    if let Err(record_error) = self
                        .storage
                        .fail_attempt(&attempt_id, &format!("{error:#}"))
                        .await
                    {
                        tracing::error!(%attempt_id, error = %record_error, "failed to persist generation failure");
                    }
                }
            }
            if let Some(lifecycle) = lifecycle {
                lifecycle
                    .finish(
                        result
                            .as_ref()
                            .ok()
                            .and_then(|outcome| outcome.committed_turn_id.as_deref()),
                    )
                    .await;
            }
            if let Some(lifecycle) = wish_lifecycle {
                lifecycle
                    .finish(
                        result
                            .as_ref()
                            .ok()
                            .and_then(|outcome| outcome.committed_turn_id.as_deref()),
                    )
                    .await;
            }
            result.map(|outcome| TurnExecution {
                turn: outcome.turn,
                context_warnings: outcome.context_warnings,
            })
        })
        .await;
        session.drain_groups().await;
        result
    }

    pub async fn run_options(
        &self,
        session_id: &str,
        player_hint: Option<&str>,
        request_id: &str,
    ) -> Result<CheckedStoredOptions> {
        self.run_options_cancellable(session_id, player_hint, request_id, &|_| {}, None)
            .await
    }

    pub async fn run_options_cancellable(
        &self,
        session_id: &str,
        player_hint: Option<&str>,
        request_id: &str,
        progress: &(dyn Fn(TurnProgress) + Send + Sync),
        cancel: Option<tokio::sync::oneshot::Receiver<()>>,
    ) -> Result<CheckedStoredOptions> {
        self.run_options_execution(session_id, player_hint, request_id, progress, cancel)
            .await
            .map(|outcome| outcome.options)
    }

    pub async fn run_options_execution(
        &self,
        session_id: &str,
        player_hint: Option<&str>,
        request_id: &str,
        progress: &(dyn Fn(TurnProgress) + Send + Sync),
        cancel: Option<tokio::sync::oneshot::Receiver<()>>,
    ) -> Result<OptionsExecution> {
        let mut session = self.open_foreground(session_id)?;
        let result = self
            .run_options_in(&mut session, player_hint, request_id, progress, cancel)
            .await;
        session.close().await;
        result
    }

    pub async fn run_options_in(
        &self,
        session: &mut ForegroundSession,
        player_hint: Option<&str>,
        request_id: &str,
        progress: &(dyn Fn(TurnProgress) + Send + Sync),
        cancel: Option<tokio::sync::oneshot::Receiver<()>>,
    ) -> Result<OptionsExecution> {
        let owner = session.checked_owner(&self.storage)?;
        let session_id = owner.session_id();

        if !self.options.enabled {
            anyhow::bail!("建议选项功能已禁用（可在 options.toml 中启用）");
        }
        let client = self.clients.options.as_deref().ok_or_else(|| {
            ConfigError::InvalidConfiguration("enabled options requires its own client".into())
        })?;
        let bound = clients::BoundClient::new(client, &session.lanes);
        let client = &bound;
        let snapshot = self.foreground_snapshot(session).await?;
        let initial_context = &snapshot.story;
        initial_context.require_player()?;
        let planning_state = &snapshot.planning;
        if self.storage.boundary(session_id).await? != initial_context.session.boundary() {
            return Err(StorageError::ConcurrentTurnConflict.into());
        }

        let attempt_id = Uuid::now_v7().to_string();
        let started_at = Instant::now();
        self.storage
            .start_attempt(CheckedGenerationAttempt::running(
                attempt_id.clone(),
                session_id.to_owned(),
                request_id.to_owned(),
                initial_context.session.last_turn_id.clone(),
                AttemptKind::Options,
            ))
            .await?;
        tracing::info!(
            attempt_id = %attempt_id,
            session_id = %session_id,
            turn_sequence = initial_context.next_turn_number(),
            "options generation started"
        );
        // Suggestions use their own read-only snapshot while idle work continues.
        let backend_session_cleanup = nekos_inference::SessionReuseCleanupGuard::new(
            client.runtime().into_iter().cloned().collect(),
            attempt_id.clone(),
            &session.lanes,
        );
        let mut trace = AttemptTrace::new(&self.storage, &attempt_id, request_id);

        progress(TurnProgress::OptionsGeneration);
        let world_view = planning_state.as_deref().map(|state| state.options_view());
        let turn_ctx = crate::components::context::TurnContext::new(
            initial_context,
            "",
            request_id,
            &attempt_id,
        );

        let gen_future = Box::pin(generate_options(
            client,
            &self.options,
            &turn_ctx,
            world_view.as_ref(),
            player_hint,
        ));
        // `cancel_rx` is consumed inside this `if let` block and dropped as soon as model
        // generation finishes, closing the channel before local option persistence begins.
        let outcome = if let Some(mut cancel_rx) = cancel {
            tokio::select! {
                biased;
                _ = &mut cancel_rx => OptionsOutcome::Cancelled,
                res = gen_future => OptionsOutcome::Completed(res),
            }
        } else {
            OptionsOutcome::Completed(gen_future.await)
        };

        let gen_res = match outcome {
            OptionsOutcome::Cancelled => {
                backend_session_cleanup
                    .finish(AttemptCompletion::Aborted)
                    .await;
                if let Err(record_error) = self.storage.cancel_attempt(&attempt_id).await {
                    tracing::error!(%attempt_id, error = %record_error, "failed to persist cancelled options attempt");
                }
                return Err(crate::Error::from(TurnCancelled));
            }
            OptionsOutcome::Completed(res) => res,
        };

        let (option_set_res, stages) = match gen_res {
            Ok(generated) => (Ok(generated.option_set), generated.stages),
            Err(gen_err) => (Err(gen_err.source), gen_err.stages),
        };
        let failed_stage = if stages.is_empty() {
            "options_generation".to_owned()
        } else {
            format!("options_repair_{}", stages.len())
        };
        let mut trace_error = None;
        for (stage_name, output) in &stages {
            if let Err(err) = trace
                .record_model_stage(
                    stage_name,
                    client.backend_name(),
                    client.model_name(),
                    output,
                )
                .await
            {
                trace_error = Some(err);
                break;
            }
        }

        let final_result = match (trace_error, option_set_res) {
            (Some(err), _) | (None, Err(err)) => {
                if let Err(record_error) =
                    trace.record_context_limit_error(&failed_stage, &err).await
                {
                    tracing::error!(%attempt_id, error = %record_error, "failed to persist options context limit diagnostic stage");
                }
                Err(err)
            }
            (None, Ok(option_set)) => {
                let (_, context_warnings) = trace.into_parts();
                self.persist_generated_options(
                    &mut session.cache,
                    initial_context,
                    player_hint,
                    &attempt_id,
                    option_set,
                )
                .await
                .map(|options| OptionsExecution {
                    options,
                    context_warnings,
                })
            }
        };

        match &final_result {
            Ok(_) => {
                backend_session_cleanup
                    .finish(AttemptCompletion::ReadOnlyCompleted)
                    .await;
                tracing::info!(
                    attempt_id = %attempt_id,
                    elapsed_ms = started_at.elapsed().as_millis(),
                    "options generation completed"
                );
            }
            Err(error) => {
                tracing::warn!(
                    attempt_id = %attempt_id,
                    elapsed_ms = started_at.elapsed().as_millis(),
                    error = %format_args!("{error:#}"),
                    "options generation failed"
                );
                backend_session_cleanup
                    .finish(AttemptCompletion::Aborted)
                    .await;
                if let Err(record_error) = self
                    .storage
                    .fail_attempt(&attempt_id, &format!("{error:#}"))
                    .await
                {
                    tracing::error!(%attempt_id, error = %record_error, "failed to persist options generation failure");
                }
            }
        }
        final_result
    }

    async fn persist_generated_options(
        &self,
        cache: &mut session_cache::SessionStorageCache,
        context: &StoryContext,
        player_hint: Option<&str>,
        attempt_id: &str,
        option_set: CheckedOptionSet,
    ) -> Result<CheckedStoredOptions> {
        let boundary = context.session.boundary();
        let stored = CheckedStoredOptions::from_checked(
            context.session.player_character.trim().to_owned(),
            player_hint
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            attempt_id.to_owned(),
            option_set,
        )?;
        cache
            .save_options(&self.storage, &boundary, &stored)
            .await?;
        Ok(stored)
    }

    #[allow(clippy::too_many_arguments)]
    async fn generate_turn_models(
        &self,
        snapshot: &SessionSnapshot,
        input: &str,
        request_id: &str,
        root_session_id: &str,
        prewarmed: prewarm::SubmittedRecognitions,
        prewarmed_wish: Option<crate::components::planning::drama::wish::ReadyWish>,
        writer_worker: Option<PrewarmWorker>,
        lanes: &nekos_inference::SessionLanes,
        groups: &prewarm::ReviewGroups,
        background_group: Option<&nekos_inference::PrefixGroup>,
        progress: &(dyn Fn(TurnProgress) + Send + Sync),
        trace: &mut AttemptTrace<'_>,
    ) -> Result<GeneratedTurnArtifacts> {
        let bind = |c| clients::BoundClient::new(c, lanes);
        let planning_clients = self
            .clients
            .planning
            .iter()
            .map(|(&task, c)| (task, bind(c)))
            .collect();
        let planning = PlanningPipeline {
            draft_model: self.clients.draft.model_name(),
            state: snapshot.planning.as_deref(),
            storage: &self.storage,
            config: self.planner.as_ref(),
            clients: &planning_clients,
            background_group,
            progress,
        };
        let (context, plan) = Box::pin(planning.plan_world(
            snapshot.story.clone(),
            input,
            root_session_id,
            trace,
            prewarmed,
            prewarmed_wish,
        ))
        .await?;
        progress(TurnProgress::DraftGeneration);
        if let Some(worker) = writer_worker {
            let _ = worker.await;
        }
        let audits = self
            .clients
            .audits
            .iter()
            .map(|(id, c)| (id.clone(), clients::BoundClient::new(c, lanes)))
            .collect();
        let expressions = self
            .clients
            .expression_tasks
            .iter()
            .map(|(id, c)| (id.clone(), clients::BoundClient::new(c.as_ref(), lanes)))
            .collect();
        let repetition = self
            .clients
            .repetition
            .as_deref()
            .map(|c| clients::BoundClient::new(c, lanes));
        let narrative = TurnNarrativePipeline {
            groups,
            history: &snapshot.writer_history,
            storage: &self.storage,
            draft_client: &clients::BoundClient::new(&self.clients.draft, lanes),
            revision_client: &clients::BoundClient::new(&self.clients.revision, lanes),
            audit_clients: &audits,
            verification_client: &clients::BoundClient::new(&self.clients.verification, lanes),
            revision_continuity_client: &clients::BoundClient::new(
                &self.clients.revision_continuity,
                lanes,
            ),
            expression_clients: &expressions,
            repetition_client: repetition.as_ref().map(|c| c as &dyn StructuredClient),
            workflow: &self.workflow,
            writer: &self.writer,
            revision_writer: &self.revision_writer,
            review: &self.review,
            progress,
        };
        let turn_narrative::TurnNarrative {
            plan,
            writer_model,
            draft: final_result,
            response: final_writer_response,
            revised,
            committed_history_prefix,
            expression_labels,
            proposal_rejections,
        } = Box::pin(narrative.generate(&context, input, request_id, root_session_id, plan, trace))
            .await?;
        if !proposal_rejections.is_empty() {
            trace
                .record_local_stage(
                    LocalDiagnosticStage::ProposalRejections,
                    "proposal_feedback",
                    serde_json::to_string(&proposal_rejections)?,
                )
                .await?;
        }
        let adv = Box::pin(self.direct_adv(snapshot, input, &final_result, lanes, progress, trace))
            .await?;
        Ok(GeneratedTurnArtifacts {
            adv,
            plan,
            writer_model,
            draft: final_result,
            response: final_writer_response,
            revised,
            committed_history_prefix,
            expression_labels,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn commit_turn_artifacts(
        &self,
        cache: &mut session_cache::SessionStorageCache,
        owner: &std::sync::Arc<nekos_storage::SessionOwner>,
        context: std::sync::Arc<StoryContext>,
        input: &str,
        request_id: &str,
        attempt_id: &str,
        trace: AttemptTrace<'_>,
        artifacts: GeneratedTurnArtifacts,
    ) -> Result<CommittedTurnOutcome> {
        let pending_turn_id = Uuid::now_v7().to_string();
        let turn_sequence = context.next_turn_sequence();
        let next_planning = artifacts.plan.as_ref().map(|plan| plan.state().clone());
        let prepared =
            crate::components::turns::PreparedTurn::new(&context, artifacts.draft, artifacts.plan)?;
        let committed_writer_response =
            crate::components::writing::native_history::committed_writer_response(
                artifacts.response,
            );
        let (usage, context_warnings) = trace.into_parts();
        let pending = PendingTurn {
            content: prepared,
            expected: context.session.boundary(),
            turn_id: pending_turn_id.clone(),
            request_id: request_id.to_owned(),
            turn_sequence,
            user_input: input.to_owned(),
            usage,
            attempt_id: attempt_id.to_owned(),
            writer_model: artifacts.writer_model,
            writer_response: committed_writer_response.clone(),
        };
        let jobs = artifacts
            .adv
            .iter()
            .flat_map(crate::components::adv::CheckedTrack::jobs)
            .cloned()
            .collect::<Vec<_>>();
        drop(context);
        let completed = cache
            .commit(
                &self.storage,
                pending,
                artifacts.adv,
                next_planning,
                self.clients.draft.model_name(),
            )
            .await?;
        if completed.turn_id == pending_turn_id {
            if let Some(queue) = &self.image_queue {
                queue.submit(owner, &completed.turn_id, jobs, false).await;
            }
            for cache in artifacts.expression_labels {
                if let Err(error) = expression_storage::save(
                    &self.storage,
                    &cache.namespace,
                    &completed.turn_id,
                    &cache.entry,
                )
                .await
                {
                    tracing::warn!(error=%error, "expression task labels not cached");
                }
            }
        }
        let committed_turn_id = (completed.turn_id == pending_turn_id).then_some(pending_turn_id);
        let writer_committed_history =
            (committed_turn_id.is_some() && !artifacts.revised).then(|| {
                crate::components::writing::native_history::extend_committed_history(
                    artifacts.committed_history_prefix,
                    input,
                    &completed.end_time,
                    committed_writer_response,
                )
            });
        Ok(CommittedTurnOutcome {
            turn: completed,
            committed_turn_id,
            writer_committed_history,
            context_warnings,
        })
    }

    fn inference_runtimes(&self) -> Vec<&nekos_inference::Runtime> {
        self.clients.runtimes()
    }

    /// Wait after all foreground and speculative producers have stopped.
    pub async fn wait_for_cleanup(&self) {
        for runtime in self.inference_runtimes() {
            if let Err(error) = runtime.wait_for_cleanup().await {
                tracing::warn!(%error, "backend cleanup failed");
            }
        }
    }

    pub async fn shutdown(&self) {
        if let Some(queue) = &self.image_queue {
            queue.stop(None).await;
        }
        self.wait_for_cleanup().await;
        for runtime in self.inference_runtimes() {
            if let Err(error) = runtime.backend().shutdown().await {
                tracing::warn!(%error, "backend shutdown failed");
            }
        }
    }

    pub fn storage(&self) -> &Storage {
        &self.storage
    }

    /// Probe configured external CLI versions once per backend instance.
    ///
    /// Probing is non-fatal: unverified versions or probe failures emit warnings
    /// and are reflected in `:debug config` without blocking startup or turns.
    pub async fn probe_cli_versions(&self) {
        let mut seen = std::collections::HashSet::new();
        let runtimes: Vec<_> = self
            .inference_runtimes()
            .into_iter()
            .filter(|runtime| {
                seen.insert(std::ptr::from_ref(runtime.backend()).cast::<()>().addr())
            })
            .collect();
        let structured = futures::future::join_all(
            runtimes
                .into_iter()
                .map(nekos_inference::Runtime::check_cli_version),
        );
        let images = async {
            if let Some(client) = self.clients.image_client() {
                client.check_cli_version().await;
            }
        };
        tokio::join!(structured, images);
    }

    pub fn model_context_windows(&self) -> std::collections::BTreeMap<(String, String), u64> {
        self.clients
            .context_policies()
            .into_iter()
            .map(|((backend, model), policy)| {
                (
                    (backend.to_owned(), model.to_owned()),
                    policy.context_window(),
                )
            })
            .collect()
    }

    pub fn debug_config(&self) -> DebugConfigInfo {
        use strum::VariantArray;
        let mut backend_cache_strategies = std::collections::BTreeMap::new();
        for entry in &self.configured_backend_strategies {
            backend_cache_strategies.insert(entry.backend.clone(), entry.cache_strategy);
        }
        let mut backend_environments = std::collections::BTreeSet::new();
        let mut image_environment = self.clients.image_client();
        for runtime in self.inference_runtimes() {
            backend_cache_strategies
                .entry(runtime.backend().name().to_owned())
                .or_insert_with(|| runtime.cache_strategy());
            if let Some(summary) = runtime.configuration_summary() {
                if runtime.backend().name() == crate::config::BackendKind::CodexAppServer.wire_id()
                {
                    image_environment = None;
                }
                backend_environments.insert(summary);
            }
        }
        if let Some(client) = image_environment {
            backend_environments.insert(client.configuration_summary());
        }
        DebugConfigInfo {
            context_limits: self
                .clients
                .context_policies()
                .into_iter()
                .map(|((backend, model), policy)| DebugContextLimit {
                    backend: backend.to_owned(),
                    model: model.to_owned(),
                    context_window: policy.context_window(),
                    warn_ratio: policy.warn_ratio(),
                    error_ratio: policy.error_ratio(),
                    warn_tokens: policy.warn_tokens(),
                    error_tokens: policy.error_tokens(),
                })
                .collect(),
            backend_environments: backend_environments.into_iter().collect(),
            backend_cache_strategies: backend_cache_strategies
                .into_iter()
                .map(|(backend, cache_strategy)| DebugBackendCacheStrategy {
                    backend,
                    cache_strategy,
                })
                .collect(),
            content_id: self.catalog().id().to_owned(),
            database_path: self.storage.path().to_path_buf(),
            max_revision_rounds: self.workflow.max_revision_rounds,
            writer_binding: DebugModelBinding::from_client(&self.clients.draft),
            writer_history: self.writer.history,
            writer_config: DebugWritingConfig::from_config(&self.writer),
            revision_writer_binding: DebugModelBinding::from_client(&self.clients.revision),
            revision_writer_history: self.revision_writer.history,
            revision_writer_config: DebugWritingConfig::from_config(&self.revision_writer),
            verification_binding: DebugModelBinding::from_client(&self.clients.verification),
            verification_history: self.review.verification.history,
            verification_prefix_scope: self.review.verification.prefix_scope.as_str().to_owned(),
            revision_continuity_binding: DebugModelBinding::from_client(
                &self.clients.revision_continuity,
            ),
            revision_continuity_history: self.review.revision_continuity.history,
            revision_continuity_prefix_scope: self
                .review
                .revision_continuity
                .prefix_scope
                .as_str()
                .to_owned(),
            audit_bindings: self
                .clients
                .audits
                .iter()
                .map(|(id, client)| {
                    let cfg = self.review.audits.iter().find(|a| &a.id == id);
                    DebugAuditBinding {
                        id: id.as_str().into(),
                        world: cfg.map_or(
                            crate::components::review::config::AuditWorldMode::Review,
                            |a| a.world,
                        ),
                        history: cfg
                            .map_or(crate::components::context::HistoryPolicy::full(), |a| {
                                a.history
                            }),
                        prefix_scope: cfg
                            .map_or_else(|| "none".into(), |a| a.prefix_scope.as_str().to_owned()),
                        binding: DebugModelBinding::from_client(client),
                    }
                })
                .collect(),
            repetition: DebugRepetitionConfig {
                enabled: self.review.repetition.enabled,
                history: self.review.repetition.history,
                recent_window: self.review.repetition.recent_window,
                focus_window: self.review.repetition.focus_window,
                replay_window: self.review.repetition.replay_window,
            },
            repetition_binding: self
                .clients
                .repetition
                .as_ref()
                .map(|client| DebugModelBinding::from_client(client.as_ref())),
            expression_tasks: self
                .review
                .expression_tasks
                .iter()
                .map(|t| {
                    let client = self.clients.expression_tasks.get(&t.id);
                    let backend = client.map_or("-", |c| c.backend_name()).to_string();
                    let model = client.map_or("-", |c| c.model_name()).to_string();
                    DebugExpressionTaskBinding {
                        id: t.id.clone(),
                        enabled: t.enabled,
                        history: t.history,
                        scene: t.context.scene,
                        recent_turns: t.context.recent_turns,
                        include_target_narrative: t.context.include_target_narrative,
                        world: t.context.world,
                        binding: DebugModelBinding { backend, model },
                    }
                })
                .collect(),
            planner_enabled: self.planner.is_some(),
            writer_policy: self
                .planner
                .as_ref()
                .map(|p| p.writer_policies[self.clients.draft.model_name()]),
            background_context: self.planner.as_ref().map(|p| DebugBackgroundContextConfig {
                history: p.background.history,
                prefix_scope: p.background_prefix_scope().as_str().to_owned(),
            }),
            planning_windows: self.planner.as_ref().map(|p| DebugPlanningWindowsConfig {
                persona_metric_window: p.persona_metric_window(),
                relationships_opportunity_window: p.relationships_opportunity_window(),
                characterizations_metric_window: p.characterizations_metric_window(),
            }),
            planning_tasks: crate::components::planning::PlanningTask::VARIANTS
                .iter()
                .map(|&t| {
                    let enabled = self.planner.as_ref().is_some_and(|p| p.enabled(t));
                    let history = self.planner.as_ref().and_then(|p| p.task_history(t));
                    let client = self.clients.planning.get(&t);
                    let backend = client.map_or("-", |c| c.backend_name()).to_string();
                    let model = client.map_or("-", |c| c.model_name()).to_string();
                    DebugTaskBinding {
                        id: t.configuration_key().to_string(),
                        enabled,
                        history,
                        binding: DebugModelBinding { backend, model },
                    }
                })
                .collect(),
            drama_enabled: self.planner.as_ref().is_some_and(|p| p.drama().is_some()),
            drama_intervention: self.planner.as_ref().and_then(|p| p.drama()).map(|d| {
                use crate::components::planning::characterization::Activation;
                let iv = d.intervention();
                let candidates = |activation| {
                    d.characterizations()
                        .candidates
                        .iter()
                        .filter(|c| c.activation == activation && c.weight > 0)
                        .count()
                };
                DebugDramaInterventionConfig {
                    proactive_candidates: candidates(Activation::Proactive),
                    evidence_candidates: candidates(Activation::Evidence),
                    cooldown_turns: iv.cooldown_turns,
                    max_direction_actors: iv.max_direction_actors,
                    sampling_seed: iv.sampling_seed.clone(),
                    appearance_window: iv.diversity.appearance_window,
                    appearance_penalty: iv.diversity.appearance_penalty,
                }
            }),
            counterpart_selection: self
                .planner
                .as_ref()
                .and_then(|p| p.drama())
                .map(|d| d.intervention().counterpart_selection.clone()),
            facet_comedy: self.planner.as_ref().and_then(|p| p.drama()).map(|d| {
                let ed = d.event_designer();
                DebugFacetComedyConfig {
                    enabled: ed.facet_comedy.enabled,
                    probability: ed.facet_comedy.probability,
                    eligible_facets: d.facets().iter().filter(|f| f.comedy_eligible).count(),
                    total_facets: d.facets().len(),
                }
            }),
            reactive_comedy: self.planner.as_ref().and_then(|p| p.drama()).map(|d| {
                let rc = &d.event_designer().reactive_comedy;
                DebugReactiveComedyConfig {
                    enabled: rc.enabled,
                    probability: rc.probability,
                }
            }),
            comedy_escalation: self.planner.as_ref().and_then(|p| p.drama()).map(|d| {
                let ce = &d.event_designer().comedy_escalation;
                DebugComedyEscalationConfig {
                    enabled: ce.enabled,
                    soft_beats: ce.soft_beats,
                    hard_max_beats: ce.hard_max_beats,
                }
            }),
            setups: self.planner.as_ref().and_then(|p| {
                let setups = &p.drama()?.event_designer().setups;
                Some(DebugSetupsConfig {
                    candidate_count: setups.candidate_count,
                    max_active_hooks: setups.max_active_hooks,
                    max_scheduled_hooks: setups.max_scheduled_hooks,
                    history: p.task_history(crate::components::planning::PlanningTask::Events)?,
                })
            }),
            payoff: self.planner.as_ref().and_then(|p| p.drama()).map(|d| {
                let po = &d.event_designer().payoff;
                DebugPayoffConfig {
                    backoff_schedule_turns: po.backoff_schedule_turns.clone(),
                }
            }),
            turn_assessment_history: self.planner.as_ref().and_then(|p| {
                let task = crate::components::planning::PlanningTask::TurnAssessment;
                p.task_history(task).filter(|_| p.enabled(task))
            }),
            environment: self.planner.as_ref().and_then(|p| p.drama()).map(|d| {
                let env = &d.event_designer().environment;
                DebugEnvironmentConfig {
                    enabled: env.enabled,
                    entry_probability: env.entry_probability,
                    offbeat_probability: env.offbeat_probability,
                    turn_pressure: env.turn_pressure,
                    minute_cap: env.minute_cap,
                    minutes_per_pressure: env.minutes_per_pressure,
                    probability_divisor: env.probability_divisor,
                    cooldown_turns: env.cooldown_turns,
                    dedup_window: env.dedup_window,
                }
            }),
            wish: self.planner.as_ref().and_then(|p| p.drama()).map(|d| {
                let wish = &d.event_designer().wish;
                DebugWishConfig {
                    enabled: wish.enabled,
                    target_pool_size: wish.target_pool_size,
                    max_dormant_wishes: wish.max_dormant_wishes,
                    max_dormant_turns: wish.max_dormant_turns,
                    max_unperformed_attempts: wish.max_unperformed_attempts,
                    generation_cooldown_turns: wish.generation_cooldown_turns,
                    surface_cooldown_turns: wish.surface_cooldown_turns,
                    dedup_window: wish.dedup_window,
                    turn_pressure: wish.turn_pressure,
                    minute_cap: wish.minute_cap,
                    minutes_per_pressure: wish.minutes_per_pressure,
                    probability_divisor: wish.probability_divisor,
                    eligible_facets: d.facets().iter().filter(|f| f.wish_eligible).count(),
                    total_facets: d.facets().len(),
                    partner_selection: wish.partner_selection.clone(),
                }
            }),
            adv: self.clients.adv.as_ref().map(|binding| DebugAdvConfig {
                direction: binding.director.as_ref().map(|d| DebugDirectionConfig {
                    idle_actors: d.portraits.idle_actor_ids().count(),
                    binding: DebugModelBinding::from_client(d.client.as_ref()),
                    protocol_repair_attempts: d.repair.attempts(),
                }),
                binding: DebugModelBinding::from_client(binding.client.as_ref()),
                protocol_repair_attempts: binding.repair().attempts(),
                image_model: binding.painting().map(|p| p.model().into()),
                image_effort: binding.painting().map(|p| p.effort().into()),
                policy: binding.painting().map(|p| p.policy().clone()),
            }),
            options: DebugOptionsConfig {
                enabled: self.options.enabled,
                option_count: self.options.option_count,
                history: self.options.history,
                protocol_repair_attempts: self.options.protocol_repair_attempts,
                binding: self
                    .clients
                    .options
                    .as_ref()
                    .map(|client| DebugModelBinding::from_client(client.as_ref())),
            },
        }
    }
}

/// Credential-free backend cache strategy summary for configuration inspection.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugBackendCacheStrategy {
    pub backend: String,
    pub cache_strategy: nekos_contracts::backend::CacheStrategyKind,
}

/// Credential-free model identity for configuration inspection.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugModelBinding {
    pub backend: String,
    pub model: String,
}

impl DebugModelBinding {
    fn from_client(client: &(impl StructuredClient + ?Sized)) -> Self {
        Self {
            backend: client.backend_name().to_owned(),
            model: client.model_name().to_owned(),
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugAuditBinding {
    pub id: String,
    pub world: crate::components::review::config::AuditWorldMode,
    pub history: crate::components::context::HistoryPolicy,
    pub prefix_scope: String,
    pub binding: DebugModelBinding,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugWritingConfig {
    pub has_turn_reminder: bool,
}

impl DebugWritingConfig {
    fn from_config(config: &CheckedWritingConfig) -> Self {
        Self {
            has_turn_reminder: config.turn_reminder.is_some(),
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugDramaInterventionConfig {
    pub proactive_candidates: usize,
    pub evidence_candidates: usize,
    pub cooldown_turns: usize,
    pub max_direction_actors: usize,
    pub sampling_seed: Option<String>,
    pub appearance_window: usize,
    pub appearance_penalty: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugExpressionTaskBinding {
    pub id: String,
    pub enabled: bool,
    pub history: crate::components::context::HistoryPolicy,
    pub scene: bool,
    pub recent_turns: usize,
    pub include_target_narrative: bool,
    pub world: crate::components::expression_tasks::config::WorldMode,
    pub binding: DebugModelBinding,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugTaskBinding {
    pub id: String,
    pub enabled: bool,
    pub history: Option<crate::components::context::HistoryPolicy>,
    pub binding: DebugModelBinding,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugRepetitionConfig {
    pub enabled: bool,
    pub history: crate::components::context::HistoryPolicy,
    pub recent_window: usize,
    pub focus_window: usize,
    pub replay_window: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugOptionsConfig {
    pub enabled: bool,
    pub option_count: usize,
    pub history: crate::components::context::HistoryPolicy,
    pub protocol_repair_attempts: usize,
    pub binding: Option<DebugModelBinding>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugFacetComedyConfig {
    pub enabled: bool,
    pub probability: f64,
    pub eligible_facets: usize,
    pub total_facets: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugReactiveComedyConfig {
    pub enabled: bool,
    pub probability: f64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugComedyEscalationConfig {
    pub enabled: bool,
    pub soft_beats: usize,
    pub hard_max_beats: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugBackgroundContextConfig {
    pub history: crate::components::context::HistoryPolicy,
    pub prefix_scope: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugPlanningWindowsConfig {
    pub persona_metric_window: usize,
    pub relationships_opportunity_window: usize,
    pub characterizations_metric_window: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugSetupsConfig {
    pub candidate_count: usize,
    pub max_active_hooks: usize,
    pub max_scheduled_hooks: usize,
    pub history: crate::components::context::HistoryPolicy,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugPayoffConfig {
    pub backoff_schedule_turns: Vec<usize>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugEnvironmentConfig {
    pub enabled: bool,
    pub entry_probability: f64,
    pub offbeat_probability: f64,
    pub turn_pressure: f64,
    pub minute_cap: f64,
    pub minutes_per_pressure: f64,
    pub probability_divisor: f64,
    pub cooldown_turns: usize,
    pub dedup_window: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugWishConfig {
    pub enabled: bool,
    pub target_pool_size: usize,
    pub max_dormant_wishes: usize,
    pub max_dormant_turns: usize,
    pub max_unperformed_attempts: usize,
    pub generation_cooldown_turns: usize,
    pub surface_cooldown_turns: usize,
    pub dedup_window: usize,
    pub turn_pressure: f64,
    pub minute_cap: f64,
    pub minutes_per_pressure: f64,
    pub probability_divisor: f64,
    pub eligible_facets: usize,
    pub total_facets: usize,
    pub partner_selection: crate::components::planning::drama::WishPartnerSelectionConfig,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugContextLimit {
    pub backend: String,
    pub model: String,
    pub context_window: u64,
    pub warn_ratio: f64,
    pub error_ratio: f64,
    pub warn_tokens: u64,
    pub error_tokens: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugConfigInfo {
    pub backend_environments: Vec<String>,
    pub backend_cache_strategies: Vec<DebugBackendCacheStrategy>,
    pub context_limits: Vec<DebugContextLimit>,
    pub content_id: String,
    pub database_path: std::path::PathBuf,
    pub max_revision_rounds: usize,
    pub writer_binding: DebugModelBinding,
    pub writer_history: crate::components::context::HistoryPolicy,
    pub writer_config: DebugWritingConfig,
    pub revision_writer_binding: DebugModelBinding,
    pub revision_writer_history: crate::components::context::HistoryPolicy,
    pub revision_writer_config: DebugWritingConfig,
    pub verification_binding: DebugModelBinding,
    pub verification_history: crate::components::context::HistoryPolicy,
    pub verification_prefix_scope: String,
    pub revision_continuity_binding: DebugModelBinding,
    pub revision_continuity_history: crate::components::context::HistoryPolicy,
    pub revision_continuity_prefix_scope: String,
    pub audit_bindings: Vec<DebugAuditBinding>,
    pub repetition: DebugRepetitionConfig,
    pub repetition_binding: Option<DebugModelBinding>,
    pub expression_tasks: Vec<DebugExpressionTaskBinding>,
    pub planner_enabled: bool,
    pub writer_policy: Option<crate::components::planning::config::WriterPolicy>,
    pub background_context: Option<DebugBackgroundContextConfig>,
    pub planning_windows: Option<DebugPlanningWindowsConfig>,
    pub planning_tasks: Vec<DebugTaskBinding>,
    pub drama_enabled: bool,
    pub drama_intervention: Option<DebugDramaInterventionConfig>,
    pub counterpart_selection:
        Option<crate::components::planning::drama::CounterpartSelectionConfig>,
    pub facet_comedy: Option<DebugFacetComedyConfig>,
    pub reactive_comedy: Option<DebugReactiveComedyConfig>,
    pub comedy_escalation: Option<DebugComedyEscalationConfig>,
    pub setups: Option<DebugSetupsConfig>,
    pub payoff: Option<DebugPayoffConfig>,
    pub turn_assessment_history: Option<crate::components::context::HistoryPolicy>,
    pub environment: Option<DebugEnvironmentConfig>,
    pub wish: Option<DebugWishConfig>,
    pub adv: Option<DebugAdvConfig>,
    pub options: DebugOptionsConfig,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugDirectionConfig {
    pub idle_actors: usize,
    pub binding: DebugModelBinding,
    pub protocol_repair_attempts: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugAdvConfig {
    pub direction: Option<DebugDirectionConfig>,
    pub image_model: Option<String>,
    pub image_effort: Option<String>,
    pub policy: Option<crate::components::adv::Policy<crate::components::adv::Checked>>,
    pub binding: DebugModelBinding,
    pub protocol_repair_attempts: usize,
}

enum OptionsOutcome {
    Completed(std::result::Result<GeneratedOptions, GenerateOptionsError>),
    Cancelled,
}

struct GeneratedTurnArtifacts {
    adv: Option<crate::components::adv::CheckedTrack>,
    plan: Option<PlannedWorld>,
    writer_model: String,
    draft: crate::components::writing::CheckedTurnDraft,
    response: nekos_inference::types::ModelContent,
    revised: bool,
    committed_history_prefix: Vec<nekos_inference::types::ModelContent>,
    expression_labels: Vec<crate::components::expression_tasks::CandidateCache>,
}

struct CommittedTurnOutcome {
    turn: CompletedTurn,
    committed_turn_id: Option<String>,
    writer_committed_history: Option<Vec<nekos_inference::types::ModelContent>>,
    context_warnings: Vec<ContextWarningNotice>,
}

impl
    Orchestrator<
        nekos_inference::types::ConfiguredClient<nekos_inference::InferenceClient>,
        nekos_inference::types::ConfiguredClient<nekos_inference::InferenceClient>,
        nekos_inference::types::ConfiguredClient<nekos_inference::InferenceClient>,
    >
{
    /// Consume a fully prepared startup aggregate without rechecking its static contracts.
    pub fn from_startup(
        storage: Storage,
        config: crate::config::StartupConfig<crate::config::StartupReady>,
    ) -> Result<Self> {
        let catalog = config.catalog().clone();
        let llm_backends = config.llm_backends();
        let configured_backend_strategies: Vec<DebugBackendCacheStrategy> = [
            (
                llm_backends.claude_code.is_some(),
                crate::config::BackendKind::ClaudeCode,
            ),
            (
                llm_backends.antigravity.is_some(),
                crate::config::BackendKind::Antigravity,
            ),
            (
                llm_backends.codex_app_server.is_some(),
                crate::config::BackendKind::CodexAppServer,
            ),
        ]
        .into_iter()
        .filter(|(enabled, _)| *enabled)
        .map(|(_, kind)| DebugBackendCacheStrategy {
            backend: kind.wire_id().to_owned(),
            cache_strategy: kind.cache_strategy(),
        })
        .collect();
        let crate::config::PreparedStartupParts {
            workflow,
            planner,
            writer,
            revision_writer,
            review,
            options,
            bindings,
            ..
        } = config.into_parts();
        let clients = Clients {
            catalog,
            adv: bindings
                .adv
                .map(|binding| {
                    binding.try_map(|_, client| {
                        client
                            .build_structured(&storage)
                            .map(|client| Box::new(client) as Box<dyn StructuredClient>)
                    })
                })
                .transpose()?,
            draft: bindings.draft.build_structured(&storage)?,
            revision: bindings.revision.build_structured(&storage)?,
            audits: bindings
                .audits
                .into_iter()
                .map(|(id, binding)| Ok((id, binding.build_structured(&storage)?)))
                .collect::<Result<_>>()?,
            verification: bindings.verification.build_structured(&storage)?,
            revision_continuity: bindings.revision_continuity.build_structured(&storage)?,
            expression_tasks: bindings
                .expression_tasks
                .into_iter()
                .map(|(id, binding)| {
                    Ok((
                        id,
                        Box::new(binding.build_structured(&storage)?) as Box<dyn StructuredClient>,
                    ))
                })
                .collect::<Result<_>>()?,
            repetition: bindings
                .repetition
                .map(|binding| {
                    binding
                        .build_structured(&storage)
                        .map(|client| Box::new(client) as Box<dyn StructuredClient>)
                })
                .transpose()?,
            options: bindings
                .options
                .map(|binding| {
                    binding
                        .build_structured(&storage)
                        .map(|client| Box::new(client) as Box<dyn StructuredClient>)
                })
                .transpose()?,
            planning: bindings
                .planning
                .into_iter()
                .map(|(task, binding)| Ok((task, binding.build_structured(&storage)?)))
                .collect::<Result<_>>()?,
        };
        let mut orchestrator = Self::assembled(
            storage,
            clients,
            workflow,
            planner,
            writer,
            revision_writer,
            review,
            options,
        )?;
        orchestrator.configured_backend_strategies = configured_backend_strategies;
        Ok(orchestrator)
    }
}
