use crate::common::StartupFixture;
use nekos::Result;
use nekos::components::review::config::AuditConfig;
use nekos::components::review::config::ReviewConfig;
use nekos::components::review::types::AuditResult;
use nekos::components::review::types::VerificationResult;
use nekos::components::scenes::SceneFile;
use nekos::components::writing::TurnDraft;
use nekos::components::writing::config::WritingConfig;
use nekos::contracts::Usage;
use nekos::inference::Error as InferenceError;
use nekos::inference::types::CacheFuture;
use nekos::inference::types::CacheOutput;
use nekos::inference::types::ExplicitCache;
use nekos::inference::types::ModelContent;
use nekos::inference::types::ModelMetrics;
use nekos::inference::types::ModelOutput;
use nekos::inference::types::{NativeOutput, StructuredClient, StructuredRequest};
use nekos::storage::Storage;
use std::{
    collections::VecDeque,
    future::Future,
    sync::{Arc, Mutex},
};
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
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
    pub(crate) cache_creations: Arc<Mutex<usize>>,
    pub(crate) cache_failure: Arc<Mutex<Option<String>>>,
    pub(crate) cache_mode: WriterCacheMode,
    pub(crate) ready: Option<Arc<Barrier>>,
}

impl FakeWriter {
    pub(crate) fn new(drafts: Vec<Result<TurnDraft>>) -> Self {
        Self {
            drafts: Arc::new(Mutex::new(drafts.into())),
            writes: Arc::new(Mutex::new(Vec::new())),
            histories: Arc::new(Mutex::new(Vec::new())),
            cache_creations: Arc::new(Mutex::new(0)),
            cache_failure: Arc::new(Mutex::new(None)),
            cache_mode: WriterCacheMode::Explicit,
            ready: None,
        }
    }

    pub(crate) fn successful(count: usize) -> Self {
        Self::new(
            (0..count)
                .map(|_| Ok(draft(1, "巧克力：主人，欢迎回来！")))
                .collect(),
        )
    }

    pub(crate) fn concurrent(ready: Arc<Barrier>) -> Self {
        let mut writer = Self::successful(1);
        writer.ready = Some(ready);
        writer
    }

    pub(crate) fn with_cache_failure(mut self, message: &str) -> Self {
        self.cache_failure = Arc::new(Mutex::new(Some(message.to_owned())));
        self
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
            "openrouter"
        } else {
            "gemini"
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
                    let mut value = serde_json::json!({"narrative":draft.narrative});
                    if request.schema["properties"].get("options").is_some() {
                        value["options"] = serde_json::to_value(draft.options).unwrap();
                    }
                    let mut output = output(value);
                    output.context = Some(response);
                    output
                })
        })
    }
}

#[derive(Clone)]
pub(crate) struct FakeCorrector {
    pub(crate) audits: Arc<Mutex<VecDeque<Result<AuditResult>>>>,
    pub(crate) verification: Arc<Mutex<VecDeque<Result<VerificationResult>>>>,
}

impl FakeCorrector {
    pub(crate) fn passing(turns: usize) -> Self {
        Self {
            audits: Arc::new(Mutex::new(
                (0..turns * 6)
                    .map(|_| {
                        Ok(AuditResult {
                            proposal_rejections: Vec::new(),
                            requires_revision: false,
                            review: "通过。".into(),
                            elapsed_minutes: Some(1),
                        })
                    })
                    .collect(),
            )),
            verification: Arc::new(Mutex::new(VecDeque::new())),
        }
    }
}

