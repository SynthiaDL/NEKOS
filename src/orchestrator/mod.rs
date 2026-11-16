//! Public turn lifecycle and the single gameplay commit boundary.
use crate::components::context::persistence as context_storage;
use crate::components::expression_tasks::persistence as expression_storage;
use crate::components::planning::persistence as planning_storage;
use crate::components::turns::persistence as turn_storage;
pub mod config;
use crate::config::Error as ConfigError;
use crate::storage::Error as StorageError;
mod clients;
mod planning;
pub use clients::Clients;
mod trace;
mod turn_narrative;
use planning::PlanningPipeline;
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnProgress {
    WorldRecognition,
    CastingAndCharacterization,
    DramaCreation,
    DraftGeneration,
    ReviewProgress { completed: usize, total: usize },
    Revision { round: usize, max_rounds: usize },
    Committing,
}

impl TurnProgress {
    pub fn description(&self) -> String {
        match self {
            Self::WorldRecognition => "正在识别世界状态...".to_owned(),
            Self::CastingAndCharacterization => "正在进行选角与角色化...".to_owned(),
            Self::DramaCreation => "正在规划戏剧场景...".to_owned(),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("本轮生成已取消")]
pub struct TurnCancelled;

pub struct Orchestrator<W, R, P> {
    clients: Clients<W, R, P>,
    storage: Storage,
    workflow: config::CheckedWorkflowConfig,
    planner: Option<CheckedPlanningConfig>,
    writer: CheckedWritingConfig,
    revision_writer: CheckedWritingConfig,
    review: CheckedReviewConfig,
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
    ) -> Result<Self> {
        use strum::VariantArray;
        if let Some(planner) = &planner {
            review.repetition.validate_actors(&planner.characters)?;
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
        for task in &review.expression_tasks {
            task.validate_writer(clients.draft.model_name())?;
            if let Some(planner) = &planner {
                task.validate_actors(&planner.characters)?;
            }
            if task.enabled != clients.expression_tasks.contains_key(&task.id) {
                return Err(ConfigError::InvalidConfiguration(format!(
                    "expression task {} client must match enabled state",
                    task.id
                ))
                .into());
            }
        }
        if clients
            .expression_tasks
            .keys()
            .any(|id| !review.expression_tasks.iter().any(|t| &t.id == id))
        {
            return Err(
                ConfigError::InvalidConfiguration("unknown expression task client".into()).into(),
            );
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
        clients: Clients<W, R, P>,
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
        Box::pin(async move {
            if let Some(existing) =
                turn_storage::completed_by_request(&self.storage, session_id, request_id).await?
            {
                return Ok(existing);
            }
            let initial_context = context_storage::load_context(&self.storage, session_id).await?;
            if self.planner_enabled() {
                planning_storage::planning_state(
                    &self.storage,
                    &initial_context.session.boundary(),
                )
                .await?;
            }
            let backend_session_reuse_lease =
                crate::inference::lock_session_reuse(&self.inference_runtimes(), session_id).await;
            let backend_session_reuse_lock = if let Some(guard) = backend_session_reuse_lease {
                if let Some(existing) =
                    turn_storage::completed_by_request(&self.storage, session_id, request_id)
                        .await?
                {
                    return Ok(existing);
                }
                if self.storage.boundary(session_id).await? != initial_context.session.boundary() {
                    return Err(StorageError::ConcurrentTurnConflict.into());
                }
                Some(guard)
            } else {
                None
            };
            let context = initial_context;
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
                    linked_turn_id: None,
                    created_at: 0,
                    finished_at: None,
                })
                .await?;
            tracing::info!(
                attempt_id = %attempt_id,
                session_id = %session_id,
                turn_sequence = context.next_turn_number(),
                "turn started"
            );
            let backend_session_cleanup = crate::inference::SessionReuseCleanupGuard::new(
                self.inference_runtimes().into_iter().cloned().collect(),
                attempt_id.clone(),
            );

            let mut trace = AttemptTrace::new(&self.storage, &attempt_id, request_id);
            let root_session_id = self.storage.root_session_id(&context.session.id).await?;

            let model_future = Box::pin(self.generate_turn_models(
                &context,
                input,
                request_id,
                &root_session_id,
                &attempt_id,
                progress,
                &mut trace,
            ));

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
                    progress(TurnProgress::Committing);
                    self.commit_turn_artifacts(
                        context,
                        input,
                        request_id,
                        &attempt_id,
                        trace,
                        artifacts,
                    )
                    .await
                }
                Err(err) if err.downcast_ref::<TurnCancelled>().is_some() => {
                    backend_session_cleanup.finish(None).await;
                    if let Err(record_error) = self.storage.cancel_attempt(&attempt_id).await {
                        tracing::error!(%attempt_id, error = %record_error, "failed to persist cancelled attempt");
                    }
                    drop(backend_session_reuse_lock);
                    return Err(err);
                }
                Err(err) => Err(err),
            };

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
            drop(backend_session_reuse_lock);
            result.map(|(turn, _)| turn)
        })
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn generate_turn_models(
        &self,
        context: &StoryContext,
        input: &str,
        request_id: &str,
        root_session_id: &str,
        _attempt_id: &str,
        progress: &(dyn Fn(TurnProgress) + Send + Sync),
        trace: &mut AttemptTrace<'_>,
    ) -> Result<GeneratedTurnArtifacts> {
        let planning = PlanningPipeline {
            storage: &self.storage,
            config: self.planner.as_ref(),
            clients: &self.clients.planning,
            progress,
        };
        let (context, plan) =
            Box::pin(planning.plan_world(context.clone(), input, root_session_id, trace)).await?;
        let narrative = TurnNarrativePipeline {
            storage: &self.storage,
            draft_client: &self.clients.draft,
            revision_client: &self.clients.revision,
            audit_clients: &self.clients.audits,
            verification_client: &self.clients.verification,
            revision_continuity_client: &self.clients.revision_continuity,
            expression_clients: &self.clients.expression_tasks,
            repetition_client: self.clients.repetition.as_deref(),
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
            expression_labels,
            proposal_rejections,
        } = Box::pin(narrative.generate(&context, input, request_id, root_session_id, plan, trace))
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
        Ok(GeneratedTurnArtifacts {
            plan,
            writer_model,
            draft: final_result,
            response: final_writer_response,
            expression_labels,
        })
    }

