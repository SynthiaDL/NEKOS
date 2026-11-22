//! Attempt-local stage persistence and model usage accounting.
use crate::Result;
use nekos_contracts::{Usage, persistence::GenerationStage};
use nekos_inference::types::{ModelMetrics, ModelOutput};
use nekos_storage::Storage;

pub(super) struct PrewarmTrace(pub(super) Storage);

impl nekos_inference::PrewarmRecorder for PrewarmTrace {
    fn record<'a>(
        &'a self,
        kind: nekos_inference::PrewarmKind,
        base: &'a nekos_inference::BackendConversation,
        output: &'a ModelOutput<serde_json::Value>,
    ) -> nekos_inference::BackendFuture<'a, ()> {
        Box::pin(async move {
            let metrics = &output.metrics;
            self.0
                .record_completed_prewarm(
                    base.authority.session_id.clone(),
                    base.authority.parent_turn_id.clone(),
                    base.authority.request_id.clone(),
                    GenerationStage {
                        attempt_id: base.invocation_id.clone(),
                        stage_index: 0,
                        stage: match kind {
                            nekos_inference::PrewarmKind::EphemeralBase => "ephemeral_base_sync",
                            nekos_inference::PrewarmKind::History => "history_prewarm",
                        }
                        .into(),
                        backend: base.backend.clone(),
                        model: base.model.clone(),
                        input: output.input.clone(),
                        output: serde_json::to_string(&output.value)?,
                        usage: output.usage.clone(),
                        duration_ms: metrics.duration_ms,
                        request_attempts: metrics.request_attempts,
                        retry_wait_ms: metrics.retry_wait_ms,
                        cli_version: metrics.cli_version.clone(),
                        instructions_bytes: metrics.instructions_bytes,
                        session_reused: metrics.session_reused,
                    },
                )
                .await?;
            Ok(())
        })
    }
}

pub(super) struct AttemptTrace<'a> {
    storage: &'a Storage,
    attempt_id: &'a str,
    request_id: &'a str,
    stage_index: u32,
    usage: Vec<Usage>,
}
impl<'a> AttemptTrace<'a> {
    pub(super) fn new(storage: &'a Storage, attempt_id: &'a str, request_id: &'a str) -> Self {
        Self {
            storage,
            attempt_id,
            request_id,
            stage_index: 0,
            usage: Vec::new(),
        }
    }
    pub(super) fn attempt_id(&self) -> &'a str {
        self.attempt_id
    }
    pub(super) fn request_id(&self) -> &'a str {
        self.request_id
    }
    pub(super) fn into_usage(self) -> Vec<Usage> {
        self.usage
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
        Ok(())
    }

    /// The prewarm attempt owns the model stage. Its adopter owns the committed turn cost.
    pub(super) async fn record_prewarmed_stage<T: serde::Serialize>(
        &mut self,
        stage: &str,
        output: ModelOutput<T>,
    ) -> Result<()> {
        self.persist_stage(
            stage,
            "local",
            "prewarm",
            output.input,
            serde_json::to_string_pretty(&output.value)?,
            Usage::ZERO,
            ModelMetrics::default(),
        )
        .await?;
        self.usage.push(output.usage);
        Ok(())
    }

    /// Diagnostic events have no billable model usage.
    pub(super) async fn record_stage(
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
        let cli_version = metrics.cli_version;
        let instructions_bytes = metrics.instructions_bytes;
        let session_reused = metrics.session_reused;
        self.storage
            .record_stage(GenerationStage {
                attempt_id: attempt_id.to_owned(),
                stage_index: *stage_index,
                stage: stage.to_owned(),
                backend: backend.to_owned(),
                model: model.to_owned(),
                input,
                output,
                usage: usage.clone(),
                duration_ms: metrics.duration_ms,
                request_attempts: metrics.request_attempts,
                retry_wait_ms: metrics.retry_wait_ms,
                cli_version: cli_version.clone(),
                instructions_bytes,
                session_reused,
            })
            .await?;
        tracing::debug!(
            attempt_id = %attempt_id,
            stage_index = *stage_index,
            stage,
            backend,
            model,
            input_tokens = usage.input_tokens,
            cached_input_tokens = usage.cached_input_tokens,
            output_tokens = usage.output_tokens,
            visible_output_tokens = usage.visible_output_tokens,
            reasoning_tokens = usage.reasoning_tokens,
            total_tokens = usage.total_tokens,
            duration_ms = metrics.duration_ms,
            request_attempts = metrics.request_attempts,
            retry_wait_ms = metrics.retry_wait_ms,
            cli_version = cli_version.as_deref(),
            instructions_bytes,
            session_reused,
            "generation stage persisted"
        );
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
            history_count: 0,
            history_digest: String::new(),
            calls: 0,
            seed_chars: 10,
            cold_input_tokens: 0,
            last_input_tokens: 0,
            growth_tokens: 0,
        };
        let mut output = model_output();
        output.input = Some("delta".into());
        super::PrewarmTrace(storage.clone())
            .record(nekos_inference::PrewarmKind::EphemeralBase, &base, &output)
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
        assert_eq!(stages[0].cli_version, output.metrics.cli_version);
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
        for stage in ["writer_draft", "audit_continuity_reality"] {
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
        let usage = trace.into_usage();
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
                "audit_continuity_reality",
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
        assert_eq!(trace.into_usage(), vec![output.usage]);
    }
}
