use crate::support::TurnFixture;
use nekos::Result;
use nekos::components::review::config::AuditConfig;
use nekos::components::review::config::ReviewConfig;
use nekos::components::review::types::{AuditResult, AuditResultData, VerificationResult};
use nekos::components::scenes::SceneFile;
use nekos::components::writing::TurnDraft;
use nekos::components::writing::config::WritingConfig;
use nekos_contracts::Usage;
use nekos_inference::Error as InferenceError;
use nekos_inference::types::CacheFuture;
use nekos_inference::types::ModelContent;
use nekos_inference::types::ModelMetrics;
use nekos_inference::types::ModelOutput;
use nekos_inference::types::{NativeOutput, StructuredClient, StructuredRequest};
use nekos_storage::Storage;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use tokio::sync::Barrier;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriterCacheMode {
    Explicit,
    Inline,
}

#[derive(Clone)]
pub(crate) struct FakeWriter {
    pub(crate) drafts: Arc<Mutex<VecDeque<Result<TurnDraft>>>>,
    pub(crate) writes: Arc<Mutex<Vec<String>>>,
    pub(crate) histories: Arc<Mutex<Vec<Vec<ModelContent>>>>,
    pub(crate) cache_mode: WriterCacheMode,
    pub(crate) warning: Option<nekos_inference::ContextWarning>,
    pub(crate) ready: Option<Arc<Barrier>>,
}

impl FakeWriter {
    pub(crate) fn new(drafts: Vec<Result<TurnDraft>>) -> Self {
        Self {
            drafts: Arc::new(Mutex::new(drafts.into())),
            writes: Arc::new(Mutex::new(Vec::new())),
            histories: Arc::new(Mutex::new(Vec::new())),
            cache_mode: WriterCacheMode::Explicit,
            warning: None,
            ready: None,
        }
    }

    pub(crate) fn successful(count: usize) -> Self {
        Self::new(
            (0..count)
                .map(|_| Ok(draft("巧克力：主人，欢迎回来！")))
                .collect(),
        )
    }

    pub(crate) fn concurrent(ready: Arc<Barrier>) -> Self {
        let mut writer = Self::successful(1);
        writer.ready = Some(ready);
        writer
    }

    pub(crate) fn inline(mut self) -> Self {
        self.cache_mode = WriterCacheMode::Inline;
        self
    }
}

impl StructuredClient for FakeWriter {
    fn model_name(&self) -> &'static str {
        "fake-writer"
    }

    fn backend_name(&self) -> &'static str {
        if self.cache_mode == WriterCacheMode::Inline {
            "claude-code"
        } else {
            "antigravity"
        }
    }

    fn complete(
        &self,
        request: StructuredRequest,
    ) -> CacheFuture<'_, ModelOutput<serde_json::Value>> {
        Box::pin(async move { Ok(self.complete_native(request).await?.into_completion()) })
    }
    fn complete_native(
        &self,
        request: StructuredRequest,
    ) -> CacheFuture<'_, NativeOutput<serde_json::Value>> {
        let context = request.logical_context.as_ref().unwrap();
        let drafts = self.drafts.clone();
        let writes = self.writes.clone();
        let histories = self.histories.clone();
        let ready = self.ready.clone();
        let input = context.input.text().into_owned();
        let history = context.messages().into_iter().cloned().collect();
        Box::pin(async move {
            writes.lock().unwrap().push(input);
            histories.lock().unwrap().push(history);
            if let Some(ready) = ready {
                ready.wait().await;
            }
            drafts
                .lock()
                .unwrap()
                .pop_front()
                .expect("missing fake writer result")
                .map_err(inference_failure)
                .map(|draft| {
                    let response = ModelContent {
                        role: "model".into(),
                        parts: vec![serde_json::json!({
                            "text": serde_json::to_string(&draft).unwrap(),
                            "thoughtSignature": format!("signature:{}", draft.narrative)
                        })],
                    };
                    let value = serde_json::json!({"narrative":draft.narrative});
                    let mut output = output(value);
                    if let Some(warning) = &self.warning {
                        output.metrics.physical_input_tokens = Some(warning.physical_input_tokens);
                        output.metrics.context_window = Some(warning.context_window);
                        output.metrics.context_warning = Some(Box::new(warning.clone()));
                    }
                    output.context = Some(response);
                    output
                })
        })
    }
}

#[derive(Clone)]
pub(crate) struct FakeReviewClient {
    pub(crate) audits: Arc<Mutex<VecDeque<Result<AuditResult>>>>,
    pub(crate) verification: Arc<Mutex<VecDeque<Result<VerificationResult>>>>,
}

