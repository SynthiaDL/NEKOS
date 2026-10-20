use nekos::domain::drama::ExitKind;
use nekos::{
    components::review::client::{CorrectorOutput, WriterOutput},
    repository::Repository,
};
use std::{
    collections::VecDeque,
    future::Future,
    sync::{Arc, Mutex},
};

use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::sync::Barrier;

use nekos::{
    Error, Result,
    components::review::{
        client::{AuditTask, CorrectorClient, WriterClient},
        types::{AuditResult, VerificationResult},
    },
    contracts::Usage,
    domain::{narrative::TurnDraft, scene::SceneFile},
    inference::{
        LogicalContext,
        types::{CacheFuture, CacheOutput, ExplicitCache, ModelContent, ModelMetrics, ModelOutput},
    },
    orchestrator::Orchestrator,
    prompt_config::{AuditPrompt, CorrectorPrompt, PromptConfig, WriterPrompt},
    storage::Storage,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum WriterCacheMode {
    Explicit,
    Inline,
}
#[derive(Clone)]
struct FakeWriter {
    drafts: Arc<Mutex<VecDeque<Result<TurnDraft>>>>,
    writes: Arc<Mutex<Vec<String>>>,
    histories: Arc<Mutex<Vec<Vec<ModelContent>>>>,
    cache_creations: Arc<Mutex<usize>>,
    cache_failure: Arc<Mutex<Option<String>>>,
    cache_mode: WriterCacheMode,
    ready: Option<Arc<Barrier>>,
}

impl FakeWriter {
    fn new(drafts: Vec<Result<TurnDraft>>) -> Self {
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

    fn successful(count: usize) -> Self {
        Self::new(
            (0..count)
                .map(|_| Ok(draft(1, "巧克力：主人，欢迎回来！")))
                .collect(),
        )
    }

    fn concurrent(ready: Arc<Barrier>) -> Self {
        let mut writer = Self::successful(1);
        writer.ready = Some(ready);
        writer
    }

    fn with_cache_failure(mut self, message: &str) -> Self {
        self.cache_failure = Arc::new(Mutex::new(Some(message.to_owned())));
        self
    }

    fn inline(mut self) -> Self {
        self.cache_mode = WriterCacheMode::Inline;
        self
    }
}

impl WriterClient for FakeWriter {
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

    fn write_context(
        &self,
        _: &str,
        context: &LogicalContext,
        _: bool,
        _: bool,
    ) -> impl Future<Output = Result<WriterOutput<TurnDraft>>> + Send {
        let drafts = self.drafts.clone();
        let writes = self.writes.clone();
        let histories = self.histories.clone();
        let ready = self.ready.clone();
        let input = context.input.text();
        let history = context.messages();
        async move {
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
                .map(|draft| {
                    let response = ModelContent {
                        role: "model".into(),
                        parts: vec![serde_json::json!({
                            "text": serde_json::to_string(&draft).unwrap(),
                            "thoughtSignature": format!("signature:{}", draft.narrative)
                        })],
                    };
                    let mut output = output(draft);
                    output.context = Some(response);
                    output
                })
        }
    }
}

#[derive(Clone)]
struct FakeCorrector {
    audits: Arc<Mutex<VecDeque<Result<AuditResult>>>>,
    verification: Arc<Mutex<VecDeque<Result<VerificationResult>>>>,
}

impl FakeCorrector {
    fn passing(turns: usize) -> Self {
        Self {
            audits: Arc::new(Mutex::new(
                (0..turns * 6)
                    .map(|_| {
                        Ok(AuditResult {
                            proposal_rejections: Vec::new(),
                            voice_style: None,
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

impl CorrectorClient for FakeCorrector {
    fn model_name(&self) -> &'static str {
        "fake-corrector"
    }

    fn audit_task(
        &self,
        _: AuditTask,
        _: &str,
        _: &str,
        _: &LogicalContext,
    ) -> impl Future<Output = Result<CorrectorOutput<AuditResult>>> + Send {
        let audits = self.audits.clone();
        async move {
            audits
                .lock()
                .unwrap()
                .pop_front()
                .expect("missing fake audit")
                .map(output)
        }
    }

    fn verify_context(
        &self,
        _: &str,
        _: &str,
        _: &LogicalContext,
    ) -> impl Future<Output = Result<CorrectorOutput<VerificationResult>>> + Send {
        let verification = self.verification.clone();
        async move {
            verification
                .lock()
                .unwrap()
                .pop_front()
                .expect("missing fake verification")
                .map(output)
        }
    }
}

fn prompts() -> PromptConfig {
    PromptConfig {
        drama_designer: None,
        planner: None,
        writer: WriterPrompt {
            instructions: "writer style".into(),
            expression_styles: None,
            options_enabled: false,
            thinking_enabled: true,
            revision_thought_signatures: true,
            turn_reminder: None,
        },
        corrector: CorrectorPrompt {
            instructions: "critic".into(),
            voice_monitor: None,
            balance: None,
            audits: (0..4)
                .map(|index| AuditPrompt {
                    name: format!("audit_{index}"),
                    task: if index == 0 {
                        nekos::components::review::client::AuditTask::Continuity
                    } else {
                        nekos::components::review::client::AuditTask::General
                    },
                    question: format!("question {index}"),
                    full_context: index == 0,
                })
                .collect(),
            sliding_window_turns: 5,
            verification: "verify".into(),
        },
    }
}

fn prompts_with_audit_count(count: usize) -> PromptConfig {
    let mut prompts = prompts();
    prompts.corrector.audits = (0..count)
        .map(|index| AuditPrompt {
            name: format!("audit_{index}"),
            task: if index == 0 {
                nekos::components::review::client::AuditTask::Continuity
            } else {
                nekos::components::review::client::AuditTask::General
            },
            question: format!("question {index}"),
            full_context: index == 0,
        })
        .collect();
    prompts
}

fn expression_config() -> nekos::domain::expression::ExpressionConfig {
    nekos::domain::expression::ExpressionConfig::load(
        std::path::Path::new("prompts/nekomimi-expression-styles.json"),
        &["chocola", "vanilla", "azuki", "fraise"]
            .map(|name| std::path::PathBuf::from(format!("prompts/{name}-expression-styles.json"))),
    )
    .unwrap()
}

#[tokio::test]
async fn expression_draw_reaches_writer_without_planner_and_replays_after_failure() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "桂")
        .await
        .unwrap();
    let mut config = prompts();
    config.writer.expression_styles = Some(expression_config());
    let writer = FakeWriter::new(vec![
        Err(Error::InvalidModelOutput("writer failed".into())),
        Ok(draft(1, "草莓：我想尝尝。")),
    ]);
    let inputs = writer.writes.clone();
    let runtime =
        Orchestrator::new(storage.clone(), writer, FakeCorrector::passing(1), config).unwrap();
    assert!(
        runtime
            .run_turn(&session.id, "大家想吃什么？", Some("expression-failure"))
            .await
            .is_err()
    );
    assert!(storage.history(&session.id).await.unwrap().is_empty());
    runtime
        .run_turn(&session.id, "大家想吃什么？", Some("expression-retry"))
        .await
        .unwrap();
    let stages = storage.attempts(&session.id).await.unwrap();
    let mut saved_draws = Vec::new();
    for attempt in stages {
        let stages = storage.stages(&attempt.id).await.unwrap();
        assert!(!stages.iter().any(|s| s.stage == "drama_draw"));
        let draws = stages
            .iter()
            .filter(|s| s.stage == "expression_draw")
            .collect::<Vec<_>>();
        assert_eq!(draws.len(), 1);
        let value: serde_json::Value = serde_json::from_str(&draws[0].output).unwrap();
        assert_eq!(value.as_array().unwrap().len(), 6);
        assert!(!value.as_array().unwrap().iter().any(|v| v["actor"] == "桂"));
        assert!(
            value
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["actor"] == "草莓")
        );
        saved_draws.push(value);
    }
    assert_eq!(saved_draws.len(), 2);
    assert_eq!(saved_draws[0], saved_draws[1]);
    let inputs = inputs.lock().unwrap();
    assert_eq!(inputs[0], inputs[1]);
    assert!(inputs[0].contains("## 本轮独立表达签"));
    assert!(inputs[0].contains("omit 与玩家控制边界优先"));
}

fn draft(elapsed_minutes: u32, narrative: &str) -> TurnDraft {
    TurnDraft {
        elapsed_minutes,
        narrative: narrative.into(),
        options: Vec::new(),
    }
}

fn output<T, C: Default>(value: T) -> ModelOutput<T, C> {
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

fn future_time() -> String {
    (OffsetDateTime::now_utc() + Duration::hours(1))
        .format(&Rfc3339)
        .unwrap()
}

async fn database() -> (tempfile::TempDir, Storage) {
    let directory = tempfile::tempdir().unwrap();
    let storage = Storage::open(directory.path().join("world.sqlite3"))
        .await
        .unwrap();
    (directory, storage)
}

fn bakery_scene() -> SceneFile {
    SceneFile {
        version: 1,
        id: "bakery-noon".into(),
        title: "Bakery Noon".into(),
        character_canon: "巧克力很活泼。".into(),
        current_time: "2026-09-03T12:00:00+09:00".into(),
        context: "### 时间：2026-09-03T12:00:00+09:00\n\n世界：嘉祥回到店里。".into(),
    }
}

#[tokio::test]
async fn successful_turn_atomically_commits_with_complete_logical_history() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "canon", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::successful(2);
    let creations = writer.cache_creations.clone();
    let histories = writer.histories.clone();
    let runtime = Orchestrator::new(
        storage.clone(),
        writer,
        FakeCorrector::passing(2),
        prompts(),
    )
    .unwrap();

    let first = runtime
        .run_turn(&session.id, "嘉祥：我回来了。", Some("request-1"))
        .await
        .unwrap();
    let second = runtime
        .run_turn(&session.id, "嘉祥：下午好。", Some("request-2"))
        .await
        .unwrap();
    let context = Repository::new(&storage)
        .load_context(&session.id)
        .await
        .unwrap();

    assert_eq!(first.end_time, "2026-09-03T12:01:00+09:00");
    assert_eq!(second.end_time, "2026-09-03T12:02:00+09:00");
    assert_eq!(context.transcript.len(), 2);
    assert_eq!(*creations.lock().unwrap(), 0);
    let attempts = storage.attempts(&session.id).await.unwrap();
    assert_eq!(
        attempts.iter().filter(|a| a.status == "completed").count(),
        2
    );
    let stages = storage.stages(&attempts[0].id).await.unwrap();
    let writer_stage = stages
        .iter()
        .find(|stage| stage.stage == "writer_draft")
        .unwrap();
    assert_eq!(writer_stage.duration_ms, 7);
    assert_eq!(writer_stage.request_attempts, 1);
    assert_eq!(writer_stage.retry_wait_ms, 0);
    assert!(!writer_stage.output.contains("thoughtSignature"));
    let histories = histories.lock().unwrap();
    assert_eq!(histories[0].len(), 1);
    assert_eq!(histories[1].len(), 3);
    assert_eq!(histories[1][1].role, "user");
    assert_eq!(histories[1][2].role, "model");
    assert!(histories[1][2].parts[0].get("thoughtSignature").is_none());
}

#[tokio::test]
async fn inline_writer_skips_explicit_cache_and_replays_full_history() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "canon", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::successful(2).inline();
    let creations = writer.cache_creations.clone();
    let histories = writer.histories.clone();
    let runtime = Orchestrator::new(
        storage.clone(),
        writer,
        FakeCorrector::passing(2),
        prompts(),
    )
    .unwrap();

    runtime
        .run_turn(&session.id, "第一轮", Some("inline-1"))
        .await
        .unwrap();
    runtime
        .run_turn(&session.id, "第二轮", Some("inline-2"))
        .await
        .unwrap();

    assert_eq!(*creations.lock().unwrap(), 0);
    {
        let histories = histories.lock().unwrap();
        assert!(!histories[0].is_empty());
        assert_eq!(histories[1].len(), 3);
    }
    let attempts = storage.attempts(&session.id).await.unwrap();
    for attempt in attempts {
        let stages = storage.stages(&attempt.id).await.unwrap();
        assert!(
            stages
                .iter()
                .all(|stage| !stage.stage.starts_with("cache_"))
        );
        assert!(
            stages
                .iter()
                .any(|stage| { stage.stage == "writer_draft" && stage.provider == "openrouter" })
        );
    }
}

#[tokio::test]
async fn committed_signature_is_stripped_from_storage_and_later_history() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "canon", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::successful(2);
    let histories = writer.histories.clone();
    let runtime = Orchestrator::new(
        storage.clone(),
        writer,
        FakeCorrector::passing(2),
        prompts(),
    )
    .unwrap();

    let first = runtime
        .run_turn(&session.id, "第一轮", Some("signature-off-1"))
        .await
        .unwrap();
    runtime
        .run_turn(&session.id, "第二轮", Some("signature-off-2"))
        .await
        .unwrap();

    let stored = Repository::new(&storage)
        .writer_response(&first.turn_id, "fake-writer")
        .await
        .unwrap()
        .unwrap();
    assert!(stored.parts[0].get("thoughtSignature").is_none());
    let histories = histories.lock().unwrap();
    assert_eq!(histories[1].len(), 3);
    assert!(histories[1][2].parts[0].get("thoughtSignature").is_none());
}

#[tokio::test]
async fn passing_continuity_audit_overrides_writer_elapsed_time() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::new(vec![Ok(draft(99, "香草：很快就好。"))]),
        FakeCorrector::passing(1),
        prompts(),
    )
    .unwrap();

    let turn = runtime.run_turn(&session.id, "hello", None).await.unwrap();

    assert_eq!(turn.end_time, "2026-09-03T12:01:00+09:00");
}

#[tokio::test]
async fn writer_component_context_is_independent_of_explicit_cache_capability() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "canon", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::successful(2).with_cache_failure("cache API unavailable");
    let captured_inputs = writer.writes.clone();
    let histories = writer.histories.clone();
    let runtime = Orchestrator::new(
        storage.clone(),
        writer,
        FakeCorrector::passing(2),
        prompts(),
    )
    .unwrap();

    let turn = runtime
        .run_turn(&session.id, "嘉祥：继续。", Some("cache-fallback"))
        .await
        .unwrap();
    runtime
        .run_turn(&session.id, "嘉祥：再继续。", Some("cache-fallback-2"))
        .await
        .unwrap();

    assert_eq!(turn.narrative, "巧克力：主人，欢迎回来！");
    {
        let inputs = captured_inputs.lock().unwrap();
        assert!(inputs[0].contains("## 本轮用户输入"));
        assert!(!inputs[0].contains("## 已提交对话记录"));
    }
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    let stages = storage.stages(&attempt.id).await.unwrap();
    assert!(
        stages
            .iter()
            .all(|stage| !stage.stage.starts_with("cache_"))
    );
    let histories = histories.lock().unwrap();
    assert!(
        histories[0][0].parts[0]["text"]
            .as_str()
            .unwrap()
            .contains("## 主控人物")
    );
    assert!(
        !histories[1][1].parts[0]["text"]
            .as_str()
            .unwrap()
            .contains("已提交对话记录\n\n（无）")
    );
    assert_eq!(histories[1].len(), 3);
    assert!(histories[1][2].parts[0].get("thoughtSignature").is_none());
}

#[tokio::test]
async fn request_id_is_idempotent_and_committed_once() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        prompts(),
    )
    .unwrap();
    let first = runtime
        .run_turn(&session.id, "hello", Some("same-request"))
        .await
        .unwrap();
    let second = runtime
        .run_turn(&session.id, "ignored", Some("same-request"))
        .await
        .unwrap();
    assert_eq!(first, second);
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn request_id_is_scoped_to_session() {
    let (_directory, storage) = database().await;
    let first_session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let second_session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(2),
        FakeCorrector::passing(2),
        prompts(),
    )
    .unwrap();

    let first = runtime
        .run_turn(&first_session.id, "first", Some("shared-request"))
        .await
        .unwrap();
    let second = runtime
        .run_turn(&second_session.id, "second", Some("shared-request"))
        .await
        .unwrap();

    assert_ne!(first.turn_id, second.turn_id);
    assert_eq!(storage.history(&first_session.id).await.unwrap().len(), 1);
    assert_eq!(storage.history(&second_session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn legacy_global_request_id_constraint_is_migrated() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("world.sqlite3");
    {
        let database = tokio_rusqlite::rusqlite::Connection::open(&path).unwrap();
        database
            .execute_batch(
                "CREATE TABLE turns (
                    id TEXT PRIMARY KEY,
                    session_id TEXT NOT NULL REFERENCES sessions(id),
                    parent_turn_id TEXT REFERENCES turns(id),
                    request_id TEXT NOT NULL UNIQUE,
                    turn_sequence INTEGER NOT NULL CHECK (turn_sequence > 0),
                    user_input TEXT NOT NULL,
                    end_time TEXT NOT NULL,
                    usage_json TEXT NOT NULL,
                    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                    UNIQUE(session_id, turn_sequence)
                );",
            )
            .unwrap();
    }
    let storage = Storage::open(&path).await.unwrap();
    let first_session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let second_session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(2),
        FakeCorrector::passing(2),
        prompts(),
    )
    .unwrap();
    runtime
        .run_turn(&first_session.id, "first", Some("shared-request"))
        .await
        .unwrap();
    runtime
        .run_turn(&second_session.id, "second", Some("shared-request"))
        .await
        .unwrap();
    assert_eq!(storage.history(&first_session.id).await.unwrap().len(), 1);
    assert_eq!(storage.history(&second_session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn every_configured_audit_is_executed_and_recorded() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector {
            audits: Arc::new(Mutex::new(VecDeque::from_iter((0..5).map(|_| {
                Ok(AuditResult {
                    proposal_rejections: Vec::new(),
                    voice_style: None,
                    requires_revision: false,
                    review: "通过。".into(),
                    elapsed_minutes: Some(1),
                })
            })))),
            verification: Arc::new(Mutex::new(VecDeque::new())),
        },
        prompts_with_audit_count(5),
    )
    .unwrap();

    runtime.run_turn(&session.id, "hello", None).await.unwrap();

    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    let stages = storage.stages(&attempt.id).await.unwrap();
    let audit_stages = stages
        .iter()
        .filter(|stage| stage.stage.starts_with("audit_"))
        .map(|stage| stage.stage.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        audit_stages,
        [
            "audit_audit_0",
            "audit_audit_1",
            "audit_audit_2",
            "audit_audit_3",
            "audit_audit_4",
        ]
    );
}

#[tokio::test]
async fn required_stage_failure_commits_no_gameplay_but_keeps_attempt_diagnostics() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let corrector = FakeCorrector {
        audits: Arc::new(Mutex::new(VecDeque::from([
            Err(Error::InvalidModelOutput("audit failed".into())),
            Ok(AuditResult {
                proposal_rejections: Vec::new(),
                voice_style: None,
                requires_revision: false,
                review: "通过。".into(),
                elapsed_minutes: Some(1),
            }),
            Ok(AuditResult {
                proposal_rejections: Vec::new(),
                voice_style: None,
                requires_revision: false,
                review: "通过。".into(),
                elapsed_minutes: Some(1),
            }),
            Ok(AuditResult {
                proposal_rejections: Vec::new(),
                voice_style: None,
                requires_revision: false,
                review: "通过。".into(),
                elapsed_minutes: Some(1),
            }),
        ]))),
        verification: Arc::new(Mutex::new(VecDeque::new())),
    };
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        corrector,
        prompts(),
    )
    .unwrap();
    assert!(runtime.run_turn(&session.id, "hello", None).await.is_err());
    assert!(storage.history(&session.id).await.unwrap().is_empty());
    let attempts = storage.attempts(&session.id).await.unwrap();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].status, "failed");
    assert!(!storage.stages(&attempts[0].id).await.unwrap().is_empty());
}

