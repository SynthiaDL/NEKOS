//! Attempt-local stage persistence and model usage accounting.
use crate::Result;
use nekos_contracts::{Usage, persistence::GenerationStage};
use nekos_inference::{
    ContextLimitError, ContextWarning,
    types::{ModelMetrics, ModelOutput},
};
use nekos_storage::Storage;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

/// Exhaustive classification of non-billable local diagnostic stages persisted in `AttemptTrace`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, strum::VariantArray)]
pub enum LocalDiagnosticKind {
    DramaDraw,
    RelationshipDraw,
    ProposalRejections,
    DramaWishSeed,
    RecognitionPrewarmTimeoutRetry,
    ExpressionTaskDecision,
    ContextWarning,
    ContextLimitExceeded,
}

impl LocalDiagnosticKind {
    pub fn parse(stage: &str) -> Option<Self> {
        match stage {
            "drama_draw" => Some(Self::DramaDraw),
            "relationship_draw" => Some(Self::RelationshipDraw),
            "proposal_rejections" => Some(Self::ProposalRejections),
            "drama_wish_seed" => Some(Self::DramaWishSeed),
            "recognition_prewarm_timeout_retry" => Some(Self::RecognitionPrewarmTimeoutRetry),
            "context_warning" => Some(Self::ContextWarning),
            "context_limit_exceeded" => Some(Self::ContextLimitExceeded),
            _ if stage.starts_with("expression_task:") && stage.ends_with(":decision") => {
                Some(Self::ExpressionTaskDecision)
            }
            _ => None,
        }
    }

    pub const fn sample_stage_name(self) -> &'static str {
        match self {
            Self::DramaDraw => "drama_draw",
            Self::RelationshipDraw => "relationship_draw",
            Self::ProposalRejections => "proposal_rejections",
            Self::DramaWishSeed => "drama_wish_seed",
            Self::RecognitionPrewarmTimeoutRetry => "recognition_prewarm_timeout_retry",
            Self::ExpressionTaskDecision => "expression_task:sample:decision",
            Self::ContextWarning => "context_warning",
            Self::ContextLimitExceeded => "context_limit_exceeded",
        }
    }
}

/// Typed stage identifier for local workflow/component diagnostics written via `AttemptTrace`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LocalDiagnosticStage<'a> {
    DramaDraw,
    RelationshipDraw,
    ProposalRejections,
    DramaWishSeed,
    RecognitionPrewarmTimeoutRetry,
    ExpressionTaskDecision(&'a str),
    ContextWarning,
    ContextLimitExceeded,
}