impl FakeReviewClient {
    pub(crate) fn passing(turns: usize) -> Self {
        Self {
            audits: Arc::new(Mutex::new(
                (0..turns * 6)
                    .map(|_| {
                        Ok(AuditResult::new(AuditResultData {
                            proposal_rejections: Vec::new(),
                            requires_revision: false,
                            review: "通过。".into(),
                            elapsed_minutes: Some(1),
                        }))
                    })
                    .collect(),
            )),
            verification: Arc::new(Mutex::new(VecDeque::new())),
        }
    }
}

impl StructuredClient for FakeReviewClient {
    fn model_name(&self) -> &'static str {
        "fake-review"
    }
    fn backend_name(&self) -> &'static str {
        "codex-app-server"
    }
    fn complete(
        &self,
        request: StructuredRequest,
    ) -> CacheFuture<'_, ModelOutput<serde_json::Value>> {
        Box::pin(async move {
            let value = if request.name == "verification" {
                serde_json::to_value(
                    self.verification
                        .lock()
                        .unwrap()
                        .pop_front()
                        .expect("missing fake verification")
                        .map_err(inference_failure)?,
                )?
            } else {
                serde_json::to_value(
                    self.audits
                        .lock()
                        .unwrap()
                        .pop_front()
                        .expect("missing fake audit")
                        .map_err(inference_failure)?,
                )?
            };
            Ok(output(review_wire(&request, value)))
        })
    }
}

/// Preserve typed transport failures while adapting legacy queued fixture failures.
pub(crate) fn inference_failure(error: nekos::Error) -> InferenceError {
    match error.downcast::<InferenceError>() {
        Ok(error) => error,
        Err(error) => InferenceError::InvalidModelOutput(error.to_string()),
    }
}

/// Match the requested audit/verification wire contract:
/// only continuity owns `elapsed_minutes`, and verification shares `AuditWire` (`requires_revision = !passed`).
pub(crate) fn review_wire(
    request: &StructuredRequest,
    mut value: serde_json::Value,
) -> serde_json::Value {
    let props = &request.schema["properties"];
    let obj = value.as_object_mut().unwrap();
    if props.get("elapsed_minutes").is_none() {
        obj.remove("elapsed_minutes");
    }
    if props.get("requires_revision").is_some()
        && let Some(passed) = obj.remove("passed").and_then(|v| v.as_bool())
    {
        obj.insert("requires_revision".into(), serde_json::Value::Bool(!passed));
    }
    value
}

pub(crate) fn isolated_turn_prompts() -> TurnFixture {
    isolated_turn_prompts_with_audit_count(4)
}