#[tokio::test]
async fn parallel_audit_failure_keeps_successful_sibling_diagnostics() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let pass = || {
        Ok(AuditResult {
            proposal_rejections: Vec::new(),
            voice_style: None,
            requires_revision: false,
            review: "通过。".into(),
            elapsed_minutes: Some(1),
        })
    };
    let corrector = FakeCorrector {
        audits: Arc::new(Mutex::new(VecDeque::from([
            pass(),
            Err(Error::InvalidModelOutput("parallel audit failed".into())),
            pass(),
            pass(),
        ]))),
        verification: Arc::new(Mutex::new(VecDeque::new())),
    };
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        corrector,
        prompts(),
    )
    .unwrap();
    assert!(runtime.run_turn(&session.id, "hello", None).await.is_err());
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    assert_eq!(attempt.status, "failed");
    let stages = storage.stages(&attempt.id).await.unwrap();
    assert_eq!(stages.len(), 5);
    assert_eq!(
        stages
            .iter()
            .filter(|s| s.stage.ends_with("_error"))
            .count(),
        1
    );
    assert!(storage.history(&session.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn audit_diagnostics_are_saved_before_a_slow_sibling_finishes() {
    struct Gated {
        calls: std::sync::atomic::AtomicUsize,
        release: Arc<tokio::sync::Notify>,
    }
    impl CorrectorClient for Gated {
        fn model_name(&self) -> &'static str {
            "gated"
        }
        async fn audit_task(
            &self,
            _: AuditTask,
            _: &str,
            _: &str,
            _: &LogicalContext,
        ) -> Result<CorrectorOutput<AuditResult>> {
            if self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                self.release.notified().await;
                return Err(Error::RequestTimeout("slow audit".into()));
            }
            Ok(output(AuditResult {
                proposal_rejections: Vec::new(),
                voice_style: None,
                requires_revision: false,
                review: "pass".into(),
                elapsed_minutes: Some(1),
            }))
        }
        fn verify_context(
            &self,
            _: &str,
            _: &str,
            _: &LogicalContext,
        ) -> impl Future<Output = Result<CorrectorOutput<VerificationResult>>> + Send {
            std::future::ready(Err(Error::InvalidModelOutput(
                "unexpected verification".into(),
            )))
        }
    }
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let release = Arc::new(tokio::sync::Notify::new());
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        Gated {
            calls: std::sync::atomic::AtomicUsize::new(0),
            release: release.clone(),
        },
        prompts(),
    )
    .unwrap();
    let id = session.id.clone();
    let task = tokio::spawn(async move { runtime.run_turn(&id, "hello", None).await });
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if let Some(attempt) = storage.attempts(&session.id).await.unwrap().first() {
                let stages = storage.stages(&attempt.id).await.unwrap();
                if stages
                    .iter()
                    .filter(|s| s.stage.starts_with("audit_"))
                    .count()
                    == 3
                {
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert!(!task.is_finished());
    release.notify_one();
    assert!(matches!(task.await.unwrap(), Err(Error::RequestTimeout(_))));
    assert!(storage.history(&session.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn revision_is_written_once_and_verified_before_commit() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::new(vec![
        Ok(draft(1, "香草：初稿。")),
        Ok(draft(2, "香草：修订稿。")),
    ]);
    let write_inputs = writer.writes.clone();
    let histories = writer.histories.clone();
    let mut audits = VecDeque::new();
    audits.push_back(Ok(AuditResult {
        proposal_rejections: Vec::new(),
        voice_style: None,
        requires_revision: true,
        review: "需要修复。".into(),
        elapsed_minutes: Some(4),
    }));
    for _ in 0..3 {
        audits.push_back(Ok(AuditResult {
            proposal_rejections: Vec::new(),
            voice_style: None,
            requires_revision: false,
            review: "通过。".into(),
            elapsed_minutes: Some(1),
        }));
    }
    audits.push_back(Ok(AuditResult {
        proposal_rejections: Vec::new(),
        voice_style: None,
        requires_revision: false,
        review: "通过。".into(),
        elapsed_minutes: Some(7),
    }));
    let corrector = FakeCorrector {
        audits: Arc::new(Mutex::new(audits)),
        verification: Arc::new(Mutex::new(VecDeque::from([Ok(VerificationResult {
            proposal_rejections: Vec::new(),
            passed: true,
            review: "通过。".into(),
        })]))),
    };
    let mut config = prompts();
    config.writer.expression_styles = Some(expression_config());
    let runtime = Orchestrator::new(storage.clone(), writer, corrector, config).unwrap();
    let turn = runtime.run_turn(&session.id, "hello", None).await.unwrap();
    assert_eq!(turn.narrative, "香草：修订稿。");
    assert_eq!(turn.end_time, "2026-09-03T12:07:00+09:00");
    {
        let write_inputs = write_inputs.lock().unwrap();
        assert_eq!(write_inputs.len(), 2);
        assert!(write_inputs[1].contains("## [audit_0]"));
        assert!(write_inputs[1].contains("需要修复。"));
        assert!(!write_inputs[1].contains("## [audit_1]"));
    }
    {
        let histories = histories.lock().unwrap();
        assert_eq!(histories[0].len(), 1);
        assert_eq!(histories[1].len(), 3);
        assert!(
            histories[1][1].parts[0]["text"]
                .as_str()
                .unwrap()
                .contains("## 本轮独立表达签")
        );
        assert_eq!(
            histories[1][2].parts[0]["thoughtSignature"],
            "signature:香草：初稿。"
        );
    }
    let stored = Repository::new(&storage)
        .writer_response(&turn.turn_id, "fake-writer")
        .await
        .unwrap()
        .unwrap();
    assert!(stored.parts[0].get("thoughtSignature").is_none());
    let stages = storage
        .stages(&storage.attempts(&session.id).await.unwrap()[0].id)
        .await
        .unwrap();
    assert_eq!(
        stages
            .iter()
            .filter(|s| s.stage == "expression_draw")
            .count(),
        1
    );
}

#[tokio::test]
async fn failed_verification_gets_another_targeted_revision() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::new(vec![
        Ok(draft(1, "香草：初稿。")),
        Ok(draft(2, "香草：仍有残留。")),
        Ok(draft(3, "香草：最终修订稿。")),
    ]);
    let write_inputs = writer.writes.clone();
    let histories = writer.histories.clone();
    let mut audits = VecDeque::new();
    audits.push_back(Ok(AuditResult {
        proposal_rejections: Vec::new(),
        voice_style: None,
        requires_revision: true,
        review: "删除职责表达。".into(),
        elapsed_minutes: Some(4),
    }));
    for _ in 0..3 {
        audits.push_back(Ok(AuditResult {
            proposal_rejections: Vec::new(),
            voice_style: None,
            requires_revision: false,
            review: "通过。".into(),
            elapsed_minutes: Some(1),
        }));
    }
    // The rejected first revision now receives its own parallel continuity check.
    audits.push_back(Ok(AuditResult {
        proposal_rejections: Vec::new(),
        voice_style: None,
        requires_revision: false,
        review: "通过。".into(),
        elapsed_minutes: Some(1),
    }));
    audits.push_back(Ok(AuditResult {
        proposal_rejections: Vec::new(),
        voice_style: None,
        requires_revision: false,
        review: "通过。".into(),
        elapsed_minutes: Some(9),
    }));
    let corrector = FakeCorrector {
        audits: Arc::new(Mutex::new(audits)),
        verification: Arc::new(Mutex::new(VecDeque::from([
            Ok(VerificationResult {
                proposal_rejections: Vec::new(),
                passed: false,
                review: "仍有一句职责残留。".into(),
            }),
            Ok(VerificationResult {
                proposal_rejections: Vec::new(),
                passed: true,
                review: "通过。".into(),
            }),
        ]))),
    };
    let runtime = Orchestrator::new(storage.clone(), writer, corrector, prompts()).unwrap();

    let turn = runtime.run_turn(&session.id, "hello", None).await.unwrap();

    assert_eq!(turn.narrative, "香草：最终修订稿。");
    assert_eq!(turn.end_time, "2026-09-03T12:09:00+09:00");
    {
        let write_inputs = write_inputs.lock().unwrap();
        assert_eq!(write_inputs.len(), 3);
        assert!(write_inputs[2].contains("## 最新终验残留"));
        assert!(write_inputs[2].contains("仍有一句职责残留。"));
        assert!(write_inputs[2].contains("删除职责表达。"));
    }
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    let stages = storage.stages(&attempt.id).await.unwrap();
    assert!(
        stages
            .iter()
            .any(|stage| stage.stage == "writer_revision_2")
    );
    assert!(stages.iter().any(|stage| stage.stage == "verification_2"));
    assert!(
        stages
            .iter()
            .any(|stage| stage.stage == "revision_continuity_2")
    );
    let histories = histories.lock().unwrap();
    assert_eq!(histories[1].len(), 3);
    assert_eq!(histories[2].len(), 5);
    assert_eq!(
        histories[2][2].parts[0]["thoughtSignature"],
        "signature:香草：初稿。"
    );
    assert_eq!(
        histories[2][4].parts[0]["thoughtSignature"],
        "signature:香草：仍有残留。"
    );
}

#[tokio::test]
async fn concurrent_turns_from_same_parent_cannot_both_commit() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let ready = Arc::new(Barrier::new(2));
    let first = Orchestrator::new(
        storage.clone(),
        FakeWriter::concurrent(ready.clone()),
        FakeCorrector::passing(1),
        prompts(),
    )
    .unwrap();
    let second = Orchestrator::new(
        storage.clone(),
        FakeWriter::concurrent(ready),
        FakeCorrector::passing(1),
        prompts(),
    )
    .unwrap();
    let (left, right) = tokio::join!(
        first.run_turn(&session.id, "left", Some("concurrent-left")),
        second.run_turn(&session.id, "right", Some("concurrent-right"))
    );
    assert_ne!(left.is_ok(), right.is_ok());
    let error = left.err().or_else(|| right.err()).unwrap();
    assert!(matches!(error, Error::ConcurrentTurnConflict));
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn concurrent_retries_share_result_and_close_both_attempts() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let ready = Arc::new(Barrier::new(2));
    let first = Orchestrator::new(
        storage.clone(),
        FakeWriter::concurrent(ready.clone()),
        FakeCorrector::passing(1),
        prompts(),
    )
    .unwrap();
    let second = Orchestrator::new(
        storage.clone(),
        FakeWriter::concurrent(ready),
        FakeCorrector::passing(1),
        prompts(),
    )
    .unwrap();

    let (left, right) = tokio::join!(
        first.run_turn(&session.id, "same", Some("concurrent-retry")),
        second.run_turn(&session.id, "same", Some("concurrent-retry"))
    );
    let left = left.unwrap();
    let right = right.unwrap();

    assert_eq!(left, right);
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
    let attempts = storage.attempts(&session.id).await.unwrap();
    assert_eq!(attempts.len(), 2);
    assert!(attempts.iter().all(|attempt| attempt.status != "running"));
    assert_eq!(
        attempts
            .iter()
            .filter(|attempt| attempt.status == "duplicate")
            .count(),
        1
    );
}

#[tokio::test]
async fn fork_excludes_target_turn_and_inherits_boundary() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "canon", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(2),
        FakeCorrector::passing(2),
        prompts(),
    )
    .unwrap();
    let first = runtime
        .run_turn(&session.id, "first", Some("fork-first"))
        .await
        .unwrap();
    let second = runtime
        .run_turn(&session.id, "second", Some("fork-second"))
        .await
        .unwrap();
    let fork = storage
        .fork_before(&session.id, &second.turn_id)
        .await
        .unwrap();
    let context = Repository::new(&storage)
        .load_context(&fork.id)
        .await
        .unwrap();
    assert_eq!(fork.player_character, "嘉祥");
    assert_eq!(fork.last_turn_id.as_deref(), Some(first.turn_id.as_str()));
    assert_eq!(context.transcript.len(), 1);
    assert_eq!(context.current_time, first.end_time);
    assert_eq!(context.character_canon, "canon");
}

#[tokio::test]
async fn fork_rebuilds_complete_writer_history_without_component_cache_selection() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "canon", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::new(vec![
        Ok(draft(1, "香草：第一轮。")),
        Ok(draft(1, "香草：第二轮。")),
        Ok(draft(1, "香草：分支轮。")),
    ]);
    let histories = writer.histories.clone();
    let runtime = Orchestrator::new(
        storage.clone(),
        writer.clone(),
        FakeCorrector::passing(3),
        prompts(),
    )
    .unwrap();
    let first = runtime
        .run_turn(&session.id, "first", Some("cache-root-first"))
        .await
        .unwrap();
    let second = runtime
        .run_turn(&session.id, "second", Some("cache-root-second"))
        .await
        .unwrap();
    let fork = storage
        .fork_before(&session.id, &second.turn_id)
        .await
        .unwrap();

    assert_eq!(storage.root_session_id(&fork.id).await.unwrap(), session.id);
    runtime
        .run_turn(&fork.id, "forked", Some("cache-fork-turn"))
        .await
        .unwrap();
    assert_eq!(*writer.cache_creations.lock().unwrap(), 0);
    assert_eq!(
        Repository::new(&storage)
            .load_context(&fork.id)
            .await
            .unwrap()
            .transcript[0]
            .turn
            .id,
        first.turn_id
    );
    let histories = histories.lock().unwrap();
    assert_eq!(histories[2].len(), 3);
    assert!(histories[2][2].parts[0].get("thoughtSignature").is_none());
}