impl LocalDiagnosticStage<'_> {
    fn stage_name(self) -> Cow<'static, str> {
        match self {
            Self::DramaDraw => Cow::Borrowed("drama_draw"),
            Self::RelationshipDraw => Cow::Borrowed("relationship_draw"),
            Self::ProposalRejections => Cow::Borrowed("proposal_rejections"),
            Self::DramaWishSeed => Cow::Borrowed("drama_wish_seed"),
            Self::RecognitionPrewarmTimeoutRetry => {
                Cow::Borrowed("recognition_prewarm_timeout_retry")
            }
            Self::ExpressionTaskDecision(task_id) => {
                Cow::Owned(format!("expression_task:{task_id}:decision"))
            }
            Self::ContextWarning => Cow::Borrowed("context_warning"),
            Self::ContextLimitExceeded => Cow::Borrowed("context_limit_exceeded"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContextWarningNotice {
    pub stage: String,
    pub backend: String,
    pub model: String,
    pub physical_input_tokens: u64,
    pub context_window: u64,
    pub warn_tokens: u64,
    pub error_tokens: u64,
}

impl ContextWarningNotice {
    pub fn utilization_percent(&self) -> f64 {
        nekos_inference::utilization_percent(self.physical_input_tokens, self.context_window)
    }

    fn payload(&self, replayed: bool) -> serde_json::Value {
        let mut value = serde_json::json!(self);
        value["utilization_percent"] = ((self.utilization_percent() * 10.0).round() / 10.0).into();
        value["replayed"] = replayed.into();
        value
    }

    fn from_warning(stage: &str, backend: &str, model: &str, warning: &ContextWarning) -> Self {
        Self {
            stage: stage.to_owned(),
            backend: backend.to_owned(),
            model: model.to_owned(),
            physical_input_tokens: warning.physical_input_tokens,
            context_window: warning.context_window,
            warn_tokens: warning.warn_tokens,
            error_tokens: warning.error_tokens,
        }
    }
}

pub fn find_context_limit_error(error: &crate::Error) -> Option<&ContextLimitError> {
    error.chain().find_map(|cause| {
        cause
            .downcast_ref::<nekos_inference::Error>()
            .and_then(|inf| match inf {
                nekos_inference::Error::ContextLimit(ctx) => Some(ctx.as_ref()),
                _ => None,
            })
    })
}

pub(super) struct PrewarmTrace(pub(super) Storage);

fn limit_payload(stage: &str, ctx: &ContextLimitError) -> serde_json::Value {
    serde_json::json!({
        "stage": stage, "source": ctx.source.as_str(), "backend": ctx.backend, "model": ctx.model,
        "lane": ctx.lane, "physical_input_tokens": ctx.physical_input_tokens,
        "context_window": ctx.context_window, "error_tokens": ctx.error_tokens, "detail": ctx.detail,
        "recorded_attempt": ctx.recorded_attempt,
    })
}

impl nekos_inference::PrewarmRecorder for PrewarmTrace {
    fn record<'a>(
        &'a self,
        kind: nekos_inference::PrewarmKind,
        base: &'a nekos_inference::BackendConversation,
        result: nekos_inference::PrewarmResult<'a>,
    ) -> nekos_inference::BackendFuture<'a, ()> {
        Box::pin(async move {
            let (stage, base_key) = match kind {
                nekos_inference::PrewarmKind::EphemeralBase => {
                    ("ephemeral_base_sync", Some(&base.key))
                }
                nekos_inference::PrewarmKind::History => ("history_prewarm", Some(&base.key)),
            };
            let model_stage = |input, output, usage, metrics| {
                let mut row = generation_stage(
                    &base.invocation_id,
                    0,
                    stage,
                    &base.backend,
                    &base.model,
                    input,
                    output,
                    usage,
                    metrics,
                );
                row.prefix_cache_key = row.prefix_cache_key.or_else(|| base_key.cloned());
                row
            };
            let diagnostic = |index, name: &str, payload: serde_json::Value| {
                generation_stage(
                    &base.invocation_id,
                    index,
                    name,
                    "local",
                    "context_guard",
                    None,
                    payload.to_string(),
                    Usage::ZERO,
                    ModelMetrics::default(),
                )
            };
            let (first, second, failure) = match result {
                Ok(out) => {
                    let model = model_stage(
                        out.input.clone(),
                        serde_json::to_string(&out.value)?,
                        out.usage.clone(),
                        out.metrics.clone(),
                    );
                    let warning = out.metrics.context_warning.as_ref().map(|w| {
                        let notice = ContextWarningNotice::from_warning(
                            stage,
                            &base.backend,
                            &base.model,
                            w,
                        );
                        diagnostic(1, "context_warning", notice.payload(false))
                    });
                    (model, warning, None)
                }
                Err(ctx) => {
                    let diag = diagnostic(
                        u32::from(ctx.stage_record.is_some()),
                        "context_limit_exceeded",
                        limit_payload(stage, ctx),
                    );
                    let (first, second) = match &ctx.stage_record {
                        Some(s) => (
                            model_stage(
                                s.input.clone(),
                                s.output.clone(),
                                s.usage.clone(),
                                s.metrics.clone(),
                            ),
                            Some(diag),
                        ),
                        None => (diag, None),
                    };
                    (first, second, Some(ctx.to_string()))
                }
            };
            self.0
                .record_prewarm(
                    base.authority.session_id.clone(),
                    base.authority.parent_turn_id.clone(),
                    base.authority.request_id.clone(),
                    first,
                    second,
                    failure,
                )
                .await?;
            Ok(())
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn generation_stage(
    attempt: &str,
    index: u32,
    stage: &str,
    backend: &str,
    model: &str,
    input: Option<String>,
    output: String,
    usage: Usage,
    metrics: ModelMetrics,
) -> GenerationStage {
    GenerationStage {
        attempt_id: attempt.into(),
        stage_index: index,
        stage: stage.into(),
        backend: backend.into(),
        model: model.into(),
        input,
        output,
        usage,
        duration_ms: metrics.duration_ms,
        request_attempts: metrics.request_attempts,
        retry_wait_ms: metrics.retry_wait_ms,
        cli_version: metrics.cli_version,
        instructions_bytes: metrics.instructions_bytes,
        session_reused: metrics.session_reused,
        cache_strategy: metrics.cache_strategy,
        prefix_cache_key: metrics.prefix_cache_key,
        compacted: metrics.compacted,
        physical_input_tokens: metrics.physical_input_tokens,
        context_window: metrics.context_window,
    }
}

pub(super) struct AttemptTrace<'a> {
    storage: &'a Storage,
    attempt_id: &'a str,
    request_id: &'a str,
    stage_index: u32,
    usage: Vec<Usage>,
    context_warnings: Vec<ContextWarningNotice>,
}
impl<'a> AttemptTrace<'a> {
    pub(super) fn new(storage: &'a Storage, attempt_id: &'a str, request_id: &'a str) -> Self {
        Self {
            storage,
            attempt_id,
            request_id,
            stage_index: 0,
            usage: Vec::new(),
            context_warnings: Vec::new(),
        }
    }
    pub(super) fn attempt_id(&self) -> &'a str {
        self.attempt_id
    }
    pub(super) fn request_id(&self) -> &'a str {
        self.request_id
    }
    pub(super) fn into_parts(self) -> (Vec<Usage>, Vec<ContextWarningNotice>) {
        (self.usage, self.context_warnings)
    }
    pub(super) async fn record_model_stage<T: serde::Serialize, M>(
        &mut self,
        stage: &str,
        backend: &str,
        model: &str,
        output: &ModelOutput<T, M>,
    ) -> Result<()> {
        self.persist_stage(
            stage,
            backend,
            model,
            output.input.clone(),
            serde_json::to_string_pretty(&output.value)?,
            output.usage.clone(),
            output.metrics.clone(),
        )
        .await?;
        self.usage.push(output.usage.clone());
        if let Some(warning) = &output.metrics.context_warning {
            let notice = ContextWarningNotice::from_warning(stage, backend, model, warning);
            self.record_context_warning_notice(notice, false).await?;
        }
        Ok(())
    }

    /// The prewarm attempt owns the model stage. Its adopter owns the committed turn cost.
    pub(super) async fn record_prewarmed_stage<T: serde::Serialize>(
        &mut self,
        stage: &str,
        backend: &str,
        model: &str,
        output: ModelOutput<T>,
    ) -> Result<()> {
        let context_warning = output.metrics.context_warning.clone();
        self.persist_stage(
            stage,
            "local",
            "prewarm",
            output.input,
            serde_json::to_string_pretty(&output.value)?,
            Usage::ZERO,
            ModelMetrics {
                physical_input_tokens: output.metrics.physical_input_tokens,
                context_window: output.metrics.context_window,
                ..ModelMetrics::default()
            },
        )
        .await?;
        self.usage.push(output.usage);
        if let Some(warning) = &context_warning {
            let notice = ContextWarningNotice::from_warning(stage, backend, model, warning);
            self.record_context_warning_notice(notice, true).await?;
        }
        Ok(())
    }

    async fn record_context_warning_notice(
        &mut self,
        notice: ContextWarningNotice,
        replayed: bool,
    ) -> Result<()> {
        let payload = notice.payload(replayed).to_string();
        self.context_warnings.push(notice);
        self.record_local_stage(LocalDiagnosticStage::ContextWarning, "context_guard", payload)
            .await
    }

    pub(super) async fn review_result<T>(
        &mut self,
        stage: &str,
        client: &impl nekos_inference::types::StructuredClient,
        previous: &[ModelOutput<serde_json::Value>],
        result: Result<T>,
    ) -> Result<T> {
        for (index, output) in previous.iter().enumerate() {
            self.record_model_stage(
                &format!("{stage}_invalid_{}", index + 1),
                client.backend_name(),
                client.model_name(),
                output,
            )
            .await?;
        }
        self.capture(stage, result).await
    }

    /// Account every completed branch before choosing which failure to propagate.
    pub(super) async fn capture<T>(&mut self, stage: &str, result: Result<T>) -> Result<T> {
        let Err(mut error) = result else {
            return result;
        };
        self.record_context_limit_error(stage, &error).await?;
        if let Some(nekos_inference::Error::ContextLimit(ctx)) =
            error.downcast_mut::<nekos_inference::Error>()
        {
            ctx.stage_record = None;
            ctx.recorded_attempt = Some(self.attempt_id.to_owned());
        }
        Err(error)
    }

    pub(super) async fn record_context_limit_error(
        &mut self,
        stage: &str,
        error: &crate::Error,
    ) -> Result<()> {
        let Some(ctx) = find_context_limit_error(error) else {
            return Ok(());
        };
        let recorded = ctx.recorded_attempt.as_deref();
        if recorded == Some(self.attempt_id) {
            return Ok(());
        }
        if recorded.is_none()
            && let Some(s) = &ctx.stage_record
        {
            self.persist_stage(
                stage,
                &ctx.backend,
                &ctx.model,
                s.input.clone(),
                s.output.clone(),
                s.usage.clone(),
                s.metrics.clone(),
            )
            .await?;
            self.usage.push(s.usage.clone());
        }
        let payload = limit_payload(stage, ctx).to_string();
        self.record_local_stage(
            LocalDiagnosticStage::ContextLimitExceeded,
            "context_guard",
            payload,
        )
        .await
    }

    /// Persist a typed local diagnostic stage guaranteed to have a `:debug attempt` renderer.
    pub(super) async fn record_local_stage(
        &mut self,
        stage: LocalDiagnosticStage<'_>,
        source: &str,
        output: impl Into<String>,
    ) -> Result<()> {
        let name = stage.stage_name();
        self.record_stage(&name, "local", source, output, ModelMetrics::default())
            .await
    }

    /// Persist a local protocol-validation failure stage for a named model request.
    pub(super) async fn record_validation_stage(
        &mut self,
        stage: &str,
        error: impl Into<String>,
    ) -> Result<()> {
        self.record_stage(stage, "local", "validator", error, ModelMetrics::default())
            .await
    }

    /// Persist a failed model-stage error record without billable usage.
    pub(super) async fn record_error_stage(
        &mut self,
        stage: &str,
        backend: &str,
        model: &str,
        error: impl Into<String>,
    ) -> Result<()> {
        self.record_stage(stage, backend, model, error, ModelMetrics::default())
            .await
    }

    /// Diagnostic events have no billable model usage.
    async fn record_stage(
        &mut self,
        stage: &str,
        backend: &str,
        model: &str,
        output: impl Into<String>,
        metrics: ModelMetrics,
    ) -> Result<()> {
        self.persist_stage(
            stage,
            backend,
            model,
            None,
            output.into(),
            Usage::ZERO,
            metrics,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn persist_stage(
        &mut self,
        stage: &str,
        backend: &str,
        model: &str,
        input: Option<String>,
        output: String,
        usage: Usage,
        metrics: ModelMetrics,
    ) -> Result<()> {
        let attempt_id = self.attempt_id;
        let stage_index = &mut self.stage_index;
        let row = generation_stage(
            attempt_id,
            *stage_index,
            stage,
            backend,
            model,
            input,
            output,
            usage,
            metrics,
        );
        tracing::debug!(attempt_id, stage_index = *stage_index, stage, backend, model, usage = ?row.usage, duration_ms = row.duration_ms,
            request_attempts = row.request_attempts, retry_wait_ms = row.retry_wait_ms,
            cli_version = row.cli_version.as_deref(), instructions_bytes = row.instructions_bytes, session_reused = row.session_reused,
            cache_strategy = row.cache_strategy.map(nekos_contracts::backend::CacheStrategyKind::as_str),
            prefix_cache_key = row.prefix_cache_key.as_deref(), compacted = row.compacted,
            physical_input_tokens = row.physical_input_tokens, context_window = row.context_window, "recording generation stage");
        self.storage.record_stage(row).await?;
        *stage_index += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::AttemptTrace;
    use crate::components::sessions;

    use nekos_contracts::{Usage, persistence::CheckedGenerationAttempt};
    use nekos_inference::types::{ModelMetrics, ModelOutput};
    use nekos_storage::Storage;

    async fn start_attempt(storage: &Storage, id: &str) {
        let session = sessions::create_session(storage, "2026-09-03T12:00:00+09:00", "嘉祥")
            .await
            .unwrap();
        storage
            .start_attempt(CheckedGenerationAttempt::running(
                id.into(),
                session.id,
                "request".into(),
                None,
                nekos_contracts::persistence::AttemptKind::Turn,
            ))
            .await
            .unwrap();
    }

    fn model_output() -> ModelOutput<serde_json::Value> {
        ModelOutput {
            value: serde_json::json!({"accepted":true}),
            usage: Usage {
                input_tokens: 10,
                output_tokens: 5,
                total_tokens: 15,
                ..Usage::ZERO
            },
            metrics: ModelMetrics {
                duration_ms: 25,
                request_attempts: 2,
                retry_wait_ms: 3,
                cli_version: Some("2.1.303".into()),
                instructions_bytes: Some(512),
                session_reused: Some(true),
                cache_strategy: Some(nekos_contracts::backend::CacheStrategyKind::SingleSessionOnly),
                prefix_cache_key: None,
                compacted: Some(false),
                physical_input_tokens: Some(10),
                context_window: Some(450_000),
                context_warning: None,
            },
            input: None,
            context: (),
        }
    }

    #[tokio::test]
    async fn base_sync_usage_is_recorded_in_a_completed_read_only_attempt() {
        use nekos_inference::{Authority, BackendConversation, ConversationState, PrewarmRecorder};

        let storage = Storage::open_in_memory().await.unwrap();
        let session = sessions::create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
            .await
            .unwrap();
        let base = BackendConversation {
            owner_id: "runtime".into(),
            key: "base-key".into(),
            backend: "codex-app-server".into(),
            model: "fixture".into(),
            authority: Authority {
                session_id: session.id.clone(),
                lane: "base".into(),
                context_revision: 0,
                parent_turn_id: None,
                attempt_id: None,
                request_id: "request".into(),
                committed_turn_ids: vec![],
            },
            invocation_id: "sync".into(),
            fingerprint: "fp".into(),
            backend_identity: "id".into(),
            handle: None,
            state: ConversationState::InFlight,
            anchor_entry_id: None,
            synced_entry_ids: vec![],
            history_count: 0,
            history_digest: String::new(),
            calls: 0,
            compaction_generation: 0,
            last_input_tokens: None,
            last_used_at: None,
        };
        let mut output = model_output();
        output.metrics.cache_strategy =
            Some(nekos_contracts::backend::CacheStrategyKind::ExplicitCrossSession);
        output.input = Some("delta".into());
        super::PrewarmTrace(storage.clone())
            .record(
                nekos_inference::PrewarmKind::EphemeralBase,
                &base,
                Ok(&output),
            )
            .await
            .unwrap();
        let attempt = storage.get_attempt("sync").await.unwrap().unwrap();
        assert_eq!(
            attempt.kind,
            nekos_contracts::persistence::AttemptKind::Prewarm
        );
        assert_eq!(
            attempt.status,
            nekos_contracts::persistence::AttemptStatus::Completed
        );
        assert_eq!(attempt.request_id, "request");
        let stages = storage.stages("sync").await.unwrap();
        assert_eq!(stages.len(), 1);
        assert_eq!(stages[0].usage, output.usage);
        assert_eq!(stages[0].input, output.input);
        assert_eq!(
            stages[0].cache_strategy,
            Some(nekos_contracts::backend::CacheStrategyKind::ExplicitCrossSession)
        );
        assert_eq!(stages[0].prefix_cache_key.as_ref(), Some(&base.key));
        assert_eq!(stages[0].compacted, Some(false));
        assert_eq!(stages[0].cli_version, output.metrics.cli_version);

        let mut base = base;
        base.invocation_id = "warning".into();
        output.metrics.context_warning = Some(Box::new(nekos_inference::ContextWarning {
            physical_input_tokens: 85,
            context_window: 100,
            warn_tokens: 80,
            error_tokens: 90,
        }));
        let recorder = super::PrewarmTrace(storage.clone());
        recorder
            .record(nekos_inference::PrewarmKind::History, &base, Ok(&output))
            .await
            .unwrap();
        let stages = storage.stages("warning").await.unwrap();
        assert_eq!(stages[0].prefix_cache_key.as_deref(), Some("base-key"));
        assert_eq!(stages[1].stage, "context_warning");
        assert_eq!(stages[1].usage, Usage::ZERO);
        base.invocation_id = "blocked".into();
        let error = nekos_inference::ContextLimitError::provider_reported(
            "fixture",
            "model",
            None,
            "maximum context length",
        );
        recorder
            .record(
                nekos_inference::PrewarmKind::EphemeralBase,
                &base,
                Err(&error),
            )
            .await
            .unwrap();
        assert_eq!(
            storage
                .get_attempt("blocked")
                .await
                .unwrap()
                .unwrap()
                .status
                .as_str(),
            "failed"
        );
        let stages = storage.stages("blocked").await.unwrap();
        assert_eq!(stages.len(), 1);
        assert_eq!(stages[0].stage, "context_limit_exceeded");
        assert_eq!(stages[0].usage, Usage::ZERO);
    }

    #[tokio::test]
    async fn stages_are_ordered_and_model_usage_is_accounted_once() {
        let directory = tempfile::tempdir().unwrap();
        let storage = Storage::open(directory.path().join("trace.sqlite3"))
            .await
            .unwrap();
        start_attempt(&storage, "attempt").await;
        let mut trace = AttemptTrace::new(&storage, "attempt", "request");
        trace
            .record_stage(
                "cache_inline",
                "local",
                "cache",
                "inline",
                ModelMetrics::default(),
            )
            .await
            .unwrap();
        let output = model_output();
        // Identical values from distinct model calls must each count once.
        for stage in ["writer_draft", "audit_continuity_provenance"] {
            trace
                .record_model_stage(stage, "fixture", "model", &output)
                .await
                .unwrap();
        }
        let replay = ModelOutput {
            usage: Usage::ZERO,
            metrics: ModelMetrics::default(),
            ..model_output()
        };
        trace
            .record_model_stage("drama_comedy_replay", "local", "prepared_cache", &replay)
            .await
            .unwrap();
        let (usage, _) = trace.into_parts();
        assert_eq!(
            usage,
            vec![output.usage.clone(), output.usage.clone(), Usage::ZERO]
        );
        assert_eq!(usage.iter().sum::<Usage>().total_tokens, 30);
        let stages = storage.stages("attempt").await.unwrap();
        assert_eq!(
            stages.iter().map(|s| s.stage.as_str()).collect::<Vec<_>>(),
            [
                "cache_inline",
                "writer_draft",
                "audit_continuity_provenance",
                "drama_comedy_replay"
            ]
        );
        assert_eq!(
            stages.iter().map(|s| s.stage_index).collect::<Vec<_>>(),
            [0, 1, 2, 3]
        );
        assert_eq!(
            stages.iter().map(|s| &s.usage).sum::<Usage>().total_tokens,
            30
        );
        assert_eq!(
            stages[1].output,
            serde_json::to_string_pretty(&output.value).unwrap()
        );
        assert_eq!(
            (
                stages[1].duration_ms,
                stages[1].request_attempts,
                stages[1].retry_wait_ms,
                stages[1].cli_version.as_deref(),
                stages[1].instructions_bytes,
                stages[1].session_reused,
            ),
            (25, 2, 3, Some("2.1.303"), Some(512), Some(true))
        );
    }

    #[tokio::test]
    async fn persistence_failure_propagates_without_advancing_trace() {
        let directory = tempfile::tempdir().unwrap();
        let storage = Storage::open(directory.path().join("trace.sqlite3"))
            .await
            .unwrap();
        let mut trace = AttemptTrace::new(&storage, "not-created-yet", "request");
        let output = model_output();
        // A missing attempt violates the real database foreign-key constraint.
        assert!(
            trace
                .record_model_stage("writer_draft", "fixture", "model", &output)
                .await
                .is_err()
        );
        assert_eq!(trace.stage_index, 0);
        assert!(trace.usage.is_empty());
        assert!(storage.stages("not-created-yet").await.unwrap().is_empty());
        start_attempt(&storage, "not-created-yet").await;
        trace
            .record_model_stage("writer_draft", "fixture", "model", &output)
            .await
            .unwrap();
        let stages = storage.stages("not-created-yet").await.unwrap();
        assert_eq!(stages.len(), 1);
        assert_eq!(stages[0].stage_index, 0);
        assert_eq!(trace.into_parts().0, vec![output.usage]);
    }

    #[tokio::test]
    async fn context_warning_is_persisted_and_collected_for_model_and_prewarmed_stages() {
        use nekos_inference::ContextWarning;

        let storage = Storage::open_in_memory().await.unwrap();
        start_attempt(&storage, "warn-attempt").await;
        let mut trace = AttemptTrace::new(&storage, "warn-attempt", "request");
        let warning = ContextWarning {
            physical_input_tokens: 370_000,
            context_window: 450_000,
            warn_tokens: 360_000,
            error_tokens: 405_000,
        };

        let mut live_output = model_output();
        live_output.metrics.physical_input_tokens = Some(370_000);
        live_output.metrics.context_window = Some(450_000);
        live_output.metrics.context_warning = Some(Box::new(warning.clone()));
        trace
            .record_model_stage(
                "writer_draft",
                "antigravity",
                "gemini-4-argon-low",
                &live_output,
            )
            .await
            .unwrap();

        let mut prewarmed = model_output();
        prewarmed.metrics.physical_input_tokens = Some(380_000);
        prewarmed.metrics.context_window = Some(450_000);
        prewarmed.metrics.context_warning = Some(Box::new(ContextWarning {
            physical_input_tokens: 380_000,
            ..warning
        }));
        trace
            .record_prewarmed_stage(
                "planning_persona",
                "codex-app-server",
                "gpt-6.1-sol",
                prewarmed,
            )
            .await
            .unwrap();

        let (usage, warnings) = trace.into_parts();
        assert_eq!(usage.len(), 2);
        assert_eq!(warnings.len(), 2);
        assert_eq!(warnings[0].stage, "writer_draft");
        assert_eq!(warnings[0].physical_input_tokens, 370_000);
        assert_eq!(warnings[1].stage, "planning_persona");
        assert_eq!(warnings[1].backend, "codex-app-server");
        assert_eq!(warnings[1].physical_input_tokens, 380_000);

        let stages = storage.stages("warn-attempt").await.unwrap();
        assert_eq!(
            stages.iter().map(|s| s.stage.as_str()).collect::<Vec<_>>(),
            [
                "writer_draft",
                "context_warning",
                "planning_persona",
                "context_warning",
            ]
        );
        assert_eq!(stages[0].physical_input_tokens, Some(370_000));
        assert_eq!(stages[0].context_window, Some(450_000));
        assert_eq!(stages[2].physical_input_tokens, Some(380_000));
        assert_eq!(stages[2].context_window, Some(450_000));
        let warn_payload: serde_json::Value = serde_json::from_str(&stages[1].output).unwrap();
        assert_eq!(warn_payload["stage"], "writer_draft");
        assert_eq!(warn_payload["physical_input_tokens"], 370_000);
    }

    #[tokio::test]
    async fn context_limit_error_persists_rejected_billable_stage_and_diagnostic() {
        use nekos_inference::{
            ContextLimitError, ContextLimitPolicy, Error as InferenceError, RejectedStageUsage,
        };

        let storage = Storage::open_in_memory().await.unwrap();
        start_attempt(&storage, "limit-attempt").await;
        let mut trace = AttemptTrace::new(&storage, "limit-attempt", "request");
        let policy = ContextLimitPolicy::new(450_000, 0.80, 0.90).unwrap();
        let rejected_usage = Usage {
            input_tokens: 410_000,
            cached_input_tokens: 300_000,
            output_tokens: 120,
            total_tokens: 410_120,
            ..Usage::ZERO
        };
        let err = crate::Error::new(InferenceError::ContextLimit(Box::new(
            ContextLimitError::policy_threshold(
                "codex-app-server",
                "gpt-6.1-sol",
                Some("writer_draft".into()),
                410_000,
                policy,
                Some(RejectedStageUsage {
                    input: Some("dynamic-input".into()),
                    output: "{\"narrative\":\"draft\"}".into(),
                    usage: rejected_usage.clone(),
                    metrics: ModelMetrics {
                        duration_ms: 88,
                        request_attempts: 1,
                        retry_wait_ms: 0,
                        cli_version: Some("0.171.0".into()),
                        instructions_bytes: Some(1024),
                        session_reused: Some(true),
                        cache_strategy: Some(
                            nekos_contracts::backend::CacheStrategyKind::ExplicitCrossSession,
                        ),
                        prefix_cache_key: None,
                        compacted: Some(false),
                        physical_input_tokens: Some(410_000),
                        context_window: Some(450_000),
                        context_warning: None,
                    },
                }),
            ),
        )));

        trace
            .record_context_limit_error("writer_draft", &err)
            .await
            .unwrap();
        let (usage, warnings) = trace.into_parts();
        assert!(warnings.is_empty());
        assert_eq!(usage, vec![rejected_usage.clone()]);

        let stages = storage.stages("limit-attempt").await.unwrap();
        assert_eq!(
            stages.iter().map(|s| s.stage.as_str()).collect::<Vec<_>>(),
            ["writer_draft", "context_limit_exceeded"]
        );
        assert_eq!(stages[0].usage, rejected_usage);
        assert_eq!(stages[0].physical_input_tokens, Some(410_000));
        assert_eq!(stages[0].context_window, Some(450_000));
        assert_eq!(stages[0].input.as_deref(), Some("dynamic-input"));
        let diag: serde_json::Value = serde_json::from_str(&stages[1].output).unwrap();
        assert_eq!(diag["source"], "policy_threshold");
        assert_eq!(diag["physical_input_tokens"], 410_000);
        assert_eq!(diag["error_tokens"], 405_000);
    }
}