    async fn commit_turn_artifacts(
        &self,
        context: StoryContext,
        input: &str,
        request_id: &str,
        attempt_id: &str,
        trace: AttemptTrace<'_>,
        artifacts: GeneratedTurnArtifacts,
    ) -> Result<(CompletedTurn, Option<String>)> {
        let pending_turn_id = Uuid::now_v7().to_string();
        let turn_sequence = context.next_turn_sequence();
        let prepared =
            crate::components::turns::PreparedTurn::new(&context, artifacts.draft, artifacts.plan)?;
        let completed = turn_storage::commit_turn(
            &self.storage,
            PendingTurn {
                content: prepared,
                expected: context.session.boundary(),
                turn_id: pending_turn_id.clone(),
                request_id: request_id.to_owned(),
                turn_sequence,
                user_input: input.to_owned(),
                usage: trace.into_usage(),
                attempt_id: attempt_id.to_owned(),
                writer_model: artifacts.writer_model,
                writer_response: artifacts.response.without_thought_signatures(),
            },
        )
        .await?;
        if completed.turn_id == pending_turn_id {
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
        let committed = (completed.turn_id == pending_turn_id).then_some(pending_turn_id);
        Ok((completed, committed))
    }

    fn inference_runtimes(&self) -> Vec<&crate::inference::Runtime> {
        self.clients.runtimes()
    }

    pub fn storage(&self) -> &Storage {
        &self.storage
    }

    pub fn debug_config(&self) -> DebugConfigInfo {
        use strum::VariantArray;
        DebugConfigInfo {
            backend_environments: self
                .inference_runtimes()
                .iter()
                .filter_map(|r| r.configuration_summary())
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect(),
            database_path: self.storage.path().to_path_buf(),
            max_revision_rounds: self.workflow.max_revision_rounds,
            writer_binding: (
                self.clients.draft.backend_name().to_string(),
                self.clients.draft.model_name().to_string(),
            ),
            revision_writer_binding: (
                self.clients.revision.backend_name().to_string(),
                self.clients.revision.model_name().to_string(),
            ),
            verification_binding: (
                self.clients.verification.backend_name().to_string(),
                self.clients.verification.model_name().to_string(),
            ),
            revision_continuity_binding: (
                self.clients.revision_continuity.backend_name().to_string(),
                self.clients.revision_continuity.model_name().to_string(),
            ),
            audit_bindings: self
                .clients
                .audits
                .iter()
                .map(|(id, c)| {
                    (
                        id.as_str().into(),
                        c.backend_name().into(),
                        c.model_name().into(),
                    )
                })
                .collect(),
            repetition: (
                self.review.repetition.enabled,
                self.review.repetition.replay_window,
            ),
            repetition_binding: self
                .clients
                .repetition
                .as_ref()
                .map(|c| (c.backend_name().to_string(), c.model_name().to_string())),
            expression_tasks: self
                .review
                .expression_tasks
                .iter()
                .map(|t| {
                    let client = self.clients.expression_tasks.get(&t.id);
                    let backend = client.map_or("-", |c| c.backend_name()).to_string();
                    let model = client.map_or("-", |c| c.model_name()).to_string();
                    (t.id.clone(), t.enabled, backend, model)
                })
                .collect(),
            planner_enabled: self.planner.is_some(),
            planning_tasks: crate::components::planning::PlanningTask::VARIANTS
                .iter()
                .map(|&t| {
                    let enabled = self.planner.as_ref().is_some_and(|p| p.enabled(t));
                    let client = self.clients.planning.get(&t);
                    let backend = client.map_or("-", |c| c.backend_name()).to_string();
                    let model = client.map_or("-", |c| c.model_name()).to_string();
                    (t.configuration_key().to_string(), enabled, backend, model)
                })
                .collect(),
            drama_enabled: self.planner.as_ref().is_some_and(|p| p.drama().is_some()),
            facet_comedy: self.planner.as_ref().and_then(|p| p.drama()).map(|d| {
                let ed = d.event_designer();
                DebugFacetComedyConfig {
                    enabled: ed.facet_comedy.enabled,
                    probability: ed.facet_comedy.probability,
                    eligible_facets: d.facets().iter().filter(|f| f.comedy_eligible).count(),
                    total_facets: d.facets().len(),
                    candidate_count: ed.comedy.candidate_count,
                    comedy_review_enabled: ed.comedy_review_enabled,
                }
            }),
            reactive_comedy: self.planner.as_ref().and_then(|p| p.drama()).map(|d| {
                let rc = &d.event_designer().reactive_comedy;
                DebugReactiveComedyConfig {
                    enabled: rc.enabled,
                    cooldown_turns: rc.cooldown_turns,
                    probability: rc.probability,
                    candidate_count: rc.candidate_count,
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
            reactive_gate_window: self.planner.as_ref().and_then(|p| {
                p.input_windows
                    .get(&crate::components::planning::PlanningTask::ReactiveGate)
                    .copied()
            }),
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugFacetComedyConfig {
    pub enabled: bool,
    pub probability: f64,
    pub eligible_facets: usize,
    pub total_facets: usize,
    pub candidate_count: usize,
    pub comedy_review_enabled: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugReactiveComedyConfig {
    pub enabled: bool,
    pub cooldown_turns: usize,
    pub probability: f64,
    pub candidate_count: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugComedyEscalationConfig {
    pub enabled: bool,
    pub soft_beats: usize,
    pub hard_max_beats: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DebugConfigInfo {
    pub backend_environments: Vec<String>,
    pub database_path: std::path::PathBuf,
    pub max_revision_rounds: usize,
    pub writer_binding: (String, String),
    pub revision_writer_binding: (String, String),
    pub verification_binding: (String, String),
    pub revision_continuity_binding: (String, String),
    pub audit_bindings: Vec<(String, String, String)>,
    pub repetition: (bool, usize),
    pub repetition_binding: Option<(String, String)>,
    pub expression_tasks: Vec<(String, bool, String, String)>,
    pub planner_enabled: bool,
    pub planning_tasks: Vec<(String, bool, String, String)>,
    pub drama_enabled: bool,
    pub facet_comedy: Option<DebugFacetComedyConfig>,
    pub reactive_comedy: Option<DebugReactiveComedyConfig>,
    pub comedy_escalation: Option<DebugComedyEscalationConfig>,
    pub reactive_gate_window: Option<usize>,
}

struct GeneratedTurnArtifacts {
    plan: Option<PlannedWorld>,
    writer_model: String,
    draft: crate::components::writing::TurnDraft,
    response: crate::inference::types::ModelContent,
    expression_labels: Vec<crate::components::expression_tasks::CandidateCache>,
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
        let crate::config::PreparedStartupParts {
            workflow,
            planner,
            writer,
            revision_writer,
            review,
            bindings,
            ..
        } = config.into_parts();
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
            expression_tasks: bindings
                .expression_tasks
                .into_iter()
                .map(|(id, binding)| {
                    Ok((
                        id,
                        Box::new(binding.build_structured(Some(&storage))?)
                            as Box<dyn StructuredClient>,
                    ))
                })
                .collect::<Result<_>>()?,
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