#[tokio::test]
async fn history_search_is_confined_to_turn_chain() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        prompts(),
    )
    .unwrap();
    let turn = runtime
        .run_turn(&session.id, "嘉祥拿起钥匙。", None)
        .await
        .unwrap();
    assert_eq!(
        Repository::new(&storage)
            .search_history(&session.id, "钥匙")
            .await
            .unwrap()
            .len(),
        1
    );
    let fork = storage
        .fork_before(&session.id, &turn.turn_id)
        .await
        .unwrap();
    assert!(
        Repository::new(&storage)
            .search_history(&fork.id, "钥匙")
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn scene_supplies_context_canon_and_time_without_synthetic_turn() {
    let (_directory, storage) = database().await;
    Repository::new(&storage)
        .import_scene(bakery_scene())
        .await
        .unwrap();
    assert!(
        Repository::new(&storage)
            .import_scene(bakery_scene())
            .await
            .is_err()
    );
    let session = Repository::new(&storage)
        .create_session_from_scene("bakery-noon", "嘉祥")
        .await
        .unwrap();
    let context = Repository::new(&storage)
        .load_context(&session.id)
        .await
        .unwrap();
    assert_eq!(context.current_time, "2026-09-03T12:00:00+09:00");
    assert!(context.scene_context.contains("嘉祥回到店里"));
    assert_eq!(context.character_canon, "巧克力很活泼。");
    assert!(context.transcript.is_empty());
}

#[tokio::test]
async fn empty_input_runs_the_normal_writer_corrector_pipeline() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::successful(1);
    let inputs = writer.writes.clone();
    let runtime = Orchestrator::new(
        storage.clone(),
        writer,
        FakeCorrector::passing(1),
        prompts(),
    )
    .unwrap();
    runtime
        .run_turn(&session.id, "", Some("continue-turn"))
        .await
        .unwrap();
    assert_eq!(
        storage.history(&session.id).await.unwrap()[0].user_input,
        ""
    );
    assert!(inputs.lock().unwrap()[0].contains("## 本轮用户输入"));
}

#[tokio::test]
async fn new_database_omits_removed_director_tables() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("new.sqlite3");
    let _storage = Storage::open(&path).await.unwrap();
    let db = tokio_rusqlite::rusqlite::Connection::open(&path).unwrap();
    let found: i64 = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name IN ('director_decisions', 'turn_facet_observations', 'turn_intent_events', 'turn_action_candidates'))",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(found, 0);
}