/// Explicit baseline: no planning, repetition, expression tasks or post-turn options.
pub(crate) fn isolated_turn_prompts_with_audit_count(count: usize) -> TurnFixture {
    use nekos::components::{
        context::HistoryPolicy,
        options::config::{OptionsConfig, OptionsConfigData},
        review::config::ReviewPrompts,
        writing::config::{RevisionPrompts, WritingConfigData, WritingStagePrompts},
    };
    let writer = |stage_prompts| {
        WritingConfig::new(WritingConfigData {
            instructions: "writer style".into(),
            history: HistoryPolicy::full(),
            turn_reminder: None,
            world_boundary: "FIXTURE_WORLD".into(),
            stage_prompts,
        })
    };
    TurnFixture {
        catalog: crate::common::catalog_fixture::catalog(),
        workflow: nekos::orchestrator::config::WorkflowConfig::new(
            nekos::orchestrator::config::WorkflowConfigData {
                max_revision_rounds: 3,
            },
        ),
        drama_designer: None,
        planner: None,
        writer: writer(WritingStagePrompts::Draft {
            task: "FIXTURE_DRAFT_TASK".into(),
        }),
        revision_writer: writer(WritingStagePrompts::Revision(RevisionPrompts {
            section_intro: "FIXTURE_REVISION".into(),
            continuation_intro: "FIXTURE_CONTINUATION".into(),
            rules: "FIXTURE_RULES".into(),
        })),
        options: OptionsConfig::new(OptionsConfigData {
            enabled: false,
            option_count: 3,
            history: HistoryPolicy::full(),
            protocol_repair_attempts: 1,
            instructions: "FIXTURE_OPTIONS {{PLAYER_CHARACTER}} count={{OPTION_COUNT}}".into(),
        }),
        review: ReviewConfig::new(nekos::components::review::config::ReviewConfigData {
            prompts: ReviewPrompts {
                world_header_note: "FIXTURE_REVIEW_WORLD".into(),
                continuity_timing_note: "FIXTURE_TIMING".into(),
                proposal_feedback_note: "FIXTURE_FEEDBACK".into(),
                verification_followup_intro: "FIXTURE_FOLLOWUP".into(),
                no_hard_requirements: "FIXTURE_NO_REQUIREMENTS".into(),
                findings_intro: "FIXTURE_FINDINGS".into(),
                soft_adjustments_intro: "FIXTURE_SOFT_ADJUSTMENTS".into(),
                writer_rejection_requirements_intro: "FIXTURE_WRITER_REJECTIONS".into(),
                rejection_requirements_intro: "FIXTURE_REJECTIONS".into(),
            },
            repetition: nekos::components::review::repetition::RepetitionConfig {
                enabled: false,
                actors: vec!["巧克力".into(), "香草".into()],
                history: HistoryPolicy::compact(50_000, 16).unwrap(),
                instructions: "repetition instructions".into(),
                finding_intro: "FIXTURE_REPETITION_FINDING".into(),
                revision_guidance: "## 重复修正的局部授权\n局部重复修正说明。".into(),
                recent_window: 8,
                focus_window: 4,
                replay_window: 16,
            },
            expression_tasks: vec![],
            audits: (0..count)
                .map(|index| AuditConfig {
                    instructions: "critic".into(),
                    task_instructions: String::new(),
                    id: nekos::components::review::AuditId::new(format!("audit_{index}")).unwrap(),
                    task: if index == 0 {
                        nekos::components::review::client::AuditTask::Continuity
                    } else {
                        nekos::components::review::client::AuditTask::General
                    },
                    history: if index == 0 {
                        HistoryPolicy::full()
                    } else {
                        HistoryPolicy::compact(50_000, 5).unwrap()
                    },
                    world: nekos::components::review::config::AuditWorldMode::Review,
                    prefix_scope: nekos::components::context::PrefixScope::Private,
                })
                .collect(),
            verification: nekos::components::review::config::VerificationConfig {
                instructions: "critic".into(),
                task_instructions: String::new(),
                history: HistoryPolicy::full(),
                prefix_scope: nekos::components::context::PrefixScope::Private,
            },
            revision_continuity: nekos::components::review::config::SingleReviewConfig {
                instructions: "critic".into(),
                task_instructions: String::new(),
                history: HistoryPolicy::full(),
                prefix_scope: nekos::components::context::PrefixScope::Private,
            },
        }),
    }
}

pub(crate) fn draft(narrative: &str) -> TurnDraft {
    TurnDraft::new(0, narrative.into())
}

pub(crate) fn output<T, C: Default>(value: T) -> ModelOutput<T, C> {
    ModelOutput {
        value,
        metrics: ModelMetrics {
            duration_ms: 7,
            request_attempts: 1,
            retry_wait_ms: 0,
            ..ModelMetrics::default()
        },
        usage: Usage {
            input_tokens: 10,
            cached_input_tokens: 5,
            cache_write_input_tokens: 0,
            output_tokens: 5,
            visible_output_tokens: 4,
            reasoning_tokens: 1,
            total_tokens: 15,
        },
        input: None,
        context: C::default(),
    }
}

pub(crate) async fn database() -> (tempfile::TempDir, Storage) {
    let directory = tempfile::tempdir().unwrap();
    let storage = Storage::open(directory.path().join("world.sqlite3"))
        .await
        .unwrap();
    (directory, storage)
}

pub(crate) fn bakery_scene() -> SceneFile {
    SceneFile::new(
        2,
        "bakery-noon".into(),
        "Bakery Noon".into(),
        "2026-09-03T12:00:00+09:00".into(),
        "### 时间：2026-09-03T12:00:00+09:00\n\n世界：嘉祥回到店里。".into(),
    )
    .check()
    .unwrap()
}

pub(crate) fn rejected_context(input: &str, tokens: u64) -> InferenceError {
    let mut output: ModelOutput<serde_json::Value> = output(serde_json::json!({}));
    output.usage.input_tokens = tokens;
    output.usage.total_tokens = tokens + output.usage.output_tokens;
    output.metrics.physical_input_tokens = Some(tokens);
    output.metrics.context_window = Some(100);
    InferenceError::ContextLimit(Box::new(
        nekos_inference::ContextLimitError::policy_threshold(
            "fixture",
            "review",
            None,
            tokens,
            nekos_inference::ContextLimitPolicy::new(100, 0.8, 0.9).unwrap(),
            Some(nekos_inference::RejectedStageUsage {
                input: Some(input.into()),
                output: "{}".into(),
                usage: output.usage,
                metrics: output.metrics,
            }),
        ),
    ))
}