impl StructuredClient for FakeCorrector {
    fn model_name(&self) -> &'static str {
        "fake-corrector"
    }
    fn backend_name(&self) -> &'static str {
        "openai"
    }
    fn complete(
        &self,
        request: StructuredRequest,
    ) -> CacheFuture<'_, ModelOutput<serde_json::Value>> {
        Box::pin(async move {
            let value = if request.schema["properties"].get("passed").is_some() {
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

/// Match the requested audit contract: only continuity owns `elapsed_minutes`.
pub(crate) fn review_wire(
    request: &StructuredRequest,
    mut value: serde_json::Value,
) -> serde_json::Value {
    if request.schema["properties"]
        .get("elapsed_minutes")
        .is_none()
    {
        value.as_object_mut().unwrap().remove("elapsed_minutes");
    }
    value
}

pub(crate) fn prompts() -> StartupFixture {
    StartupFixture {
        workflow: nekos::orchestrator::config::WorkflowConfig {
            max_revision_rounds: 3,
        },
        drama_designer: None,
        planner: None,
        writer: WritingConfig {
            instructions: "writer style".into(),
            expression_styles: None,
            suggested_options_enabled: false,
            thinking_enabled: true,
            revision_thought_signatures: true,
            turn_reminder: None,
        },
        revision_writer: WritingConfig {
            instructions: "writer style".into(),
            expression_styles: None,
            suggested_options_enabled: false,
            thinking_enabled: true,
            revision_thought_signatures: true,
            turn_reminder: None,
        },
        review: ReviewConfig {
            expression_style: nekos::components::expression_style::config::ExpressionStyleConfig {
                writer_model: "fake-writer".into(),
                recognition:
                    nekos::components::expression_style::config::ExpressionStyleRecognitionConfig {
                        instructions: "expression_style classifier".into(),
                        question: "classify speech".into(),
                    },
                monitoring: None,
            },
            expression_frequency:
                nekos::components::expression_frequency::config::ExpressionFrequencyConfig {
                    writer_model: "fake-writer".into(),
                    instructions: "critic".into(),
                    history_window: 5,
                    policy: None,
                },
            audits: (0..4)
                .map(|index| AuditConfig {
                    instructions: "critic".into(),
                    id: nekos::components::review::AuditId::new(format!("audit_{index}")).unwrap(),
                    task: if index == 0 {
                        nekos::components::review::client::AuditTask::Continuity
                    } else {
                        nekos::components::review::client::AuditTask::General
                    },
                    question: format!("question {index}"),
                    history: if index == 0 {
                        nekos::components::context::HistorySelection::Full
                    } else {
                        nekos::components::context::HistorySelection::Recent { turns: 5 }
                    },
                })
                .collect(),
            verification: nekos::components::review::config::VerificationConfig {
                question: "verify".into(),
                instructions: "critic".into(),
                history: nekos::components::context::HistorySelection::Full,
            },
            revision_continuity: AuditConfig {
                id: nekos::components::review::AuditId::new("revision_continuity").unwrap(),
                task: nekos::components::review::client::AuditTask::Continuity,
                instructions: "critic".into(),
                question: "question 0".into(),
                history: nekos::components::context::HistorySelection::Full,
            },
        },
        ..crate::common::load_config(std::path::Path::new("runtime.toml")).unwrap()
    }
}

pub(crate) fn prompts_with_audit_count(count: usize) -> StartupFixture {
    let mut prompts = prompts();
    prompts.review.audits = (0..count)
        .map(|index| AuditConfig {
            instructions: "critic".into(),
            id: nekos::components::review::AuditId::new(format!("audit_{index}")).unwrap(),
            task: if index == 0 {
                nekos::components::review::client::AuditTask::Continuity
            } else {
                nekos::components::review::client::AuditTask::General
            },
            question: format!("question {index}"),
            history: if index == 0 {
                nekos::components::context::HistorySelection::Full
            } else {
                nekos::components::context::HistorySelection::Recent { turns: 5 }
            },
        })
        .collect();
    prompts
}

pub(crate) fn draft(elapsed_minutes: u32, narrative: &str) -> TurnDraft {
    TurnDraft {
        elapsed_minutes,
        narrative: narrative.into(),
        options: Vec::new(),
    }
}

pub(crate) fn output<T, C: Default>(value: T) -> ModelOutput<T, C> {
    ModelOutput {
        value,
        metrics: ModelMetrics {
            duration_ms: 7,
            request_attempts: 1,
            retry_wait_ms: 0,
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
        context: C::default(),
    }
}

pub(crate) fn future_time() -> String {
    (OffsetDateTime::now_utc() + Duration::hours(1))
        .format(&Rfc3339)
        .unwrap()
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
        1,
        "bakery-noon".into(),
        "Bakery Noon".into(),
        "2026-09-03T12:00:00+09:00".into(),
        "### 时间：2026-09-03T12:00:00+09:00\n\n世界：嘉祥回到店里。".into(),
    )
    .check()
    .unwrap()
}

#[allow(clippy::unused_self)]
impl FakeWriter {
    pub(crate) fn create_cache(
        &self,
        _: &str,
        _: &[&ModelContent],
        _: &str,
        _: u64,
    ) -> impl Future<Output = nekos::inference::Result<CacheOutput>> + Send {
        let creations = self.cache_creations.clone();
        let failure = self.cache_failure.clone();
        async move {
            let mut count = creations.lock().unwrap();
            *count += 1;
            if let Some(message) = failure.lock().unwrap().as_ref() {
                return Err(InferenceError::Api {
                    status: 400,
                    message: message.clone(),
                    retry_after: None,
                });
            }
            Ok(CacheOutput {
                name: format!("cachedContents/fake-{}-{count}", uuid::Uuid::now_v7()),
                expires_at: future_time(),
                cached_tokens: 5000,
            })
        }
    }

    pub(crate) fn renew_cache(
        &self,
        cache_name: &str,
        _: u64,
    ) -> impl Future<Output = nekos::inference::Result<CacheOutput>> + Send {
        std::future::ready(Ok(CacheOutput {
            name: cache_name.to_owned(),
            expires_at: future_time(),
            cached_tokens: 5000,
        }))
    }

    pub(crate) fn count_tokens(
        &self,
        _: &[&ModelContent],
    ) -> impl Future<Output = nekos::inference::Result<u64>> + Send {
        std::future::ready(Ok(10))
    }
}

impl ExplicitCache for FakeWriter {
    fn create_cache<'a>(
        &'a self,
        instructions: &'a str,
        contents: &'a [&'a ModelContent],
        name: &'a str,
        ttl: u64,
    ) -> CacheFuture<'a, CacheOutput> {
        Box::pin(FakeWriter::create_cache(
            self,
            instructions,
            contents,
            name,
            ttl,
        ))
    }
    fn renew_cache<'a>(&'a self, name: &'a str, ttl: u64) -> CacheFuture<'a, CacheOutput> {
        Box::pin(FakeWriter::renew_cache(self, name, ttl))
    }
    fn count_tokens<'a>(&'a self, contents: &'a [&'a ModelContent]) -> CacheFuture<'a, u64> {
        Box::pin(FakeWriter::count_tokens(self, contents))
    }
}

pub(crate) fn expression_config() -> nekos::components::writing::expression::ExpressionConfig {
    nekos::components::writing::config::expression::load_expression(
        std::path::Path::new("prompts/nekomimi-expression-styles.json"),
        &["chocola", "vanilla", "azuki", "fraise"]
            .map(|name| std::path::PathBuf::from(format!("prompts/{name}-expression-styles.json"))),
    )
    .unwrap()
}