#[tokio::test]
async fn legacy_director_database_is_rejected_without_modification() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("legacy.sqlite3");
    {
        let db = tokio_rusqlite::rusqlite::Connection::open(&path).unwrap();
        db.execute("CREATE TABLE director_decisions (id TEXT PRIMARY KEY)", [])
            .unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    let Err(error) = Storage::open(&path).await else {
        panic!("legacy database unexpectedly opened");
    };
    assert!(matches!(error, Error::IncompatibleDatabaseSchema(_)));
    assert!(error.to_string().contains("use --database with a new path"));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[tokio::test]
async fn session_requires_and_persists_player_character() {
    let (_directory, storage) = database().await;
    assert!(
        Repository::new(&storage)
            .create_session("2026-09-03T12:00:00+09:00", "", "")
            .await
            .is_err()
    );
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    assert_eq!(
        storage
            .get_session(&session.id)
            .await
            .unwrap()
            .player_character,
        "嘉祥"
    );
}

#[allow(clippy::unused_self)]
impl FakeWriter {
    fn create_cache(
        &self,
        _: &str,
        _: &[ModelContent],
        _: &str,
        _: u64,
    ) -> impl Future<Output = Result<CacheOutput>> + Send {
        let creations = self.cache_creations.clone();
        let failure = self.cache_failure.clone();
        async move {
            let mut count = creations.lock().unwrap();
            *count += 1;
            if let Some(message) = failure.lock().unwrap().as_ref() {
                return Err(Error::Api {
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

    fn renew_cache(
        &self,
        cache_name: &str,
        _: u64,
    ) -> impl Future<Output = Result<CacheOutput>> + Send {
        std::future::ready(Ok(CacheOutput {
            name: cache_name.to_owned(),
            expires_at: future_time(),
            cached_tokens: 5000,
        }))
    }

    fn count_tokens(&self, _: &[ModelContent]) -> impl Future<Output = Result<u64>> + Send {
        std::future::ready(Ok(10))
    }
}
impl ExplicitCache for FakeWriter {
    fn create_cache<'a>(
        &'a self,
        instructions: &'a str,
        contents: &'a [ModelContent],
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
    fn count_tokens<'a>(&'a self, contents: &'a [ModelContent]) -> CacheFuture<'a, u64> {
        Box::pin(FakeWriter::count_tokens(self, contents))
    }
}

#[derive(Clone, Default)]
#[allow(clippy::struct_excessive_bools)]
struct EndpointClient {
    model: Option<&'static str>,
    ready: Option<Arc<Barrier>>,
    calls: Arc<Mutex<Vec<String>>>,
    invalid: bool,
    malformed: bool,
    invalid_component: Option<&'static str>,
    persistent_invalid: bool,
    repeat_topology: bool,
    facts: Arc<Mutex<nekos::domain::drama::events::FactReview>>,
}
impl nekos::inference::types::StructuredClient for EndpointClient {
    fn cache_identity(&self) -> Option<String> {
        Some(format!("endpoint-fixture:{}", self.model_name()))
    }
    fn model_name(&self) -> &'static str {
        self.model.unwrap_or("endpoint-fixture")
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete<'a>(
        &'a self,
        r: &'a nekos::inference::types::StructuredRequest,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<ModelOutput<serde_json::Value>>> + Send + 'a>>
    {
        Box::pin(async move {
            if !r.input.text().contains("protocol_correction")
                && r.name != "drama_characterizations"
                && let Some(ready) = &self.ready
            {
                ready.wait().await;
            }
            let mut calls = self.calls.lock().unwrap();
            calls.push(r.input.text());
            let input: serde_json::Value = serde_json::from_str(&r.input.text())?;
            if (self.malformed || self.invalid_component == Some(r.name.as_str()))
                && (self.persistent_invalid || input.get("protocol_correction").is_none())
            {
                return Ok(output(serde_json::json!({"background_pipeline":{}})));
            }
            let chars = input["characters"].as_array().unwrap();
            let mut foreground = chars.clone();
            if self.invalid
                && (self.persistent_invalid || input.get("protocol_correction").is_none())
            {
                foreground.clear();
            }
            let time = if input["current_input"] == "跳时" {
                let at =
                    nekos::domain::world::timestamp(input["committed_time"].as_str().unwrap())?;
                (at + Duration::hours(2)).format(&Rfc3339).unwrap()
            } else {
                input["committed_time"].as_str().unwrap().into()
            };
            if r.name == "background_update" {
                return Ok(output(
                    serde_json::json!({"target_time":time,"foreground":foreground,"updates":[],"visible":[]}),
                ));
            }
            let state = &input["drama"]["state"];
            let reviews = state["directions"].as_array().into_iter().flatten().filter_map(|d| d.get("episode")).map(|e| {
                serde_json::json!({"episode_id":e["id"],"status":"pending","evidence":e["selections"].as_array().unwrap().iter().map(|s| serde_json::json!({"actor":s["actor"],"facet_id":s["facet"]["id"],"realized":false,"turn":null})).collect::<Vec<_>>()})
            }).collect::<Vec<_>>();
            let metrics = if input["drama"]["metrics_ready"] == true {
                let evidence: Vec<_> = input["drama"]["metric_window"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .take(2)
                    .map(|t| serde_json::json!({"turn":t["turn"]}))
                    .collect();
                serde_json::json!({"actors":chars.iter().map(|a|serde_json::json!({"actor":a,
                    "persona_facets":"mostly_repeating","evidence":evidence})).collect::<Vec<_>>()})
            } else {
                serde_json::Value::Null
            };
            let assessment = serde_json::json!({"metrics":metrics,"reviews":reviews,
                "characterizations":input["drama"]["characterization_candidates"].as_array().into_iter().flatten().map(|c|c["id"].clone()).collect::<Vec<_>>(),
                "eligibility":chars.iter().map(|a|serde_json::json!({"actor":a,"available":true,"exclusions":[],"active_facets":[]})).collect::<Vec<_>>(),
                "block_new_reason":null,"facts":*self.facts.lock().unwrap(),"required_actors":[],"pending_requests":[],"topology_turns":input["drama"]["topology_turns"].as_array().into_iter().flatten().map(|t|serde_json::json!({"turn":t["turn"],"scenes":[],"structures":if self.repeat_topology {serde_json::json!([{"kind":"independent_environment","participants":["巧克力"],"initiators":["巧克力"],"matter":input["committed_turns"].as_array().unwrap().iter().find(|entry|entry["turn"] == t["turn"]).unwrap()["narrative"]}])} else {serde_json::json!([])}})).collect::<Vec<_>>()});
            let mut fields = assessment.as_object().unwrap().clone();
            fields.insert(
                "appearances".into(),
                serde_json::json!(
                    input["drama"]["appearance_turns"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|t| serde_json::json!({"turn":t["turn"],"facets":[]}))
                        .collect::<Vec<_>>()
                ),
            );
            fields.retain(|key, _| r.schema["properties"].get(key).is_some());
            Ok(output(serde_json::Value::Object(fields)))
        })
    }
}
fn endpoint_prompts() -> PromptConfig {
    let mut p = prompts();
    let production = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    p.planner = production.planner;
    p.drama_designer = production.drama_designer;
    p.drama_designer
        .as_mut()
        .unwrap()
        .intervention
        .activity_coupling
        .enabled = false;
    // Existing fixtures exercise the pre-review pipeline; review regressions opt in below.
    p.drama_designer
        .as_mut()
        .unwrap()
        .event_designer
        .opening_review_enabled = false;
    p.drama_designer.as_mut().unwrap().turn_pressure = 12.0;
    // Most endpoint fixtures do not exercise characterization applicability.
    p.drama_designer.as_mut().unwrap().characterizations.enabled = false;
    // These endpoint-only regressions deliberately avoid the opt-in creative call.
    for f in &mut p.drama_designer.as_mut().unwrap().facets {
        f.impact = nekos::domain::drama::Impact::SingleOrMultiBeat;
        f.profiles
            .retain(|p| p.scale == nekos::domain::drama::realization::Scale::SingleBeat);
    }
    p.drama_designer
        .as_mut()
        .unwrap()
        .facets
        .retain(|f| !f.profiles.is_empty());
    p
}

/// Seed committed comparison turns without allocating drama during fixture setup.
async fn warmup_drama(
    storage: &Storage,
    session: &nekos::contracts::persistence::Session,
) -> nekos::contracts::persistence::Session {
    let mut warmup = endpoint_prompts();
    let config = warmup.drama_designer.as_mut().unwrap();
    config.turn_pressure = 0.0;
    config.minute_cap = 0.0;
    config.intervention.persona_pressure = 0.0;
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(3),
        FakeCorrector::passing(3),
        warmup,
    )
    .unwrap()
    .with_planner(Arc::new(EndpointClient::default()));
    for turn in 0..3 {
        runtime
            .run_turn(&session.id, "", Some(&format!("warmup-{turn}")))
            .await
            .unwrap();
    }
    let current = storage.get_session(&session.id).await.unwrap();
    assert!(
        Repository::new(storage)
            .world_state(&current)
            .await
            .unwrap()
            .drama
            .unwrap()
            .history
            .is_empty()
    );
    current
}

#[derive(Clone, Default)]
struct CreativeClient {
    ready: Option<Arc<Barrier>>,
    calls: Arc<Mutex<Vec<serde_json::Value>>>,
    empty: bool,
    slow: bool,
}
impl nekos::inference::types::StructuredClient for CreativeClient {
    fn cache_identity(&self) -> Option<String> {
        Some("creative-fixture-v1".into())
    }
    fn model_name(&self) -> &'static str {
        "creative-fixture"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete<'a>(
        &'a self,
        r: &'a nekos::inference::types::StructuredRequest,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<ModelOutput<serde_json::Value>>> + Send + 'a>>
    {
        Box::pin(async move {
            if let Some(ready) = &self.ready {
                ready.wait().await;
            }
            if self.slow {
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            }
            let input: serde_json::Value = serde_json::from_str(&r.input.text())?;
            self.calls.lock().unwrap().push(input.clone());
            let value = if input["phase"] == "setups" {
                serde_json::json!({"events": input["task"].as_array().unwrap().iter().map(|e| serde_json::json!({"event_id":e["id"],"candidates":[{
                    "detail":"巧克力收好贝壳挂件", "existing_evidence":null, "future_direction":"向大家展示挂件", "earliest_time":null,
                    "required_conditions":["挂件已收好"], "invalidating_conditions":["挂件丢失"]
                }]})).collect::<Vec<_>>()})
            } else {
                let mut selected: Vec<_> = input["task"]["episode"]["selections"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|s| s["realization"]["scale"] == "multi_beat")
                    .map(|s| s["actor"].clone())
                    .collect();
                if input["phase"] == "payoff" {
                    selected = vec![serde_json::json!("巧克力")];
                }
                serde_json::json!({"candidates": if self.empty { vec![] } else {
                    (0..5).map(|n| serde_json::json!({"beginning":format!("开端{n}：巧克力开始寻找一件喜欢的小物"),"new_details":[format!("相容细节{n}")],
                        "actors":input["foreground"],"selection_actors":selected,"unresolved":"尚待展开的行动"})).collect::<Vec<_>>()
                }})
            };
            Ok(output(value))
        })
    }
}
fn event_prompts() -> PromptConfig {
    let mut p = endpoint_prompts();
    let original = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    p.drama_designer.as_mut().unwrap().facets = original.drama_designer.unwrap().facets;
    for f in &mut p.drama_designer.as_mut().unwrap().facets {
        f.profiles
            .retain(|p| p.scale == nekos::domain::drama::realization::Scale::MultiBeat);
    }
    p
}
#[tokio::test]
async fn event_preparation_replays_across_writer_failure_and_fork_inherits_slots() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "海滩", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let planner = EndpointClient::default();
    let creator = CreativeClient::default();
    let mut config = event_prompts();
    // This replay fixture needs a quiet next turn; production cooldown is now zero.
    config
        .drama_designer
        .as_mut()
        .unwrap()
        .intervention
        .cooldown_turns = 2;
    let initial = Repository::new(&storage)
        .world_state(&session)
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::new(vec![Err(Error::InvalidModelOutput("writer failed".into()))]),
        FakeCorrector::passing(1),
        config.clone(),
    )
    .unwrap()
    .with_planner(Arc::new(planner.clone()))
    .with_event_designer(Arc::new(creator.clone()));
    assert!(
        runtime
            .run_turn(&session.id, "", Some("fail"))
            .await
            .is_err()
    );
    assert_eq!(
        Repository::new(&storage)
            .world_state(&session)
            .await
            .unwrap(),
        initial
    );
    assert_eq!(creator.calls.lock().unwrap().len(), 1);
    let writer = FakeWriter::successful(2);
    let received_inputs = writer.writes.clone();
    let runtime = Orchestrator::new(storage.clone(), writer, FakeCorrector::passing(2), config)
        .unwrap()
        .with_planner(Arc::new(planner.clone()))
        .with_event_designer(Arc::new(creator.clone()));
    let first = runtime
        .run_turn(&session.id, "", Some("retry"))
        .await
        .unwrap();
    let second = runtime
        .run_turn(&session.id, "继续", Some("next"))
        .await
        .unwrap();
    assert_eq!(creator.calls.lock().unwrap().len(), 1);
    assert_eq!(planner.calls.lock().unwrap().len(), 10);
    let state = Repository::new(&storage)
        .world_state(&storage.get_session(&session.id).await.unwrap())
        .await
        .unwrap();
    assert!(
        state.drama.as_ref().unwrap().directions[0]
            .opening
            .is_some()
    );
    assert!(state.drama.as_ref().unwrap().creative.events.is_empty()); // Proposal did not become a fact.
    let writer_input = received_inputs.lock().unwrap()[0].clone();
    assert!(writer_input.contains("realization"));
    assert!(!writer_input.contains("scale_weight"));
    assert!(!writer_input.contains("relation_weight"));
    assert!(!writer_input.contains("persona_facets\":\"mostly_"));
    assert!(writer_input.contains("开端"));
    assert!(!writer_input.contains("相容细节4") || !writer_input.contains("相容细节3")); // Only selected candidate.
    let fork = Repository::new(&storage)
        .fork_before_with_world(&session.id, &second.turn_id)
        .await
        .unwrap();
    let mut boundary = storage.get_session(&session.id).await.unwrap();
    boundary.last_turn_id = Some(first.turn_id);
    assert_eq!(
        Repository::new(&storage).world_state(&fork).await.unwrap(),
        Repository::new(&storage)
            .world_state(&boundary)
            .await
            .unwrap()
    );
}
#[tokio::test]
async fn no_opening_candidates_keeps_pressure_and_allocation_history_untouched() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let creator = CreativeClient {
        empty: true,
        ..Default::default()
    };
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        event_prompts(),
    )
    .unwrap()
    .with_planner(Arc::new(EndpointClient::default()))
    .with_event_designer(Arc::new(creator));
    runtime
        .run_turn(&session.id, "", Some("one"))
        .await
        .unwrap();
    let state = Repository::new(&storage)
        .world_state(&storage.get_session(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert!((state.pressure - 14.2).abs() < f64::EPSILON);
    assert!(state.history.is_empty());
    assert!(state.facet_history.is_empty());
    assert!(state.missed_facets.is_empty());
    assert!(state.directions.is_empty());
    assert!(state.pending_allocation.is_none());
}
#[tokio::test]
async fn creative_timeout_does_not_commit_world_or_consume_draws() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let before = Repository::new(&storage)
        .world_state(&session)
        .await
        .unwrap();
    let mut p = event_prompts();
    p.drama_designer
        .as_mut()
        .unwrap()
        .event_designer
        .timeout_seconds = 1;
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        p,
    )
    .unwrap()
    .with_planner(Arc::new(EndpointClient::default()))
    .with_event_designer(Arc::new(CreativeClient {
        slow: true,
        ..Default::default()
    }));
    assert!(matches!(
        runtime.run_turn(&session.id, "", Some("timeout")).await,
        Err(Error::RequestTimeout(_))
    ));
    assert_eq!(
        Repository::new(&storage)
            .world_state(&session)
            .await
            .unwrap(),
        before
    );
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 3);
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn actual_event_close_setup_establishment_and_priority_payoff_use_final_text() {
    use nekos::domain::drama::events::*;
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let planner = EndpointClient::default();
    let creator = CreativeClient::default();
    let mut p = endpoint_prompts();
    p.drama_designer.as_mut().unwrap().turn_pressure = 0.0;
    p.drama_designer.as_mut().unwrap().minute_cap = 0.0;
    let writer = FakeWriter::new(vec![
        Ok(draft(1, "巧克力：发现贝壳了，我想做挂件。")),
        Ok(draft(1, "红豆：挂件做好了。")),
        Ok(draft(1, "巧克力：我把挂件收好了。")),
        Ok(draft(1, "巧克力：大家看看我的挂件！")),
        Ok(draft(1, "香草：看到了，很好看。")),
    ]);
    let received_inputs = writer.writes.clone();
    let runtime = Orchestrator::new(storage.clone(), writer, FakeCorrector::passing(5), p)
        .unwrap()
        .with_planner(Arc::new(planner.clone()))
        .with_event_designer(Arc::new(creator.clone()));
    runtime
        .run_turn(&session.id, "", Some("start"))
        .await
        .unwrap();
    let cite = |turn| Citation { turn };
    let mut actual = ActualEvent {
        id: "shell-event".into(),
        source_direction: None,
        actors: vec!["巧克力".into(), "红豆".into()],
        cause: "发现贝壳".into(),
        matter: "做挂件".into(),
        changes: vec![],
        unresolved: vec!["制作挂件".into()],
        player_dependency: None,
        status: EventStatus::Active,
        evidence: vec![cite(1)],
    };
    planner.facts.lock().unwrap().events = vec![actual.clone()];
    runtime
        .run_turn(&session.id, "", Some("finish"))
        .await
        .unwrap();
    actual.status = EventStatus::Completed;
    actual.unresolved.clear();
    actual.changes.push("挂件做好".into());
    actual.evidence.push(cite(2));
    planner.facts.lock().unwrap().events.clear();
    planner.facts.lock().unwrap().event_updates = vec![actual.into()];
    runtime
        .run_turn(&session.id, "", Some("setup"))
        .await
        .unwrap();
    let state = Repository::new(&storage)
        .world_state(&storage.get_session(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert_eq!(state.creative.hooks[0].status, HookStatus::Proposed);
    assert!(state.creative.events[0].source_direction.is_none()); // Spontaneous Writer event.
    assert_eq!(creator.calls.lock().unwrap().len(), 1);
    assert!(received_inputs.lock().unwrap()[2].contains("optional_setups"));
    let id = state.creative.hooks[0].id.clone();
    planner.facts.lock().unwrap().events.clear();
    planner.facts.lock().unwrap().event_updates.clear();
    planner.facts.lock().unwrap().hooks = vec![HookReview {
        id: id.clone(),
        status: HookStatus::Ready,
        evidence: vec![cite(3)],
        reason: "挂件已收好，可以展示".into(),
    }];
    runtime
        .run_turn(&session.id, "", Some("payoff"))
        .await
        .unwrap();
    assert_eq!(creator.calls.lock().unwrap().len(), 2);
    assert_eq!(creator.calls.lock().unwrap()[1]["phase"], "payoff");
    let state = Repository::new(&storage)
        .world_state(&storage.get_session(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert!(state.history.is_empty()); // Priority payoff is not a facet allocation.
    assert_eq!(state.creative.selected_payoff.as_ref(), Some(&id));
    assert_eq!(
        state
            .creative
            .payoff_opening
            .as_ref()
            .unwrap()
            .selection_actors,
        vec!["巧克力"]
    );
    assert_eq!(state.creative.hooks[0].status, HookStatus::Ready); // No uncommitted success.
    assert!(received_inputs.lock().unwrap()[3].contains("payoff_opening"));
    planner.facts.lock().unwrap().hooks = vec![HookReview {
        id,
        status: HookStatus::Recovered,
        evidence: vec![cite(3), cite(4)],
        reason: "已经实际展示".into(),
    }];
    runtime
        .run_turn(&session.id, "", Some("record"))
        .await
        .unwrap();
    let state = Repository::new(&storage)
        .world_state(&storage.get_session(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert_eq!(state.creative.hooks[0].status, HookStatus::Recovered);
    assert_eq!(creator.calls.lock().unwrap().len(), 2);
    assert_eq!(planner.calls.lock().unwrap().len(), 22);
}
#[tokio::test]
async fn v10_endpoint_replay_commit_fork_and_incremental_markers() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let initial = Repository::new(&storage)
        .world_state(&session)
        .await
        .unwrap();
    let planner = EndpointClient::default();
    let mut config = endpoint_prompts();
    // This replay fixture needs a quiet next turn; production cooldown is now zero.
    config
        .drama_designer
        .as_mut()
        .unwrap()
        .intervention
        .cooldown_turns = 2;
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::new(vec![Err(Error::InvalidModelOutput("writer failed".into()))]),
        FakeCorrector::passing(1),
        config.clone(),
    )
    .unwrap()
    .with_planner(Arc::new(planner.clone()));
    assert!(
        runtime
            .run_turn(&session.id, "", Some("failed"))
            .await
            .is_err()
    );
    assert_eq!(
        Repository::new(&storage)
            .world_state(&session)
            .await
            .unwrap(),
        initial
    );
    assert_eq!(planner.calls.lock().unwrap().len(), 5);
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(2),
        FakeCorrector::passing(2),
        config,
    )
    .unwrap()
    .with_planner(Arc::new(planner.clone()));
    let first = runtime
        .run_turn(&session.id, "", Some("first"))
        .await
        .unwrap();
    assert_eq!(planner.calls.lock().unwrap().len(), 5);
    let state = Repository::new(&storage)
        .world_state(&storage.get_session(&session.id).await.unwrap())
        .await
        .unwrap();
    assert!(!state.drama.as_ref().unwrap().directions.is_empty());
    let second = runtime
        .run_turn(&session.id, "继续", Some("second"))
        .await
        .unwrap();
    let next_state = Repository::new(&storage)
        .world_state(&storage.get_session(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert!(next_state.directions.is_empty());
    assert_eq!(next_state.history.len(), 1);
    assert_eq!(next_state.ended[0].exit, ExitKind::Superseded);
    let markers = storage
        .history_from_head(Some(second.turn_id.clone()), Some(first.turn_id.clone()))
        .await
        .unwrap();
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0].id, second.turn_id);
    assert!(
        storage
            .history_from_head(Some(second.turn_id.clone()), Some(second.turn_id.clone()))
            .await
            .unwrap()
            .is_empty()
    );
    let fork = Repository::new(&storage)
        .fork_before_with_world(&session.id, &second.turn_id)
        .await
        .unwrap();
    assert_eq!(
        Repository::new(&storage).world_state(&fork).await.unwrap(),
        state
    );
    let markers = storage
        .history_from_head(fork.last_turn_id.clone(), None)
        .await
        .unwrap();
    assert_eq!(markers.len(), 4);
    assert_eq!(markers.last().unwrap().id, first.turn_id);
}
#[tokio::test]
#[allow(clippy::similar_names)]
async fn v10_endpoint_repairs_atomically_and_audits_from_jump_endpoint() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let planner = EndpointClient {
        invalid: true,
        ..Default::default()
    };
    let writer = FakeWriter::successful(1);
    let writes = writer.writes.clone();
    let runtime = Orchestrator::new(
        storage.clone(),
        writer,
        FakeCorrector::passing(1),
        endpoint_prompts(),
    )
    .unwrap()
    .with_planner(Arc::new(planner.clone()));
    let turn = runtime.run_turn(&session.id, "跳时", None).await.unwrap();
    assert_eq!(planner.calls.lock().unwrap().len(), 5);
    assert_eq!(
        nekos::domain::world::timestamp(&turn.end_time).unwrap(),
        nekos::domain::world::timestamp("2026-09-03T14:01:00+09:00").unwrap()
    );
    assert!(writes.lock().unwrap()[0].contains("narrative_start_time"));
    let stages = storage
        .stages(&storage.attempts(&session.id).await.unwrap()[0].id)
        .await
        .unwrap();
    assert!(
        stages
            .iter()
            .any(|s| s.stage == "background_update_invalid")
    );
}
#[tokio::test]
async fn existing_v10_snapshots_are_rejected_without_rewriting_them() {
    let (dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let db = tokio_rusqlite::rusqlite::Connection::open(dir.path().join("world.sqlite3")).unwrap();
    let legacy = serde_json::json!({"version":1,"background":{"actors":{},"foreground":[]},"drama_v2":nekos::domain::drama::InterventionState::default(),"drama":null,"activities":[],"draws":[],"events":[],"focus_history":[],"through_time":null,"observed_through_turn_id":null});
    db.execute(
        "UPDATE initial_documents SET payload_json=?1 WHERE session_id=?2 AND kind='nekos.world'",
        tokio_rusqlite::rusqlite::params![legacy.to_string(), session.id],
    )
    .unwrap();
    assert!(matches!(
        Repository::new(&storage).world_state(&session).await,
        Err(Error::IncompatibleWorldState)
    ));
    let mut legacy = legacy;
    legacy["background"] = serde_json::Value::Null;
    db.execute(
        "UPDATE initial_documents SET payload_json=?1 WHERE session_id=?2 AND kind='nekos.world'",
        tokio_rusqlite::rusqlite::params![legacy.to_string(), session.id],
    )
    .unwrap();
    assert!(matches!(
        Repository::new(&storage).world_state(&session).await,
        Err(Error::IncompatibleWorldState)
    ));
}

#[tokio::test]
async fn schema_errors_use_the_same_bounded_repair_path() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let planner = EndpointClient {
        malformed: true,
        ..Default::default()
    };
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        endpoint_prompts(),
    )
    .unwrap()
    .with_planner(Arc::new(planner.clone()));
    runtime.run_turn(&session.id, "", None).await.unwrap();
    assert_eq!(planner.calls.lock().unwrap().len(), 8);
    let stages = storage
        .stages(&storage.attempts(&session.id).await.unwrap()[0].id)
        .await
        .unwrap();
    assert!(
        stages
            .iter()
            .any(|s| s.stage == "background_update_validation_error"
                && s.output.contains("schema mismatch"))
    );
}

#[tokio::test]
async fn exhausted_endpoint_repairs_commit_no_world_or_writer_state() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let before = Repository::new(&storage)
        .world_state(&session)
        .await
        .unwrap();
    let planner = EndpointClient {
        invalid: true,
        persistent_invalid: true,
        ..Default::default()
    };
    let writer = FakeWriter::successful(1);
    let generated = writer.writes.clone();
    let runtime = Orchestrator::new(
        storage.clone(),
        writer,
        FakeCorrector::passing(1),
        endpoint_prompts(),
    )
    .unwrap()
    .with_planner(Arc::new(planner.clone()));
    assert!(runtime.run_turn(&session.id, "", None).await.is_err());
    assert_eq!(planner.calls.lock().unwrap().len(), 6);
    assert!(generated.lock().unwrap().is_empty());
    assert_eq!(
        Repository::new(&storage)
            .world_state(&storage.get_session(&session.id).await.unwrap())
            .await
            .unwrap(),
        before
    );
    assert!(storage.history(&session.id).await.unwrap().is_empty());
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    assert_eq!(attempt.status, "failed");
    assert_eq!(
        storage
            .stages(&attempt.id)
            .await
            .unwrap()
            .iter()
            .filter(|s| s.stage == "background_update_invalid")
            .count(),
        3
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn topology_adjustments_replay_after_failure_and_fork_with_world_boundary() {
    let (dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let before = Repository::new(&storage)
        .world_state(&session)
        .await
        .unwrap();
    let planner = EndpointClient {
        repeat_topology: true,
        ..Default::default()
    };
    // Backfill identifies the existing committed comparison turns; no new facts are invented.
    // Warmup saved empty recognitions, so make a branch-compatible initial recognition fixture.
    let mut prepared = before.clone();
    let committed = Repository::new(&storage)
        .load_context(&session.id)
        .await
        .unwrap()
        .transcript;
    let topology = prepared.drama.as_mut().unwrap();
    let through = topology.topology.through;
    topology.topology.turns = committed
        .iter()
        .filter(|t| t.turn.turn_sequence as usize <= through)
        .map(|t| nekos::domain::drama::topology::Turn {
            turn: t.turn.turn_sequence as usize,
            scenes: vec![],
            structures: vec![nekos::domain::drama::topology::Structure {
                kind: nekos::domain::drama::topology::Kind::IndependentEnvironment,
                participants: vec!["巧克力".into()],
                initiators: vec!["巧克力".into()],
                matter: t.narrative.clone(),
                shortest: None,
                longest: None,
                duration_basis: None,
                since: None,
            }],
        })
        .collect();
    // Exercise real storage/prepare/replay, using the actual snapshot table at this boundary.
    let db = tokio_rusqlite::rusqlite::Connection::open(dir.path().join("world.sqlite3")).unwrap();
    db.execute(
        "UPDATE commit_documents SET payload_json=?1 WHERE turn_id=?2 AND kind='nekos.world'",
        tokio_rusqlite::rusqlite::params![
            serde_json::to_string(&prepared).unwrap(),
            session.last_turn_id
        ],
    )
    .unwrap();
    let config = endpoint_prompts();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::new(vec![Err(Error::InvalidModelOutput("writer failed".into()))]),
        FakeCorrector::passing(1),
        config.clone(),
    )
    .unwrap()
    .with_planner(Arc::new(planner.clone()));
    assert!(
        runtime
            .run_turn(&session.id, "", Some("topology-fail"))
            .await
            .is_err()
    );
    assert_eq!(
        Repository::new(&storage)
            .world_state(&session)
            .await
            .unwrap(),
        prepared
    );
    let writer = FakeWriter::successful(2);
    let received_inputs = writer.writes.clone();
    let runtime = Orchestrator::new(storage.clone(), writer, FakeCorrector::passing(2), config)
        .unwrap()
        .with_planner(Arc::new(planner.clone()));
    let first = runtime
        .run_turn(&session.id, "", Some("topology-retry"))
        .await
        .unwrap();
    assert_eq!(planner.calls.lock().unwrap().len(), 5);
    assert!(received_inputs.lock().unwrap()[0].contains("topology_adjustments"));
    let boundary = Repository::new(&storage)
        .world_state(&storage.get_session(&session.id).await.unwrap())
        .await
        .unwrap();
    assert_eq!(
        boundary.background.foreground,
        prepared.background.foreground
    );
    assert_eq!(
        boundary.drama.as_ref().unwrap().topology.adjustments.len(),
        1
    );
    let second = runtime
        .run_turn(&session.id, "", Some("topology-next"))
        .await
        .unwrap();
    let fork = Repository::new(&storage)
        .fork_before_with_world(&session.id, &second.turn_id)
        .await
        .unwrap();
    assert_eq!(
        Repository::new(&storage).world_state(&fork).await.unwrap(),
        boundary
    );
    assert_eq!(fork.last_turn_id.as_deref(), Some(first.turn_id.as_str()));
}

#[tokio::test]
async fn planner_lanes_start_concurrently_and_only_invalid_lane_retries() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let planner = EndpointClient {
        ready: Some(Arc::new(Barrier::new(4))),
        invalid: true,
        ..Default::default()
    };
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        endpoint_prompts(),
    )
    .unwrap()
    .with_planner(Arc::new(planner.clone()));
    tokio::time::timeout(
        std::time::Duration::from_secs(3),
        runtime.run_turn(&session.id, "", Some("parallel")),
    )
    .await
    .unwrap()
    .unwrap();
    let calls = planner.calls.lock().unwrap();
    assert_eq!(calls.len(), 5);
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.contains("protocol_correction"))
            .count(),
        1
    );
    assert_eq!(
        calls
            .iter()
            .filter(|c| {
                serde_json::from_str::<serde_json::Value>(c).unwrap()["phase"]
                    .as_str()
                    .is_some_and(|p| p.starts_with("drama_"))
            })
            .count(),
        3
    );
}

#[tokio::test]
async fn recognition_repairs_only_its_own_contract_and_preserves_siblings() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let planner = EndpointClient {
        ready: Some(Arc::new(Barrier::new(4))),
        invalid_component: Some("drama_interaction"),
        ..Default::default()
    };
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        endpoint_prompts(),
    )
    .unwrap()
    .with_planner(Arc::new(planner.clone()));
    tokio::time::timeout(
        std::time::Duration::from_secs(3),
        runtime.run_turn(&session.id, "", Some("recognition-repair")),
    )
    .await
    .unwrap()
    .unwrap();
    {
        let calls = planner.calls.lock().unwrap();
        assert_eq!(calls.len(), 5);
        let repairs: Vec<serde_json::Value> = calls
            .iter()
            .map(|s| serde_json::from_str(s).unwrap())
            .filter(|v: &serde_json::Value| v.get("protocol_correction").is_some())
            .collect();
        assert_eq!(repairs.len(), 1);
        assert_eq!(repairs[0]["phase"], "drama_interaction");
        assert!(repairs[0]["drama"].get("catalog").is_none());
    }
    let stages = storage
        .stages(&storage.attempts(&session.id).await.unwrap()[0].id)
        .await
        .unwrap();
    assert!(
        stages
            .iter()
            .any(|s| s.stage == "drama_interaction_validation_error")
    );
    assert_eq!(
        stages.iter().filter(|s| s.stage == "drama_persona").count(),
        1
    );
    assert_eq!(
        stages.iter().filter(|s| s.stage == "drama_events").count(),
        1
    );
}

#[tokio::test]
async fn failed_recognition_keeps_sibling_preparations_without_committing_world() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let before = Repository::new(&storage)
        .world_state(&session)
        .await
        .unwrap();
    let planner = EndpointClient {
        invalid_component: Some("drama_interaction"),
        persistent_invalid: true,
        ..Default::default()
    };
    let writer = FakeWriter::successful(1);
    let received_inputs = writer.writes.clone();
    let runtime = Orchestrator::new(
        storage.clone(),
        writer,
        FakeCorrector::passing(1),
        endpoint_prompts(),
    )
    .unwrap()
    .with_planner(Arc::new(planner.clone()));
    assert!(
        runtime
            .run_turn(&session.id, "", Some("bad-interaction"))
            .await
            .is_err()
    );
    assert_eq!(
        Repository::new(&storage)
            .world_state(&session)
            .await
            .unwrap(),
        before
    );
    assert!(received_inputs.lock().unwrap().is_empty());
    let stages = storage
        .stages(&storage.attempts(&session.id).await.unwrap()[0].id)
        .await
        .unwrap();
    assert!(stages.iter().any(|s| s.stage == "drama_persona"));
    assert!(stages.iter().any(|s| s.stage == "drama_events"));
    let retry = EndpointClient::default();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        endpoint_prompts(),
    )
    .unwrap()
    .with_planner(Arc::new(retry.clone()));
    runtime
        .run_turn(&session.id, "", Some("retry-interaction"))
        .await
        .unwrap();
    let calls = retry.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&calls[0]).unwrap()["phase"],
        "drama_interaction"
    );
}

#[tokio::test]
async fn designer_setups_and_opening_run_concurrently() {
    use nekos::domain::drama::events::{ActualEvent, Citation, EventStatus};
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let planner = EndpointClient::default();
    planner.facts.lock().unwrap().events = vec![ActualEvent {
        id: "closed-shell".into(),
        source_direction: None,
        actors: vec!["巧克力".into()],
        cause: "发现贝壳".into(),
        matter: "收好贝壳".into(),
        changes: vec!["挂件收好了".into()],
        unresolved: vec![],
        player_dependency: None,
        status: EventStatus::Completed,
        evidence: vec![Citation { turn: 3 }],
    }];
    let creator = CreativeClient {
        ready: Some(Arc::new(Barrier::new(2))),
        ..Default::default()
    };
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        event_prompts(),
    )
    .unwrap()
    .with_planner(Arc::new(planner))
    .with_event_designer(Arc::new(creator.clone()));
    tokio::time::timeout(
        std::time::Duration::from_secs(3),
        runtime.run_turn(&session.id, "", Some("parallel-designer")),
    )
    .await
    .unwrap()
    .unwrap();
    let calls = creator.calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert!(calls.iter().any(|c| c["phase"] == "setups"));
    assert!(calls.iter().any(|c| c["phase"] == "opening"));
}

#[tokio::test]
async fn background_override_routes_repairs_independently_from_drama() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "海滩", "嘉祥")
        .await
        .unwrap();
    let background = EndpointClient {
        invalid: true,
        ..EndpointClient::default()
    };
    let recognition = EndpointClient::default();
    let runtime = Orchestrator::new(
        storage,
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        endpoint_prompts(),
    )
    .unwrap()
    .with_planner(Arc::new(recognition.clone()))
    .with_background_planner(Arc::new(background.clone()));
    runtime
        .run_turn(&session.id, "继续", Some("split-planner"))
        .await
        .unwrap();
    let background_calls = background.calls.lock().unwrap();
    assert_eq!(background_calls.len(), 2);
    assert!(
        background_calls
            .iter()
            .all(|s| serde_json::from_str::<serde_json::Value>(s).unwrap()["phase"] == "update")
    );
    assert!(background_calls[1].contains("protocol_correction"));
    let recognition_calls = recognition.calls.lock().unwrap();
    assert_eq!(recognition_calls.len(), 3);
    assert!(recognition_calls.iter().all(|call| {
        serde_json::from_str::<serde_json::Value>(call).unwrap()["phase"]
            .as_str()
            .unwrap()
            .starts_with("drama_")
    }));
}

#[tokio::test]
async fn assessment_override_routes_persona_events_and_repairs_to_selected_model() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let ready = Arc::new(Barrier::new(4));
    let interaction = EndpointClient {
        model: Some("interaction-model"),
        ready: Some(ready.clone()),
        ..Default::default()
    };
    let assessment = EndpointClient {
        model: Some("assessment-model"),
        ready: Some(ready),
        invalid_component: Some("drama_persona"),
        ..Default::default()
    };
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        endpoint_prompts(),
    )
    .unwrap()
    .with_planner(Arc::new(interaction.clone()))
    .with_drama_assessment(Arc::new(assessment.clone()));
    tokio::time::timeout(
        std::time::Duration::from_secs(3),
        runtime.run_turn(&session.id, "继续", Some("assessment-routing")),
    )
    .await
    .unwrap()
    .unwrap();
    let phases = |client: &EndpointClient| -> Vec<serde_json::Value> {
        client
            .calls
            .lock()
            .unwrap()
            .iter()
            .map(|call| serde_json::from_str::<serde_json::Value>(call).unwrap())
            .collect()
    };
    let calls = phases(&interaction);
    assert_eq!(calls.len(), 2);
    assert!(
        calls
            .iter()
            .all(|call| matches!(call["phase"].as_str(), Some("update" | "drama_interaction")))
    );
    let calls = phases(&assessment);
    assert_eq!(calls.len(), 3);
    assert!(calls.iter().all(|call| matches!(
        call["phase"].as_str(),
        Some("drama_persona" | "drama_events")
    )));
    assert!(
        calls
            .iter()
            .any(|call| call["phase"] == "drama_persona"
                && call.get("protocol_correction").is_some())
    );
    let stages = storage
        .stages(&storage.attempts(&session.id).await.unwrap()[0].id)
        .await
        .unwrap();
    for stage in stages.iter().filter(|s| {
        matches!(
            s.stage.as_str(),
            "drama_persona" | "drama_events" | "drama_persona_repair"
        )
    }) {
        assert_eq!(stage.model, "assessment-model");
    }
}

#[tokio::test]
async fn persona_override_routes_only_persona_and_its_repairs() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let ready = Arc::new(Barrier::new(4));
    let interaction = EndpointClient {
        model: Some("interaction-model"),
        ready: Some(ready.clone()),
        ..Default::default()
    };
    let assessment = EndpointClient {
        model: Some("assessment-model"),
        ready: Some(ready.clone()),
        ..Default::default()
    };
    let persona = EndpointClient {
        model: Some("persona-model"),
        ready: Some(ready),
        invalid_component: Some("drama_persona"),
        ..Default::default()
    };
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        endpoint_prompts(),
    )
    .unwrap()
    .with_planner(Arc::new(interaction.clone()))
    .with_drama_assessment(Arc::new(assessment.clone()))
    .with_persona(Arc::new(persona.clone()));
    tokio::time::timeout(
        std::time::Duration::from_secs(3),
        runtime.run_turn(&session.id, "继续", Some("persona-routing")),
    )
    .await
    .unwrap()
    .unwrap();
    let phases = |client: &EndpointClient| -> Vec<serde_json::Value> {
        client
            .calls
            .lock()
            .unwrap()
            .iter()
            .map(|call| serde_json::from_str::<serde_json::Value>(call).unwrap())
            .collect()
    };
    let calls = phases(&interaction);
    assert_eq!(calls.len(), 2);
    assert!(
        calls
            .iter()
            .all(|call| matches!(call["phase"].as_str(), Some("update" | "drama_interaction")))
    );
    let calls = phases(&assessment);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["phase"], "drama_events");
    let calls = phases(&persona);
    assert_eq!(calls.len(), 2);
    assert!(calls.iter().all(|call| call["phase"] == "drama_persona"));
    assert!(
        calls
            .iter()
            .any(|call| call.get("protocol_correction").is_some())
    );
    let stages = storage
        .stages(&storage.attempts(&session.id).await.unwrap()[0].id)
        .await
        .unwrap();
    for stage in stages.iter().filter(|s| {
        matches!(
            s.stage.as_str(),
            "drama_persona" | "drama_events" | "drama_persona_repair"
        )
    }) {
        assert_eq!(
            stage.model,
            if stage.stage == "drama_events" {
                "assessment-model"
            } else {
                "persona-model"
            }
        );
    }
}

/// Semantic recognition is stubbed here; production classification uses the audit model.
#[derive(Clone, PartialEq)]
struct CapturedAudit {
    instructions: String,
    question: String,
    fixed: Vec<ModelContent>,
    kind: nekos::inference::ContextKind,
}
struct VoiceCorrector {
    inner: FakeCorrector,
    stable_scopes: Arc<Mutex<Vec<CapturedAudit>>>,
}
impl CorrectorClient for VoiceCorrector {
    fn model_name(&self) -> &'static str {
        "voice-test-corrector"
    }
    async fn audit_task(
        &self,
        task: AuditTask,
        instructions: &str,
        question: &str,
        context: &LogicalContext,
    ) -> Result<CorrectorOutput<AuditResult>> {
        let mut output = self
            .inner
            .audit_task(task, instructions, question, context)
            .await?;
        if task == AuditTask::Character {
            self.stable_scopes.lock().unwrap().push(CapturedAudit {
                instructions: instructions.into(),
                question: question.into(),
                fixed: context.fixed.clone(),
                kind: context.kind,
            });
            if let Some((_, data)) = context
                .input
                .text()
                .rsplit_once(nekos::domain::voice_monitor::INPUT_MARKER)
            {
                use nekos::domain::voice_monitor::{Assessment, Detection, HistoricalDetection};
                let value: serde_json::Value = serde_json::from_str(data).unwrap();
                let detect = |text: &str| Detection {
                    technical: text.contains("机能"),
                    evidence: if text.contains("机能") {
                        text.into()
                    } else {
                        String::new()
                    },
                };
                output.value.voice_style = Some(Assessment {
                    history: value["history"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|row| HistoricalDetection {
                            turn: row["turn"].as_u64().unwrap(),
                            utterance: row["utterance"].as_u64().unwrap() as usize,
                            detection: detect(row["text"].as_str().unwrap()),
                        })
                        .collect(),
                    candidate: detect(value["candidate"].as_str().unwrap()),
                });
            }
        }
        Ok(output)
    }
    async fn verify_context(
        &self,
        instructions: &str,
        question: &str,
        context: &LogicalContext,
    ) -> Result<CorrectorOutput<VerificationResult>> {
        self.inner
            .verify_context(instructions, question, context)
            .await
    }
}

#[tokio::test]
async fn voice_monitor_revises_repetition_and_keeps_audit_configuration_stable() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let mut config = prompts();
    let production = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    assert!(production.writer.expression_styles.is_none());
    config.corrector = production.corrector;
    config.corrector.balance = None;
    // Force the second draw to reject without relying on a random session ID.
    config
        .corrector
        .voice_monitor
        .as_mut()
        .unwrap()
        .rejection_step = 1.0;
    let writer = FakeWriter::new(vec![
        Ok(draft(1, "香草：机能停止。")),
        Ok(draft(1, "香草：机能停止。")),
        Ok(draft(1, "香草：我想再待一会儿。")),
        Ok(draft(1, "香草：暖和。")),
    ]);
    let captured_inputs = writer.writes.clone();
    let corrector = FakeCorrector::passing(4);
    corrector
        .verification
        .lock()
        .unwrap()
        .push_back(Ok(VerificationResult {
            proposal_rejections: Vec::new(),
            passed: true,
            review: "通过。".into(),
        }));
    let stable_scopes = Arc::new(Mutex::new(Vec::new()));
    let runtime = Orchestrator::new(
        storage.clone(),
        writer,
        VoiceCorrector {
            inner: corrector,
            stable_scopes: stable_scopes.clone(),
        },
        config,
    )
    .unwrap();
    for i in 0..3 {
        runtime
            .run_turn(&session.id, "摸摸头", Some(&format!("voice-{i}")))
            .await
            .unwrap();
    }
    let history = storage.history(&session.id).await.unwrap();
    assert_eq!(history.len(), 3);
    let scopes = stable_scopes.lock().unwrap().clone();
    assert_eq!(scopes.len(), 3);
    assert!(scopes.windows(2).all(|pair| pair[0] == pair[1]));
    assert!(scopes.iter().all(|s| !s.question.contains("机能停止。")));
    let captured_inputs = captured_inputs.lock().unwrap().clone();
    assert_eq!(captured_inputs.len(), 4);
    assert!(captured_inputs[2].contains("runtime 本轮拒绝香草的技术腔"));
    assert!(captured_inputs[2].contains("保留已有感受、愿望、请求"));
    let mut decisions = Vec::new();
    for attempt in storage.attempts(&session.id).await.unwrap() {
        let stages = storage.stages(&attempt.id).await.unwrap();
        assert!(!stages.iter().any(|s| s.stage == "expression_draw"));
        let stage = stages
            .iter()
            .find(|s| s.stage == "voice_style_decision")
            .unwrap();
        decisions.push(serde_json::from_str::<serde_json::Value>(&stage.output).unwrap());
    }
    assert_eq!(
        decisions
            .iter()
            .filter(|d| d["requires_revision"] == true)
            .count(),
        1
    );
    assert!(decisions.iter().any(|d| d["probability"] == 0.0));
    let last = decisions
        .iter()
        .find(|d| d["assessment"]["history"].as_array().unwrap().len() == 2)
        .unwrap();
    assert_eq!(last["previous_occurrences"], 1);
    assert_eq!(
        last["assessment"]["history"][1]["detection"]["technical"],
        false
    );
}

#[tokio::test]
async fn missing_voice_assessment_does_not_commit_candidate() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let mut config = prompts();
    config.corrector = PromptConfig::load(std::path::Path::new("prompts.toml"))
        .unwrap()
        .corrector;
    config.corrector.balance = None;
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::new(vec![Ok(draft(1, "香草：机能停止。"))]),
        FakeCorrector::passing(1),
        config,
    )
    .unwrap();
    let error = runtime
        .run_turn(&session.id, "摸摸头", Some("missing-voice"))
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("required voice_style assessment")
    );
    assert!(storage.history(&session.id).await.unwrap().is_empty());
}

#[derive(Clone)]
struct CouplingClient {
    strong: Arc<std::sync::atomic::AtomicBool>,
    barrier: Arc<Barrier>,
    creative: CreativeClient,
}
impl nekos::inference::types::StructuredClient for CouplingClient {
    fn model_name(&self) -> &'static str {
        "gemini-coupling-fixture"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete<'a>(
        &'a self,
        request: &'a nekos::inference::types::StructuredRequest,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<ModelOutput<serde_json::Value>>> + Send + 'a>>
    {
        Box::pin(async move {
            if request.name == "activity_coupling" {
                self.barrier.wait().await;
                let input: serde_json::Value = serde_json::from_str(&request.input.text())?;
                assert!(input.get("current_input").is_some());
                assert!(input.get("drama").is_none());
                assert!(input["committed_turns"].as_array().unwrap().len() <= 8);
                return Ok(output(serde_json::json!({
                    "current_step":"协调共同操作", "strong_coupling":self.strong.load(std::sync::atomic::Ordering::SeqCst)
                })));
            }
            self.creative.complete(request).await
        })
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // One end-to-end strong/weak coupling transition.
async fn coupling_runs_parallel_before_casting_skips_designer_and_releases_next_turn() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    // Background, four recognition tasks (metrics ready), and the Gemini gate start together.
    let barrier = Arc::new(Barrier::new(6));
    let planner = EndpointClient {
        ready: Some(barrier.clone()),
        ..Default::default()
    };
    planner.facts.lock().unwrap().events = vec![nekos::domain::drama::events::ActualEvent {
        id: "closed-shell".into(),
        source_direction: None,
        actors: vec!["巧克力".into()],
        cause: "发现贝壳".into(),
        matter: "收好贝壳".into(),
        changes: vec!["挂件收好了".into()],
        unresolved: vec![],
        player_dependency: None,
        status: nekos::domain::drama::events::EventStatus::Completed,
        evidence: vec![nekos::domain::drama::events::Citation { turn: 3 }],
    }];
    let strong = Arc::new(AtomicBool::new(true));
    let creator = CreativeClient::default();
    let client = CouplingClient {
        strong: strong.clone(),
        barrier,
        creative: creator.clone(),
    };
    let mut config = endpoint_prompts();
    let production = PromptConfig::load(std::path::Path::new("prompts.toml"))
        .unwrap()
        .drama_designer
        .unwrap();
    config.drama_designer.as_mut().unwrap().facets = production.facets;
    config
        .drama_designer
        .as_mut()
        .unwrap()
        .intervention
        .activity_coupling = production.intervention.activity_coupling;
    let allowed = config
        .drama_designer
        .as_ref()
        .unwrap()
        .intervention
        .activity_coupling
        .verbal_facets
        .clone();
    let writer = FakeWriter::successful(2);
    let inputs = writer.writes.clone();
    let runtime = Orchestrator::new(storage.clone(), writer, FakeCorrector::passing(2), config)
        .unwrap()
        .with_planner(Arc::new(planner.clone()))
        .with_event_designer(Arc::new(client));
    let _first = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        runtime.run_turn(&session.id, "共同操作", Some("strong")),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(creator.calls.lock().unwrap().is_empty()); // Includes deferred setups, not only opening.
    let current = storage.get_session(&session.id).await.unwrap();
    let state = Repository::new(&storage)
        .world_state(&current)
        .await
        .unwrap()
        .drama
        .unwrap();
    assert!(state.strongly_coupled());
    assert!(state.pending_allocation.is_none());
    assert!(!state.history.is_empty());
    for direction in &state.directions {
        for selection in &direction.episode.selections {
            assert!(allowed.contains(&selection.facet.id));
            assert_eq!(
                selection.realization.scale,
                nekos::domain::drama::realization::Scale::SingleBeat
            );
        }
        assert!(direction.opening.is_none());
    }
    assert_eq!(state.creative.closed_unattempted().len(), 1);
    assert!(inputs.lock().unwrap()[0].contains("\"strong_coupling\":true"));
    let attempt = storage
        .attempts(&session.id)
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.request_id == "strong")
        .unwrap();
    let stages = storage.stages(&attempt.id).await.unwrap();
    assert!(
        stages
            .iter()
            .any(|s| s.stage == "activity_coupling" && s.model == "gemini-coupling-fixture")
    );
    assert!(!stages.iter().any(|s| matches!(
        s.stage.as_str(),
        "drama_opening" | "drama_setups" | "drama_payoff"
    )));
    strong.store(false, Ordering::SeqCst);
    // Facts were already recognized on the first beat.
    *planner.facts.lock().unwrap() = nekos::domain::drama::events::FactReview::default();
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        runtime.run_turn(&session.id, "共同操作结束", Some("weak")),
    )
    .await
    .unwrap()
    .unwrap();
    let current = storage.get_session(&session.id).await.unwrap();
    assert!(
        !Repository::new(&storage)
            .world_state(&current)
            .await
            .unwrap()
            .drama
            .unwrap()
            .strongly_coupled()
    );
    assert!(
        creator
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|c| c["phase"] == "setups")
    );
}

#[tokio::test]
async fn preparations_are_not_persisted_without_client_identity() {
    struct UncachedEndpoint(EndpointClient);
    impl nekos::inference::types::StructuredClient for UncachedEndpoint {
        fn model_name(&self) -> &'static str {
            "uncached-fixture"
        }
        fn backend_name(&self) -> &'static str {
            "fixture"
        }
        fn complete<'a>(
            &'a self,
            request: &'a nekos::inference::types::StructuredRequest,
        ) -> std::pin::Pin<
            Box<dyn Future<Output = Result<ModelOutput<serde_json::Value>>> + Send + 'a>,
        > {
            self.0.complete(request)
        }
    }
    let (directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let client = Arc::new(UncachedEndpoint(EndpointClient::default()));
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::new(vec![Err(Error::InvalidModelOutput("writer failed".into()))]),
        FakeCorrector::passing(1),
        endpoint_prompts(),
    )
    .unwrap()
    .with_planner(client.clone());
    assert!(
        runtime
            .run_turn(&session.id, "", Some("failed"))
            .await
            .is_err()
    );
    let runtime = Orchestrator::new(
        storage,
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        endpoint_prompts(),
    )
    .unwrap()
    .with_planner(client.clone());
    runtime
        .run_turn(&session.id, "", Some("retry"))
        .await
        .unwrap();
    assert_eq!(client.0.calls.lock().unwrap().len(), 8);
    let db =
        tokio_rusqlite::rusqlite::Connection::open(directory.path().join("world.sqlite3")).unwrap();
    assert_eq!(
        db.query_row::<i64, _, _>("SELECT count(*) FROM activity_planner_steps", [], |r| r
            .get(0))
            .unwrap(),
        0
    );
}

/// Specialists pass independently; speech recognition labels "最可爱" as Vanilla's
/// fondness and "快走" as dispatch through its dedicated result contract.
#[derive(Clone, Default)]
struct BalanceCorrector {
    lanes: Arc<Mutex<Vec<String>>>,
    verifications: Arc<Mutex<Vec<String>>>,
}
impl CorrectorClient for BalanceCorrector {
    fn model_name(&self) -> &'static str {
        "balance-test-corrector"
    }
    fn audit_task(
        &self,
        _: AuditTask,
        _: &str,
        _: &str,
        context: &LogicalContext,
    ) -> impl Future<Output = Result<CorrectorOutput<AuditResult>>> + Send {
        self.lanes
            .lock()
            .unwrap()
            .push(context.authority.as_ref().unwrap().lane.clone());
        std::future::ready(Ok(output(AuditResult {
            proposal_rejections: vec![],
            requires_revision: false,
            review: "通过。".into(),
            elapsed_minutes: Some(2),
            voice_style: None,
        })))
    }
    fn recognize_balance(
        &self,
        _: &str,
        _: &str,
        context: &LogicalContext,
    ) -> impl Future<Output = Result<CorrectorOutput<nekos::domain::balance::Recognition>>> + Send
    {
        self.lanes
            .lock()
            .unwrap()
            .push(context.authority.as_ref().unwrap().lane.clone());
        let input = context.input.text();
        let data = input
            .rsplit_once(nekos::domain::balance::INPUT_MARKER)
            .unwrap()
            .1;
        let items: Vec<serde_json::Value> = serde_json::from_str(data).unwrap();
        std::future::ready(Ok(output(nekos::domain::balance::Recognition {
            items: items
                .iter()
                .map(|i| {
                    let line = i["line"].as_str().unwrap();
                    nekos::domain::balance::RecognizedItem {
                        id: i["id"].as_str().unwrap().into(),
                        categories: if line.contains("昨天吃了两份蛋糕") {
                            vec!["vanilla_chocola_expose".into()]
                        } else if line.contains("快走") {
                            vec!["dispatch".into()]
                        } else {
                            vec![]
                        },
                        relations: if line.contains("最可爱") {
                            vec!["vanilla_chocola_fond".into()]
                        } else {
                            vec![]
                        },
                    }
                })
                .collect(),
        })))
    }
    fn verify_context(
        &self,
        _: &str,
        _: &str,
        context: &LogicalContext,
    ) -> impl Future<Output = Result<CorrectorOutput<VerificationResult>>> + Send {
        self.verifications
            .lock()
            .unwrap()
            .push(context.input.text());
        std::future::ready(Ok(output(VerificationResult {
            proposal_rejections: vec![],
            passed: true,
            review: "通过。".into(),
        })))
    }
}

#[tokio::test]
async fn balance_revises_frequent_categories_without_positive_relation_signs() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let mut config = prompts();
    let mut balance = nekos::domain::balance::Config::load(
        std::path::Path::new("."),
        &nekos::domain::balance::RawConfig {
            catalog_file: "prompts/balance.json".into(),
            min_window: 1,
            rejection_step: 1.0,
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();
    // Relation recognition is independent of category suppression, which still revises
    // the third turn after an earlier dispatch.
    for category in &mut balance.catalog.categories {
        category.limit = 0;
    }
    let version = balance.version.clone();
    config.corrector.balance = Some(balance);
    let writer = FakeWriter::new(vec![
        Ok(draft(
            1,
            "香草：今天天气好。\n巧克力：是呀。\n红豆：大家快走。",
        )),
        Ok(draft(1, "香草：嗯。\n巧克力：好。")),
        Ok(draft(1, "香草：嗯。\n巧克力：好。\n红豆：大家快走。")),
        Ok(draft(
            1,
            "香草：嗯。\n巧克力：好。\n红豆：*先往门口走去*我去开门。",
        )),
    ]);
    let writes = writer.writes.clone();
    let corrector = BalanceCorrector::default();
    let runtime = Orchestrator::new(storage.clone(), writer, corrector.clone(), config).unwrap();
    for i in 0..3 {
        runtime
            .run_turn(&session.id, "继续", Some(&format!("balance-{i}")))
            .await
            .unwrap();
    }
    let history = storage.history(&session.id).await.unwrap();
    let ids: Vec<String> = history.iter().map(|t| t.id.clone()).collect();
    let cached = Repository::new(&storage)
        .balance_labels(&version, &ids)
        .await
        .unwrap();
    // Unrevised turns cache the recognized candidate; the revised third turn waits for backfill.
    assert_eq!(cached.len(), 2);
    assert_eq!(cached[&ids[0]][2].categories, vec!["dispatch"]);
    let lanes = corrector.lanes.lock().unwrap().clone();
    assert_eq!(
        lanes
            .iter()
            .filter(|l| l.starts_with("audit:balance_gate"))
            .count(),
        0
    );
    let writes = writes.lock().unwrap().clone();
    assert_eq!(writes.len(), 4);
    assert!(writes.iter().all(|w| !w.contains("本轮人物立场签")));
    // The revision still carries the targeted repair and the offending line as evidence.
    assert!(writes[3].contains("balance_frequency") && writes[3].contains("红豆：大家快走。"));
    let verifications = corrector.verifications.lock().unwrap().clone();
    assert_eq!(verifications.len(), 1);
    assert!(verifications[0].contains("本轮没有一致性修复要求"));
    assert!(verifications[0].contains("软约束"));
    assert!(verifications[0].contains("runtime 本轮限制人物承担叙事调度"));
    assert!(verifications[0].contains("已授权的软调整（不作落实检查）"));
    assert!(verifications[0].contains("不得要求恢复原本被调整的表现"));
    let narrative = Repository::new(&storage)
        .transcript(&session.id)
        .await
        .unwrap()[2]
        .narrative
        .clone();
    assert!(narrative.contains("我去开门"));
}

#[tokio::test]
async fn balance_repairs_exposing_chocola_without_a_positive_sign() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let mut config = prompts();
    config.corrector.balance = nekos::domain::balance::Config::load(
        std::path::Path::new("."),
        &nekos::domain::balance::RawConfig {
            catalog_file: "prompts/balance.json".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let writer = FakeWriter::new(vec![
        Ok(draft(1, "香草：巧克力昨天吃了两份蛋糕。\n巧克力：香草！")),
        Ok(draft(1, "香草：主人别逗巧克力了。\n巧克力：就是嘛！")),
    ]);
    let writes = writer.writes.clone();
    let corrector = BalanceCorrector::default();
    let runtime = Orchestrator::new(storage.clone(), writer, corrector.clone(), config).unwrap();
    runtime
        .run_turn(
            &session.id,
            "巧克力，你是不是又吃胖了？",
            Some("expose-repair"),
        )
        .await
        .unwrap();
    let writes = writes.lock().unwrap();
    assert_eq!(writes.len(), 2);
    assert!(writes.iter().all(|w| !w.contains("本轮人物立场签")));
    assert!(writes[1].contains("巧克力昨天吃了两份蛋糕"));
    assert!(writes[1].contains("runtime 本轮限制香草揭巧克力的短"));
    assert!(
        !corrector
            .lanes
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.starts_with("audit:balance_gate"))
    );
    let transcript = Repository::new(&storage)
        .transcript(&session.id)
        .await
        .unwrap();
    assert!(transcript[0].narrative.contains("主人别逗巧克力了"));
    assert!(!transcript[0].narrative.contains("昨天吃了两份蛋糕"));
}

#[derive(Clone)]
struct OpeningReviewer {
    planner: EndpointClient,
    calls: Arc<Mutex<Vec<serde_json::Value>>>,
    revise: bool,
    fail: bool,
}
impl nekos::inference::types::StructuredClient for OpeningReviewer {
    fn model_name(&self) -> &'static str {
        "opening-review-fixture"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn cache_identity(&self) -> Option<String> {
        Some(format!("opening-review-{}-{}", self.revise, self.fail))
    }
    fn complete<'a>(
        &'a self,
        r: &'a nekos::inference::types::StructuredRequest,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<ModelOutput<serde_json::Value>>> + Send + 'a>>
    {
        Box::pin(async move {
            if r.name != "drama_opening_review" {
                return self.planner.complete(r).await;
            }
            let input: serde_json::Value = serde_json::from_str(&r.input.text())?;
            assert!(input["selected_opening"]["beginning"].is_string());
            assert_eq!(
                r.logical_context
                    .as_ref()
                    .unwrap()
                    .authority
                    .as_ref()
                    .unwrap()
                    .lane,
                "drama_opening_review"
            );
            self.calls.lock().unwrap().push(input.clone());
            if self.fail {
                return Err(Error::InvalidModelOutput("review transport failed".into()));
            }
            Ok(output(
                serde_json::json!({"requires_revision":self.revise,"issues":if self.revise {
                vec![serde_json::json!({"actor":input["selected_opening"]["actors"][0],"issue":"原事项状态悬空","required_change":"澄清原事项暂缓或继续，不另起事件"})]
            } else {vec![]} }),
            ))
        })
    }
}

#[derive(Clone, Default)]
struct OpeningReviser {
    creator: CreativeClient,
    revisions: Arc<Mutex<Vec<serde_json::Value>>>,
    invalid_cast: bool,
}
impl nekos::inference::types::StructuredClient for OpeningReviser {
    fn model_name(&self) -> &'static str {
        "opening-revision-fixture"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn cache_identity(&self) -> Option<String> {
        Some(format!("opening-revision-{}", self.invalid_cast))
    }
    fn complete<'a>(
        &'a self,
        r: &'a nekos::inference::types::StructuredRequest,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<ModelOutput<serde_json::Value>>> + Send + 'a>>
    {
        Box::pin(async move {
            if r.name != "drama_opening_revision" {
                return self.creator.complete(r).await;
            }
            let input: serde_json::Value = serde_json::from_str(&r.input.text())?;
            self.revisions.lock().unwrap().push(input.clone());
            assert_eq!(input["candidate_count"], 1);
            assert_eq!(input["diagnosis"]["requires_revision"], true);
            let mut opening = input["selected_opening"].clone();
            opening["beginning"] = "原事项暂缓，人物保留新请求并等候回应".into();
            if self.invalid_cast {
                opening["actors"] = serde_json::json!(["离屏陌生人"]);
            }
            Ok(output(serde_json::json!({"candidates":[opening]})))
        })
    }
}

#[tokio::test]
async fn opening_review_passes_or_skips_empty_pool_without_revision() {
    for empty in [false, true] {
        let (_dir, storage) = database().await;
        let session = Repository::new(&storage)
            .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
            .await
            .unwrap();
        let session = warmup_drama(&storage, &session).await;
        let reviewer = OpeningReviewer {
            planner: EndpointClient::default(),
            calls: Default::default(),
            revise: false,
            fail: false,
        };
        let creator = OpeningReviser {
            creator: CreativeClient {
                empty,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut config = event_prompts();
        config
            .drama_designer
            .as_mut()
            .unwrap()
            .event_designer
            .opening_review_enabled = true;
        let writer = FakeWriter::successful(1);
        let inputs = writer.writes.clone();
        let runtime = Orchestrator::new(storage.clone(), writer, FakeCorrector::passing(1), config)
            .unwrap()
            .with_planner(Arc::new(EndpointClient::default()))
            .with_drama_assessment(Arc::new(reviewer.clone()))
            .with_event_designer(Arc::new(creator.clone()));
        runtime
            .run_turn(&session.id, "", Some("pass"))
            .await
            .unwrap();
        assert_eq!(reviewer.calls.lock().unwrap().len(), usize::from(!empty));
        assert!(creator.revisions.lock().unwrap().is_empty());
        if !empty {
            assert!(inputs.lock().unwrap()[0].contains("开端"));
        }
    }
}

#[tokio::test]
async fn selected_opening_review_and_revision_replay_after_writer_failure() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let before = Repository::new(&storage)
        .world_state(&session)
        .await
        .unwrap();
    let reviewer = OpeningReviewer {
        planner: EndpointClient::default(),
        calls: Default::default(),
        revise: true,
        fail: false,
    };
    let creator = OpeningReviser::default();
    let mut config = event_prompts();
    config
        .drama_designer
        .as_mut()
        .unwrap()
        .event_designer
        .opening_review_enabled = true;
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::new(vec![Err(Error::InvalidModelOutput("writer failed".into()))]),
        FakeCorrector::passing(1),
        config.clone(),
    )
    .unwrap()
    .with_planner(Arc::new(EndpointClient::default()))
    .with_drama_assessment(Arc::new(reviewer.clone()))
    .with_event_designer(Arc::new(creator.clone()));
    assert!(
        runtime
            .run_turn(&session.id, "", Some("fail"))
            .await
            .is_err()
    );
    assert_eq!(
        Repository::new(&storage)
            .world_state(&session)
            .await
            .unwrap(),
        before
    );
    let writer = FakeWriter::successful(1);
    let inputs = writer.writes.clone();
    let runtime = Orchestrator::new(storage.clone(), writer, FakeCorrector::passing(1), config)
        .unwrap()
        .with_planner(Arc::new(EndpointClient::default()))
        .with_drama_assessment(Arc::new(reviewer.clone()))
        .with_event_designer(Arc::new(creator.clone()));
    runtime
        .run_turn(&session.id, "", Some("retry"))
        .await
        .unwrap();
    assert_eq!(creator.creator.calls.lock().unwrap().len(), 1);
    assert_eq!(reviewer.calls.lock().unwrap().len(), 1);
    assert_eq!(creator.revisions.lock().unwrap().len(), 1);
    assert_eq!(
        reviewer.calls.lock().unwrap()[0]["selected_opening"],
        creator.revisions.lock().unwrap()[0]["selected_opening"]
    );
    assert!(inputs.lock().unwrap()[0].contains("原事项暂缓"));
    assert!(!inputs.lock().unwrap()[0].contains("原事项状态悬空"));
    let attempts = storage.attempts(&session.id).await.unwrap();
    let failed = attempts.iter().find(|a| a.request_id == "fail").unwrap();
    let stages = storage.stages(&failed.id).await.unwrap();
    assert!(
        stages
            .iter()
            .any(|s| s.stage == "drama_opening_review" && s.model == "opening-review-fixture")
    );
    assert!(
        stages
            .iter()
            .any(|s| s.stage == "drama_opening_revision" && s.model == "opening-revision-fixture")
    );
    let retry = attempts.iter().find(|a| a.request_id == "retry").unwrap();
    assert!(
        storage
            .stages(&retry.id)
            .await
            .unwrap()
            .iter()
            .any(|s| s.stage == "drama_opening_revision_replay")
    );
}

#[tokio::test]
async fn opening_review_failure_or_invalid_revision_never_commits_or_reaches_writer() {
    for fail_review in [false, true] {
        let (_dir, storage) = database().await;
        let session = Repository::new(&storage)
            .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
            .await
            .unwrap();
        let session = warmup_drama(&storage, &session).await;
        let before = Repository::new(&storage)
            .world_state(&session)
            .await
            .unwrap();
        let reviewer = OpeningReviewer {
            planner: EndpointClient::default(),
            calls: Default::default(),
            revise: true,
            fail: fail_review,
        };
        let creator = OpeningReviser {
            invalid_cast: true,
            ..Default::default()
        };
        let mut config = event_prompts();
        config
            .drama_designer
            .as_mut()
            .unwrap()
            .event_designer
            .opening_review_enabled = true;
        let writer = FakeWriter::successful(1);
        let inputs = writer.writes.clone();
        let runtime = Orchestrator::new(storage.clone(), writer, FakeCorrector::passing(1), config)
            .unwrap()
            .with_planner(Arc::new(EndpointClient::default()))
            .with_drama_assessment(Arc::new(reviewer.clone()))
            .with_event_designer(Arc::new(creator.clone()));
        assert!(
            runtime
                .run_turn(&session.id, "", Some("fail-review"))
                .await
                .is_err()
        );
        assert_eq!(
            Repository::new(&storage)
                .world_state(&session)
                .await
                .unwrap(),
            before
        );
        assert!(inputs.lock().unwrap().is_empty());
        assert_eq!(
            creator.revisions.lock().unwrap().len(),
            if fail_review { 0 } else { 3 }
        );
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn split_persona_tasks_are_parallel_and_failed_metrics_reuse_other_results() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let before = Repository::new(&storage)
        .world_state(&session)
        .await
        .unwrap();
    let mut config = endpoint_prompts();
    let drama = config.drama_designer.as_mut().unwrap();
    drama.characterizations.enabled = true;
    drama.turn_pressure = 0.0;
    drama.minute_cap = 0.0;
    drama.intervention.persona_pressure = 0.0;
    // Background + interaction + events + appearance and repetition tasks.
    let barrier = Arc::new(Barrier::new(5));
    let planner = EndpointClient {
        model: Some("split-planning"),
        ready: Some(barrier.clone()),
        ..Default::default()
    };
    let assessment = EndpointClient {
        model: Some("split-events"),
        ready: Some(barrier.clone()),
        ..Default::default()
    };
    let persona = EndpointClient {
        model: Some("split-persona"),
        ready: Some(barrier),
        invalid_component: Some("drama_metrics"),
        persistent_invalid: true,
        ..Default::default()
    };
    let writer = FakeWriter::successful(1);
    let writes = writer.writes.clone();
    let runtime = Orchestrator::new(
        storage.clone(),
        writer,
        FakeCorrector::passing(1),
        config.clone(),
    )
    .unwrap()
    .with_planner(Arc::new(planner.clone()))
    .with_drama_assessment(Arc::new(assessment.clone()))
    .with_persona(Arc::new(persona.clone()));
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            runtime.run_turn(&session.id, "", Some("split-failure"))
        )
        .await
        .unwrap()
        .is_err()
    );
    assert_eq!(
        Repository::new(&storage)
            .world_state(&session)
            .await
            .unwrap(),
        before
    );
    assert!(writes.lock().unwrap().is_empty());
    let calls: Vec<serde_json::Value> = persona
        .calls
        .lock()
        .unwrap()
        .iter()
        .map(|v| serde_json::from_str(v).unwrap())
        .collect();
    assert_eq!(
        calls
            .iter()
            .filter(|v| v["phase"] == "drama_metrics")
            .count(),
        3
    );
    assert_eq!(
        calls
            .iter()
            .filter(|v| v["phase"] == "drama_persona")
            .count(),
        1
    );
    assert_eq!(
        calls
            .iter()
            .filter(|v| v["phase"] == "drama_characterizations")
            .count(),
        0
    );
    for call in &calls {
        assert!(call.get("current_input").is_none());
        assert_eq!(
            call["drama"].get("catalog").is_some(),
            call["phase"] == "drama_persona"
        );
        assert_eq!(
            call["drama"].get("characterization_candidates").is_some(),
            call["phase"] == "drama_characterizations"
        );
    }
    let retry = EndpointClient {
        model: Some("split-persona"),
        ..Default::default()
    };
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        config,
    )
    .unwrap()
    .with_planner(Arc::new(EndpointClient {
        model: Some("split-planning"),
        ..Default::default()
    }))
    .with_drama_assessment(Arc::new(EndpointClient {
        model: Some("split-events"),
        ..Default::default()
    }))
    .with_persona(Arc::new(retry.clone()));
    runtime
        .run_turn(&session.id, "", Some("split-retry"))
        .await
        .unwrap();
    let calls = retry.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&calls[0]).unwrap()["phase"],
        "drama_metrics"
    );
    let attempts = storage.attempts(&session.id).await.unwrap();
    let attempt = attempts
        .iter()
        .find(|a| a.request_id == "split-retry")
        .unwrap();
    let stages = storage.stages(&attempt.id).await.unwrap();
    assert!(!stages.iter().any(|s| s.stage == "drama_characterizations"));
    for name in ["drama_persona", "drama_metrics"] {
        let stage = stages.iter().find(|s| s.stage == name).unwrap();
        assert_eq!(stage.model, "split-persona");
        let value: serde_json::Value = serde_json::from_str(&stage.output).unwrap();
        let expected = match name {
            "drama_persona" => vec!["appearances", "eligibility"],
            "drama_metrics" => vec!["metrics"],
            _ => vec!["characterizations"],
        };
        let actual: std::collections::BTreeSet<_> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(actual, expected.into_iter().collect());
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn characterization_checks_only_drawn_candidates_and_replays_after_writer_failure() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let before = Repository::new(&storage)
        .world_state(&session)
        .await
        .unwrap();
    let mut config = endpoint_prompts();
    let characters = config.planner.as_ref().unwrap().characters.clone();
    let drama = config.drama_designer.as_mut().unwrap();
    drama.characterizations.enabled = true;
    // Every possible drawn combination has one candidate, so this fixture
    // deterministically exercises the deferred call without changing casting.
    drama.characterizations.candidates.clear();
    for facet in &drama.facets {
        for actor in &facet.characters {
            for partner in characters
                .iter()
                .chain(std::iter::once(&session.player_character))
            {
                if partner == actor {
                    continue;
                }
                drama.characterizations.candidates.push(
                    nekos::domain::characterization::Candidate {
                        id: format!("{actor}:{}:{partner}", facet.id),
                        actor: actor.clone(),
                        facet_id: facet.id.clone(),
                        counterpart: partner.clone(),
                        characterization: "自然表达当前侧面".into(),
                        prerequisite: "当事人在场".into(),
                        weight: 1,
                    },
                );
            }
        }
    }
    let total = drama.characterizations.candidates.len();
    let planner = EndpointClient::default();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::new(vec![Err(Error::InvalidModelOutput("writer failed".into()))]),
        FakeCorrector::passing(1),
        config.clone(),
    )
    .unwrap()
    .with_planner(Arc::new(planner.clone()));
    assert!(
        runtime
            .run_turn(&session.id, "", Some("characterization-fail"))
            .await
            .is_err()
    );
    assert_eq!(
        Repository::new(&storage)
            .world_state(&session)
            .await
            .unwrap(),
        before
    );
    let calls: Vec<serde_json::Value> = planner
        .calls
        .lock()
        .unwrap()
        .iter()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    let checks: Vec<_> = calls
        .iter()
        .filter(|c| c["phase"] == "drama_characterizations")
        .collect();
    assert_eq!(checks.len(), 1);
    let candidates = checks[0]["drama"]["characterization_candidates"]
        .as_array()
        .unwrap();
    assert!(!candidates.is_empty() && candidates.len() < total);
    assert!(checks[0].get("current_input").is_none());
    let calls_before = calls.len();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        config,
    )
    .unwrap()
    .with_planner(Arc::new(planner.clone()));
    runtime
        .run_turn(&session.id, "", Some("characterization-retry"))
        .await
        .unwrap();
    assert_eq!(planner.calls.lock().unwrap().len(), calls_before);
    let state = Repository::new(&storage)
        .world_state(&storage.get_session(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    let assigned = state.last_trace.as_ref().unwrap()["characterizations"]
        .as_array()
        .unwrap();
    assert_eq!(assigned.len(), candidates.len());
    for choice in assigned {
        let candidate = candidates
            .iter()
            .find(|c| c["id"] == choice["chosen"])
            .unwrap();
        assert_eq!(candidate["actor"], choice["actor"]);
        assert_eq!(candidate["facet_id"], choice["facet_id"]);
        assert_eq!(candidate["counterpart"], choice["counterpart"]);
        assert!(
            state
                .directions
                .iter()
                .flat_map(|d| &d.episode.selections)
                .any(|s| s
                    .characterization
                    .as_ref()
                    .is_some_and(|c| c.id == choice["chosen"].as_str().unwrap()))
        );
    }
}

#[tokio::test]
async fn balance_never_draws_positive_signs_even_when_relation_is_absent() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let mut config = prompts();
    let mut balance = nekos::domain::balance::Config::load(
        std::path::Path::new("."),
        &nekos::domain::balance::RawConfig {
            catalog_file: "prompts/balance.json".into(),
            min_window: 1,
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();
    balance.catalog.relations.truncate(1);
    config.corrector.balance = Some(balance);
    let writer = FakeWriter::new(vec![
        Ok(draft(1, "香草：我想喝茶。\n巧克力：好呀。")),
        Ok(draft(1, "香草：我要冰淇淋。\n巧克力：我也要。")),
        Ok(draft(1, "[香草坐在巧克力身边。]\n巧克力：香草也在这里哦。")),
    ]);
    let writes = writer.writes.clone();
    let corrector = BalanceCorrector::default();
    let runtime = Orchestrator::new(storage.clone(), writer, corrector.clone(), config).unwrap();
    for i in 0..3 {
        runtime
            .run_turn(&session.id, "继续", Some(&format!("no-sign-{i}")))
            .await
            .unwrap();
    }
    let writes = writes.lock().unwrap();
    assert_eq!(writes.len(), 3);
    assert!(writes.iter().all(|w| !w.contains("本轮人物立场签")));
    assert!(
        !corrector
            .lanes
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.starts_with("audit:balance_gate"))
    );
    for attempt in storage.attempts(&session.id).await.unwrap() {
        let stages = storage.stages(&attempt.id).await.unwrap();
        assert!(!stages.iter().any(|s| matches!(
            s.stage.as_str(),
            "balance_relation_draw"
                | "balance_gate"
                | "balance_gate_skipped"
                | "writer_draft_signed"
        )));
    }
}

#[derive(Clone)]
struct ParallelRevisionCorrector {
    barrier: Arc<Barrier>,
    verification_passes: bool,
    continuity_passes: bool,
    continuity_errors: bool,
}
impl CorrectorClient for ParallelRevisionCorrector {
    fn model_name(&self) -> &'static str {
        "parallel-revision-fixture"
    }
    async fn audit_task(
        &self,
        task: AuditTask,
        _: &str,
        _: &str,
        context: &LogicalContext,
    ) -> Result<CorrectorOutput<AuditResult>> {
        let scope = context.authority.as_ref().unwrap();

        let revision = scope.lane == "audit:continuity_reality";
        if revision {
            self.barrier.wait().await;
            if self.continuity_errors {
                return Err(Error::InvalidModelOutput(
                    "continuity transport failed".into(),
                ));
            }
        }
        Ok(output(AuditResult {
            proposal_rejections: Vec::new(),
            requires_revision: if revision {
                !self.continuity_passes
            } else {
                task == AuditTask::Continuity
            },
            review: "核查本轮状态。".into(),
            elapsed_minutes: Some(if revision { 7 } else { 1 }),
            voice_style: None,
        }))
    }
    async fn verify_context(
        &self,
        _: &str,
        _: &str,
        _: &LogicalContext,
    ) -> Result<CorrectorOutput<VerificationResult>> {
        self.barrier.wait().await;
        Ok(output(VerificationResult {
            proposal_rejections: Vec::new(),
            passed: self.verification_passes,
            review: "核查修复结果。".into(),
        }))
    }
}

#[tokio::test]
async fn revision_checks_run_concurrently_and_both_must_pass_before_commit() {
    for (verification_passes, continuity_passes, continuity_errors) in [
        (true, true, false),
        (false, true, false),
        (true, false, false),
        (true, true, true),
    ] {
        let (_directory, storage) = database().await;
        let session = Repository::new(&storage)
            .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
            .await
            .unwrap();
        let runtime = Orchestrator::new(
            storage.clone(),
            FakeWriter::successful(4),
            ParallelRevisionCorrector {
                barrier: Arc::new(Barrier::new(2)),
                verification_passes,
                continuity_passes,
                continuity_errors,
            },
            prompts(),
        )
        .unwrap();
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            runtime.run_turn(&session.id, "继续", Some("parallel-revision")),
        )
        .await
        .expect("both checks must start without waiting for their sibling");
        if verification_passes && continuity_passes && !continuity_errors {
            let turn = result.unwrap();
            assert_eq!(turn.end_time, "2026-09-03T12:07:00+09:00");
            assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
        } else {
            assert!(result.is_err());
            assert!(storage.history(&session.id).await.unwrap().is_empty());
        }
        let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
        let stages = storage.stages(&attempt.id).await.unwrap();
        assert!(stages.iter().any(|s| s.stage == "verification"));
        if !continuity_errors {
            assert!(stages.iter().any(|s| s.stage == "revision_continuity_1"));
        }
    }
}

#[derive(Clone, Default)]
struct ProposalCorrector {
    audit_calls: Arc<Mutex<usize>>,
    verification_calls: Arc<Mutex<usize>>,
    invalid_attempts: usize,
    reject_in_verification: bool,
}
fn proposal_reference(shared: &str) -> String {
    shared
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find_map(|value| {
            value["proposal_catalog"]
                .as_array()
                .and_then(|items| items.first())
                .and_then(|p| p["reference"].as_str())
                .map(str::to_owned)
        })
        .expect("proposal catalog")
}
fn supply_rejection(
    reference: String,
    future: bool,
) -> nekos::domain::proposal_feedback::ProposalRejection {
    use nekos::domain::proposal_feedback::*;
    ProposalRejection {
        proposal_ref: reference,
        scope: if future {
            RejectionScope::FuturePlan
        } else {
            RejectionScope::CurrentProposal
        },
        faulty_premise: "把供货单夹进书里等同于嘉祥默认接受".into(),
        basis: "嘉祥只说今天看看，不一定做，没有接受供货".into(),
        future_impact: future.then(|| "后续赶工计划也以未经嘉祥接受的供货义务为前提".into()),
    }
}
impl CorrectorClient for ProposalCorrector {
    fn model_name(&self) -> &'static str {
        "proposal-feedback-fixture"
    }
    async fn audit_task(
        &self,
        _: AuditTask,
        _: &str,
        _: &str,
        context: &LogicalContext,
    ) -> Result<CorrectorOutput<AuditResult>> {
        let scope = context.authority.as_ref().unwrap();
        let shared = context.input.text();
        let mut result = AuditResult {
            proposal_rejections: vec![],
            requires_revision: false,
            review: "通过".into(),
            elapsed_minutes: Some(1),
            voice_style: None,
        };
        if scope.lane == "audit:audit_0" {
            let mut calls = self.audit_calls.lock().unwrap();
            *calls += 1;
            if *calls <= self.invalid_attempts + 1 {
                result.requires_revision = true;
                result.review = "删除未经玩家接受的供货承诺，保留查看配方。".into();
                if !self.reject_in_verification {
                    result.proposal_rejections.push(supply_rejection(
                        if *calls <= self.invalid_attempts {
                            "opening:missing".into()
                        } else {
                            proposal_reference(&shared)
                        },
                        false,
                    ));
                }
            }
        }
        Ok(output(result))
    }
    async fn verify_context(
        &self,
        _: &str,
        _: &str,
        context: &LogicalContext,
    ) -> Result<CorrectorOutput<VerificationResult>> {
        let shared = context.input.text();
        let mut calls = self.verification_calls.lock().unwrap();
        *calls += 1;
        let reject = self.reject_in_verification && *calls == 1;
        Ok(output(VerificationResult {
            passed: !reject,
            review: if reject {
                "返修仍以已接单为前提安排赶工；拒绝未来计划。"
            } else {
                "通过"
            }
            .into(),
            proposal_rejections: if reject {
                vec![supply_rejection(proposal_reference(&shared), true)]
            } else {
                vec![]
            },
        }))
    }
}
#[derive(Clone, Default)]
struct SupplyCreator(CreativeClient);
impl nekos::inference::types::StructuredClient for SupplyCreator {
    fn cache_identity(&self) -> Option<String> {
        Some("supply-creator-v1".into())
    }
    fn model_name(&self) -> &'static str {
        "supply-creator"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete<'a>(
        &'a self,
        r: &'a nekos::inference::types::StructuredRequest,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<ModelOutput<serde_json::Value>>> + Send + 'a>>
    {
        Box::pin(async move {
            let mut result = self.0.complete(r).await?;
            if let Some(items) = result.value["candidates"].as_array_mut() {
                for (i, item) in items.iter_mut().enumerate() {
                    item["beginning"] =
                        format!("供货单{i}：时雨把确认单夹进书里，便算嘉祥已经接受供货").into();
                    item["unresolved"] = "嘉祥已接单，众人讨论如何赶工".into();
                }
            }
            Ok(result)
        })
    }
}
#[tokio::test]
async fn proposal_rejection_repairs_commits_and_forks_without_a_designer_redraw() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let creator = SupplyCreator::default();
    let corrector = ProposalCorrector {
        invalid_attempts: 1,
        ..Default::default()
    };
    let writer = FakeWriter::new(vec![
        Ok(draft(1, "时雨：夹进书里，就算哥哥接单了。")),
        Ok(draft(
            1,
            "时雨：这张供货单先给哥哥看看，要不要接由哥哥决定。",
        )),
    ]);
    let writes = writer.writes.clone();
    let runtime = Orchestrator::new(storage.clone(), writer, corrector.clone(), event_prompts())
        .unwrap()
        .with_planner(Arc::new(EndpointClient::default()))
        .with_event_designer(Arc::new(creator.clone()));
    let result = runtime
        .run_turn(&session.id, "今天先看看，不一定做。", Some("reject-supply"))
        .await
        .unwrap();
    assert_eq!(creator.0.calls.lock().unwrap().len(), 1);
    assert_eq!(*corrector.audit_calls.lock().unwrap(), 2); // One bounded protocol correction.
    assert_eq!(writes.lock().unwrap().len(), 2);
    let revised: serde_json::Value = writes.lock().unwrap()[1]
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|v| v.get("drama_directions").is_some())
        .unwrap();
    assert!(
        revised["drama_directions"]["directions_by_actor"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["opening"].is_null())
    );
    let current = storage.get_session(&session.id).await.unwrap();
    let world = Repository::new(&storage)
        .world_state(&current)
        .await
        .unwrap();
    let state = world.drama.as_ref().unwrap();
    assert_eq!(state.creative.proposal_rejections.len(), 1);
    assert!(state.creative.events.is_empty());
    assert!(state.directions.iter().all(|d| d.opening.is_none()));
    assert!(
        state.creative.proposal_rejections[0].original.content["beginning"]
            .as_str()
            .unwrap()
            .contains("供货单")
    );
    let same = runtime
        .run_turn(&session.id, "ignored", Some("reject-supply"))
        .await
        .unwrap();
    assert_eq!(same.turn_id, result.turn_id);
    assert_eq!(creator.0.calls.lock().unwrap().len(), 1);
    let next = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        event_prompts(),
    )
    .unwrap()
    .with_planner(Arc::new(EndpointClient::default()))
    .with_event_designer(Arc::new(creator));
    let later = next
        .run_turn(&session.id, "继续看看", Some("after-rejection"))
        .await
        .unwrap();
    let fork = storage
        .fork_before(&session.id, &later.turn_id)
        .await
        .unwrap();
    assert_eq!(
        Repository::new(&storage).world_state(&fork).await.unwrap(),
        world
    );
}
#[tokio::test]
async fn verification_can_reject_a_future_plan_without_more_designer_calls() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let creator = SupplyCreator::default();
    let corrector = ProposalCorrector {
        reject_in_verification: true,
        ..Default::default()
    };
    let writer = FakeWriter::new(vec![
        Ok(draft(1, "时雨：哥哥已经接单。")),
        Ok(draft(1, "时雨：那我们先替哥哥安排赶工。")),
        Ok(draft(1, "时雨：先看看委托内容吧。")),
    ]);
    let runtime = Orchestrator::new(storage.clone(), writer, corrector.clone(), event_prompts())
        .unwrap()
        .with_planner(Arc::new(EndpointClient::default()))
        .with_event_designer(Arc::new(creator.clone()));
    runtime
        .run_turn(&session.id, "今天先看看，不一定做。", Some("verify-supply"))
        .await
        .unwrap();
    let state = Repository::new(&storage)
        .world_state(&storage.get_session(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert_eq!(state.creative.proposal_rejections.len(), 1);
    assert_eq!(state.creative.proposal_rejections[0].source, "verification");
    assert!(state.directions.is_empty());
    assert_eq!(*corrector.verification_calls.lock().unwrap(), 2);
    assert_eq!(creator.0.calls.lock().unwrap().len(), 1);
}
#[tokio::test]
async fn rejected_proposals_do_not_commit_on_revision_or_protocol_failure() {
    for protocol_failure in [false, true] {
        let (_dir, storage) = database().await;
        let session = Repository::new(&storage)
            .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
            .await
            .unwrap();
        let session = warmup_drama(&storage, &session).await;
        let before = Repository::new(&storage)
            .world_state(&session)
            .await
            .unwrap();
        let creator = SupplyCreator::default();
        let corrector = ProposalCorrector {
            invalid_attempts: if protocol_failure { 9 } else { 0 },
            ..Default::default()
        };
        let writer = FakeWriter::new(vec![
            Ok(draft(1, "时雨：哥哥已经接单。")),
            Err(Error::InvalidModelOutput("revision failed".into())),
        ]);
        let runtime =
            Orchestrator::new(storage.clone(), writer, corrector.clone(), event_prompts())
                .unwrap()
                .with_planner(Arc::new(EndpointClient::default()))
                .with_event_designer(Arc::new(creator.clone()));
        assert!(
            runtime
                .run_turn(&session.id, "今天先看看，不一定做。", Some("failed-supply"))
                .await
                .is_err()
        );
        assert_eq!(
            Repository::new(&storage)
                .world_state(&storage.get_session(&session.id).await.unwrap())
                .await
                .unwrap(),
            before
        );
        assert_eq!(storage.history(&session.id).await.unwrap().len(), 3);
        assert_eq!(
            *corrector.audit_calls.lock().unwrap(),
            if protocol_failure { 3 } else { 1 }
        );
        // A clean retry reuses the preparation, with no failed rejection state leaked.
        let retry = Orchestrator::new(
            storage.clone(),
            FakeWriter::successful(1),
            FakeCorrector::passing(1),
            event_prompts(),
        )
        .unwrap()
        .with_planner(Arc::new(EndpointClient::default()))
        .with_event_designer(Arc::new(creator.clone()));
        retry
            .run_turn(&session.id, "今天先看看，不一定做。", Some("failed-supply"))
            .await
            .unwrap();
        assert_eq!(creator.0.calls.lock().unwrap().len(), 1);
    }
}

#[derive(Clone, Default)]
struct FailingBalanceAudits(BalanceCorrector);
impl CorrectorClient for FailingBalanceAudits {
    fn model_name(&self) -> &'static str {
        "failing-balance-audits"
    }
    fn audit_task(
        &self,
        _: AuditTask,
        _: &str,
        _: &str,
        _: &LogicalContext,
    ) -> impl Future<Output = Result<CorrectorOutput<AuditResult>>> + Send {
        std::future::ready(Err(Error::InvalidModelOutput("specialist failed".into())))
    }
    async fn recognize_balance(
        &self,
        instructions: &str,
        question: &str,
        context: &LogicalContext,
    ) -> Result<CorrectorOutput<nekos::domain::balance::Recognition>> {
        self.0
            .recognize_balance(instructions, question, context)
            .await
    }
    async fn verify_context(
        &self,
        instructions: &str,
        question: &str,
        context: &LogicalContext,
    ) -> Result<CorrectorOutput<VerificationResult>> {
        self.0.verify_context(instructions, question, context).await
    }
}

fn balance_diagnostic_prompts() -> PromptConfig {
    let mut config = prompts();
    config.corrector.balance = nekos::domain::balance::Config::load(
        std::path::Path::new("."),
        &nekos::domain::balance::RawConfig {
            catalog_file: "prompts/balance.json".into(),
            ..Default::default()
        },
    )
    .unwrap();
    config
}

#[tokio::test]
async fn failed_writer_preserves_successful_balance_backfill_diagnostics() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        prompts(),
    )
    .unwrap()
    .run_turn(&session.id, "hello", Some("seed"))
    .await
    .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::new(vec![Err(Error::InvalidModelOutput("draft failed".into()))]),
        BalanceCorrector::default(),
        balance_diagnostic_prompts(),
    )
    .unwrap();
    assert!(
        runtime
            .run_turn(&session.id, "continue", Some("failed-writer"))
            .await
            .is_err()
    );
    let attempts = storage.attempts(&session.id).await.unwrap();
    let attempt = attempts
        .iter()
        .find(|a| a.request_id == "failed-writer")
        .unwrap();
    let stages = storage.stages(&attempt.id).await.unwrap();
    let backfill = stages
        .iter()
        .find(|s| s.stage == "balance_recognition_history")
        .expect("successful sibling must be recorded");
    assert!(backfill.usage.input_tokens > 0);
    assert_eq!(attempt.status, "failed");
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn failed_audits_preserve_successful_candidate_balance_diagnostics() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FailingBalanceAudits::default(),
        balance_diagnostic_prompts(),
    )
    .unwrap();
    assert!(
        runtime
            .run_turn(&session.id, "hello", Some("failed-audits"))
            .await
            .is_err()
    );
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    let stages = storage.stages(&attempt.id).await.unwrap();
    let recognized = stages
        .iter()
        .find(|s| s.stage == "balance_recognition")
        .expect("successful candidate recognition must be recorded");
    assert!(recognized.usage.input_tokens > 0);
    assert_eq!(attempt.status, "failed");
    assert!(storage.history(&session.id).await.unwrap().is_empty());
}

/// Captures the explicit task independently of the diagnostic lane.
#[derive(Clone, Default)]
struct TypedAuditCorrector {
    tasks: Arc<Mutex<Vec<(nekos::components::review::client::AuditTask, String)>>>,
}
impl CorrectorClient for TypedAuditCorrector {
    fn model_name(&self) -> &'static str {
        "typed-audit"
    }
    fn audit_task(
        &self,
        task: nekos::components::review::client::AuditTask,
        _: &str,
        _: &str,
        context: &nekos::inference::LogicalContext,
    ) -> impl Future<Output = Result<CorrectorOutput<AuditResult>>> + Send {
        let lane = context.authority.as_ref().unwrap().lane.clone();
        self.tasks.lock().unwrap().push((task, lane.clone()));
        let revision = lane == "audit:continuity_reality";
        std::future::ready(Ok(output(AuditResult {
            proposal_rejections: vec![],
            requires_revision: task == nekos::components::review::client::AuditTask::Continuity
                && !revision,
            review: "repair".into(),
            elapsed_minutes: (task == nekos::components::review::client::AuditTask::Continuity)
                .then_some(if revision { 7 } else { 4 }),
            voice_style: None,
        })))
    }

    fn verify_context(
        &self,
        _: &str,
        _: &str,
        _: &LogicalContext,
    ) -> impl Future<Output = Result<CorrectorOutput<VerificationResult>>> + Send {
        std::future::ready(Ok(output(VerificationResult {
            proposal_rejections: vec![],
            passed: true,
            review: "accepted".into(),
        })))
    }
}
#[tokio::test]
async fn renamed_and_reordered_audits_keep_explicit_semantics_through_revision() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let mut config = prompts();
    config.corrector.audits[0].name = "a display label unrelated to continuity".into();
    config.corrector.audits.swap(0, 3);
    let corrector = TypedAuditCorrector::default();
    let tasks = corrector.tasks.clone();
    let writer = FakeWriter::successful(2);
    let runtime = Orchestrator::new(storage.clone(), writer, corrector, config).unwrap();
    let turn = runtime
        .run_turn(&session.id, "继续", Some("typed-review"))
        .await
        .unwrap();
    assert_eq!(turn.end_time, "2026-09-03T12:07:00+09:00");
    let tasks = tasks.lock().unwrap();
    assert!(tasks.iter().any(|(task, lane)| *task
        == nekos::components::review::client::AuditTask::Continuity
        && lane == "audit:a display label unrelated to continuity"));
    assert!(tasks.iter().any(|(task, lane)| *task
        == nekos::components::review::client::AuditTask::Continuity
        && lane == "audit:continuity_reality"));
}
