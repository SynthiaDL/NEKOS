use nekos::role_client::CorrectorOutput;
use nekos::role_client::WriterOutput;
use std::{
    collections::VecDeque,
    future::Future,
    sync::{Arc, Mutex},
};

use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::sync::Barrier;

use nekos::{
    Error, Result,
    llm::ModelContent,
    llm::{CacheFuture, CacheOutput, ExplicitCache},
    llm::{ModelMetrics, ModelOutput},
    orchestrator::Orchestrator,
    prompt_config::{AuditPrompt, CorrectorPrompt, PromptConfig, WriterPrompt},
    role_client::{CorrectorClient, CorrectorScope, WriterClient},
    runtime_types::{AuditResult, TurnDraft, Usage, VerificationResult},
    scene_file::SceneFile,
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

    fn explicit_cache(&self) -> Option<&dyn ExplicitCache> {
        (self.cache_mode == WriterCacheMode::Explicit).then_some(self)
    }
    fn write(
        &self,
        _: &str,
        history: &[ModelContent],
        input: &str,
        _: Option<&str>,
        _: bool,
        _: bool,
    ) -> impl Future<Output = Result<WriterOutput<TurnDraft>>> + Send {
        let drafts = self.drafts.clone();
        let writes = self.writes.clone();
        let histories = self.histories.clone();
        let ready = self.ready.clone();
        let input = input.to_owned();
        let history = history.to_vec();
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

    fn audit_scoped(
        &self,
        _: CorrectorScope,
        _: &str,
        _: &str,
        _: &str,
        _: &str,
        _: &str,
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

    fn verify_scoped(
        &self,
        _: CorrectorScope,
        _: &str,
        _: &str,
        _: &str,
        _: &str,
        _: &str,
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
            options_enabled: false,
            thinking_enabled: true,
            revision_thought_signatures: true,
        },
        corrector: CorrectorPrompt {
            instructions: "critic".into(),
            audits: (0..4)
                .map(|index| AuditPrompt {
                    name: format!("audit_{index}"),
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
            question: format!("question {index}"),
            full_context: index == 0,
        })
        .collect();
    prompts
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
async fn successful_turn_atomically_commits_and_reuses_explicit_cache() {
    let (_directory, storage) = database().await;
    let session = storage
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
    );

    let first = runtime
        .run_turn(&session.id, "嘉祥：我回来了。", Some("request-1"))
        .await
        .unwrap();
    let second = runtime
        .run_turn(&session.id, "嘉祥：下午好。", Some("request-2"))
        .await
        .unwrap();
    let context = storage.load_context(&session.id).await.unwrap();

    assert_eq!(first.end_time, "2026-09-03T12:01:00+09:00");
    assert_eq!(second.end_time, "2026-09-03T12:02:00+09:00");
    assert_eq!(context.transcript.len(), 2);
    assert_eq!(*creations.lock().unwrap(), 1);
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
    assert!(histories[0].is_empty());
    assert_eq!(histories[1].len(), 2);
    assert_eq!(histories[1][0].role, "user");
    assert_eq!(histories[1][1].role, "model");
    assert!(histories[1][1].parts[0].get("thoughtSignature").is_none());
}

#[tokio::test]
async fn inline_writer_skips_explicit_cache_and_replays_full_history() {
    let (_directory, storage) = database().await;
    let session = storage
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
    );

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
        assert_eq!(histories[1].len(), 2);
    }
    let attempts = storage.attempts(&session.id).await.unwrap();
    for attempt in attempts {
        let stages = storage.stages(&attempt.id).await.unwrap();
        assert!(
            stages
                .iter()
                .any(|stage| { stage.stage == "cache_inline" && stage.provider == "openrouter" })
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
    let session = storage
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
    );

    let first = runtime
        .run_turn(&session.id, "第一轮", Some("signature-off-1"))
        .await
        .unwrap();
    runtime
        .run_turn(&session.id, "第二轮", Some("signature-off-2"))
        .await
        .unwrap();

    let stored = storage
        .writer_response(&first.turn_id, "fake-writer")
        .await
        .unwrap()
        .unwrap();
    assert!(stored.parts[0].get("thoughtSignature").is_none());
    let histories = histories.lock().unwrap();
    assert_eq!(histories[1].len(), 2);
    assert!(histories[1][1].parts[0].get("thoughtSignature").is_none());
}

#[tokio::test]
async fn passing_continuity_audit_overrides_writer_elapsed_time() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::new(vec![Ok(draft(99, "香草：很快就好。"))]),
        FakeCorrector::passing(1),
        prompts(),
    );

    let turn = runtime.run_turn(&session.id, "hello", None).await.unwrap();

    assert_eq!(turn.end_time, "2026-09-03T12:01:00+09:00");
}

#[tokio::test]
async fn cache_creation_failure_falls_back_to_inline_writer_context() {
    let (_directory, storage) = database().await;
    let session = storage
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
    );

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
    assert!(stages.iter().any(|stage| stage.stage == "cache_fallback"));
    let histories = histories.lock().unwrap();
    assert!(
        histories[0][0].parts[0]["text"]
            .as_str()
            .unwrap()
            .contains("## 主控人物")
    );
    assert!(
        !histories[1][0].parts[0]["text"]
            .as_str()
            .unwrap()
            .contains("已提交对话记录\n\n（无）")
    );
    assert_eq!(histories[1].len(), 2);
    assert!(histories[1][1].parts[0].get("thoughtSignature").is_none());
}

#[tokio::test]
async fn request_id_is_idempotent_and_committed_once() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        prompts(),
    );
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
    let first_session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let second_session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(2),
        FakeCorrector::passing(2),
        prompts(),
    );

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
    let first_session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let second_session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(2),
        FakeCorrector::passing(2),
        prompts(),
    );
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
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector {
            audits: Arc::new(Mutex::new(VecDeque::from_iter((0..5).map(|_| {
                Ok(AuditResult {
                    requires_revision: false,
                    review: "通过。".into(),
                    elapsed_minutes: Some(1),
                })
            })))),
            verification: Arc::new(Mutex::new(VecDeque::new())),
        },
        prompts_with_audit_count(5),
    );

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
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let corrector = FakeCorrector {
        audits: Arc::new(Mutex::new(VecDeque::from([
            Err(Error::InvalidModelOutput("audit failed".into())),
            Ok(AuditResult {
                requires_revision: false,
                review: "通过。".into(),
                elapsed_minutes: Some(1),
            }),
            Ok(AuditResult {
                requires_revision: false,
                review: "通过。".into(),
                elapsed_minutes: Some(1),
            }),
            Ok(AuditResult {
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
    );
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
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let pass = || {
        Ok(AuditResult {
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
    );
    assert!(runtime.run_turn(&session.id, "hello", None).await.is_err());
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    assert_eq!(attempt.status, "failed");
    let stages = storage.stages(&attempt.id).await.unwrap();
    assert_eq!(stages.len(), 6);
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
        async fn audit_scoped(
            &self,
            _: CorrectorScope,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
        ) -> Result<CorrectorOutput<AuditResult>> {
            if self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                self.release.notified().await;
                return Err(Error::RequestTimeout("slow audit".into()));
            }
            Ok(output(AuditResult {
                requires_revision: false,
                review: "pass".into(),
                elapsed_minutes: Some(1),
            }))
        }
        fn verify_scoped(
            &self,
            _: CorrectorScope,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
        ) -> impl Future<Output = Result<CorrectorOutput<VerificationResult>>> + Send {
            std::future::ready(Err(Error::InvalidModelOutput(
                "unexpected verification".into(),
            )))
        }
    }
    let (_dir, storage) = database().await;
    let session = storage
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
    );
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
    let session = storage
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
        requires_revision: true,
        review: "需要修复。".into(),
        elapsed_minutes: Some(4),
    }));
    for _ in 0..3 {
        audits.push_back(Ok(AuditResult {
            requires_revision: false,
            review: "通过。".into(),
            elapsed_minutes: Some(1),
        }));
    }
    audits.push_back(Ok(AuditResult {
        requires_revision: false,
        review: "通过。".into(),
        elapsed_minutes: Some(7),
    }));
    let corrector = FakeCorrector {
        audits: Arc::new(Mutex::new(audits)),
        verification: Arc::new(Mutex::new(VecDeque::from([Ok(VerificationResult {
            passed: true,
            review: "通过。".into(),
        })]))),
    };
    let runtime = Orchestrator::new(storage.clone(), writer, corrector, prompts());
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
        assert!(histories[0].is_empty());
        assert_eq!(histories[1].len(), 2);
        assert_eq!(
            histories[1][1].parts[0]["thoughtSignature"],
            "signature:香草：初稿。"
        );
    }
    let stored = storage
        .writer_response(&turn.turn_id, "fake-writer")
        .await
        .unwrap()
        .unwrap();
    assert!(stored.parts[0].get("thoughtSignature").is_none());
}

#[tokio::test]
async fn failed_verification_gets_another_targeted_revision() {
    let (_directory, storage) = database().await;
    let session = storage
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
        requires_revision: true,
        review: "删除职责表达。".into(),
        elapsed_minutes: Some(4),
    }));
    for _ in 0..3 {
        audits.push_back(Ok(AuditResult {
            requires_revision: false,
            review: "通过。".into(),
            elapsed_minutes: Some(1),
        }));
    }
    audits.push_back(Ok(AuditResult {
        requires_revision: false,
        review: "通过。".into(),
        elapsed_minutes: Some(9),
    }));
    let corrector = FakeCorrector {
        audits: Arc::new(Mutex::new(audits)),
        verification: Arc::new(Mutex::new(VecDeque::from([
            Ok(VerificationResult {
                passed: false,
                review: "仍有一句职责残留。".into(),
            }),
            Ok(VerificationResult {
                passed: true,
                review: "通过。".into(),
            }),
        ]))),
    };
    let runtime = Orchestrator::new(storage.clone(), writer, corrector, prompts());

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
    assert_eq!(histories[1].len(), 2);
    assert_eq!(histories[2].len(), 4);
    assert_eq!(
        histories[2][1].parts[0]["thoughtSignature"],
        "signature:香草：初稿。"
    );
    assert_eq!(
        histories[2][3].parts[0]["thoughtSignature"],
        "signature:香草：仍有残留。"
    );
}

#[tokio::test]
async fn concurrent_turns_from_same_parent_cannot_both_commit() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let ready = Arc::new(Barrier::new(2));
    let first = Orchestrator::new(
        storage.clone(),
        FakeWriter::concurrent(ready.clone()),
        FakeCorrector::passing(1),
        prompts(),
    );
    let second = Orchestrator::new(
        storage.clone(),
        FakeWriter::concurrent(ready),
        FakeCorrector::passing(1),
        prompts(),
    );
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
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let ready = Arc::new(Barrier::new(2));
    let first = Orchestrator::new(
        storage.clone(),
        FakeWriter::concurrent(ready.clone()),
        FakeCorrector::passing(1),
        prompts(),
    );
    let second = Orchestrator::new(
        storage.clone(),
        FakeWriter::concurrent(ready),
        FakeCorrector::passing(1),
        prompts(),
    );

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
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "canon", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(2),
        FakeCorrector::passing(2),
        prompts(),
    );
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
    let context = storage.load_context(&fork.id).await.unwrap();
    assert_eq!(fork.player_character, "嘉祥");
    assert_eq!(fork.last_turn_id.as_deref(), Some(first.turn_id.as_str()));
    assert_eq!(context.transcript.len(), 1);
    assert_eq!(context.current_time, first.end_time);
    assert_eq!(context.character_canon, "canon");
}

#[tokio::test]
async fn fork_reuses_compatible_writer_cache_from_root_family() {
    let (_directory, storage) = database().await;
    let session = storage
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
    );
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
    assert_eq!(*writer.cache_creations.lock().unwrap(), 1);
    assert_eq!(
        storage.load_context(&fork.id).await.unwrap().transcript[0]
            .turn
            .id,
        first.turn_id
    );
    let histories = histories.lock().unwrap();
    assert_eq!(histories[2].len(), 2);
    assert!(histories[2][1].parts[0].get("thoughtSignature").is_none());
}

#[tokio::test]
async fn history_search_is_confined_to_turn_chain() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        prompts(),
    );
    let turn = runtime
        .run_turn(&session.id, "嘉祥拿起钥匙。", None)
        .await
        .unwrap();
    assert_eq!(
        storage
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
        storage
            .search_history(&fork.id, "钥匙")
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn scene_supplies_context_canon_and_time_without_synthetic_turn() {
    let (_directory, storage) = database().await;
    storage.import_scene(bakery_scene()).await.unwrap();
    assert!(storage.import_scene(bakery_scene()).await.is_err());
    let session = storage
        .create_session_from_scene("bakery-noon", "嘉祥")
        .await
        .unwrap();
    let context = storage.load_context(&session.id).await.unwrap();
    assert_eq!(context.current_time, "2026-09-03T12:00:00+09:00");
    assert!(context.scene_context.contains("嘉祥回到店里"));
    assert_eq!(context.character_canon, "巧克力很活泼。");
    assert!(context.transcript.is_empty());
}

#[tokio::test]
async fn empty_input_runs_the_normal_writer_corrector_pipeline() {
    let (_directory, storage) = database().await;
    let session = storage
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
    );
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
        storage
            .create_session("2026-09-03T12:00:00+09:00", "", "")
            .await
            .is_err()
    );
    let session = storage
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
struct EndpointClient {
    calls: Arc<Mutex<Vec<String>>>,
    invalid: bool,
    malformed: bool,
    persistent_invalid: bool,
    facts: Arc<Mutex<nekos::drama_events::FactReview>>,
}
impl nekos::llm::StructuredClient for EndpointClient {
    fn model_name(&self) -> &'static str {
        "endpoint-fixture"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete<'a>(
        &'a self,
        r: &'a nekos::llm::StructuredRequest,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<ModelOutput<serde_json::Value>>> + Send + 'a>>
    {
        Box::pin(async move {
            let mut calls = self.calls.lock().unwrap();
            calls.push(r.input.text());
            let input: serde_json::Value = serde_json::from_str(&r.input.text())?;
            if self.malformed && input.get("protocol_correction").is_none() {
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
                let at = nekos::world::timestamp(input["committed_time"].as_str().unwrap())?;
                (at + Duration::hours(2)).format(&Rfc3339).unwrap()
            } else {
                input["committed_time"].as_str().unwrap().into()
            };
            let state = &input["drama"]["state"];
            let reviews = ["main", "parallel"].iter().filter_map(|slot| state[*slot].get("episode")).map(|e| {
                serde_json::json!({"episode_id":e["id"],"status":"pending","evidence":e["selections"].as_array().unwrap().iter().map(|s| serde_json::json!({"actor":s["actor"],"facet_id":s["facet"]["id"],"realized":false,"turn":null,"observation":"not yet performed"})).collect::<Vec<_>>(),"established_interaction":"","reason":"pending"})
            }).collect::<Vec<_>>();
            let assessment = serde_json::json!({"metrics": if input["drama"]["metrics_ready"] == true {serde_json::json!({"expression":"mostly_changing","persona_facets":"mostly_changing","interaction_topology":"mostly_changing"})} else {serde_json::Value::Null}, "reviews":reviews,
                "eligibility":chars.iter().map(|a| serde_json::json!({"actor":a,"available":true,"perception_basis":"at scene","exclusions":[]})).collect::<Vec<_>>(),
                "modes":(["branch","insert","interrupt","natural_transition"].iter().map(|m|serde_json::json!({"mode":m,"available":true,"exclusion_reason":null})).collect::<Vec<_>>()),"block_new_reason":null,"facts":*self.facts.lock().unwrap()});
            Ok(output(
                serde_json::json!({"background":{"target_time":time,"foreground":foreground,"updates":[],"visible":[]},"drama":assessment,"appearances":input["drama"]["appearance_turns"].as_array().unwrap().iter().map(|t|serde_json::json!({"turn":t["turn"],"facets":[]})).collect::<Vec<_>>()}),
            ))
        })
    }
}
fn endpoint_prompts() -> PromptConfig {
    let mut p = prompts();
    let production = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    p.planner = production.planner;
    p.drama_designer = production.drama_designer;
    p.drama_designer.as_mut().unwrap().turn_pressure = 12.0;
    // These endpoint-only regressions deliberately avoid the opt-in creative call.
    for f in &mut p.drama_designer.as_mut().unwrap().facets {
        f.profiles
            .retain(|p| p.scale == nekos::drama_realization::Scale::Moment);
    }
    p
}

#[derive(Clone, Default)]
struct CreativeClient {
    calls: Arc<Mutex<Vec<serde_json::Value>>>,
    empty: bool,
    slow: bool,
}
impl nekos::llm::StructuredClient for CreativeClient {
    fn model_name(&self) -> &'static str {
        "creative-fixture"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete<'a>(
        &'a self,
        r: &'a nekos::llm::StructuredRequest,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<ModelOutput<serde_json::Value>>> + Send + 'a>>
    {
        Box::pin(async move {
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
                let selected: Vec<_> = input["task"]["episode"]["selections"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|s| s["realization"]["scale"] == "event_opening")
                    .map(|s| s["actor"].clone())
                    .collect();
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
            .retain(|p| p.scale == nekos::drama_realization::Scale::EventOpening);
    }
    p
}
#[tokio::test]
async fn event_preparation_replays_across_writer_failure_and_fork_inherits_slots() {
    let (_dir, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "海滩", "嘉祥")
        .await
        .unwrap();
    let planner = EndpointClient::default();
    let creator = CreativeClient::default();
    let config = event_prompts();
    let initial = storage.world_state(&session).await.unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::new(vec![Err(Error::InvalidModelOutput("writer failed".into()))]),
        FakeCorrector::passing(1),
        config.clone(),
    )
    .with_planner(Arc::new(planner.clone()))
    .with_event_designer(Arc::new(creator.clone()));
    assert!(
        runtime
            .run_turn(&session.id, "", Some("fail"))
            .await
            .is_err()
    );
    assert_eq!(storage.world_state(&session).await.unwrap(), initial);
    assert_eq!(creator.calls.lock().unwrap().len(), 1);
    let writer = FakeWriter::successful(2);
    let received_inputs = writer.writes.clone();
    let runtime = Orchestrator::new(storage.clone(), writer, FakeCorrector::passing(2), config)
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
    assert_eq!(planner.calls.lock().unwrap().len(), 2);
    let state = storage
        .world_state(&storage.get_session(&session.id).await.unwrap())
        .await
        .unwrap();
    assert!(
        state
            .drama
            .as_ref()
            .unwrap()
            .main
            .as_ref()
            .unwrap()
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
    let fork = storage
        .fork_before_with_world(&session.id, &second.turn_id)
        .await
        .unwrap();
    let mut boundary = storage.get_session(&session.id).await.unwrap();
    boundary.last_turn_id = Some(first.turn_id);
    assert_eq!(
        storage.world_state(&fork).await.unwrap(),
        storage.world_state(&boundary).await.unwrap()
    );
}
#[tokio::test]
async fn no_opening_candidates_keeps_pressure_and_allocation_history_untouched() {
    let (_dir, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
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
    .with_planner(Arc::new(EndpointClient::default()))
    .with_event_designer(Arc::new(creator));
    runtime
        .run_turn(&session.id, "", Some("one"))
        .await
        .unwrap();
    let state = storage
        .world_state(&storage.get_session(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert!((state.pressure - 12.0).abs() < f64::EPSILON);
    assert!(state.history.is_empty());
    assert!(state.facet_history.is_empty());
    assert!(state.missed_facets.is_empty());
    assert!(state.main.is_none());
    assert!(state.pending_allocation.is_none());
}
#[tokio::test]
async fn creative_timeout_does_not_commit_world_or_consume_draws() {
    let (_dir, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let before = storage.world_state(&session).await.unwrap();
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
    .with_planner(Arc::new(EndpointClient::default()))
    .with_event_designer(Arc::new(CreativeClient {
        slow: true,
        ..Default::default()
    }));
    assert!(matches!(
        runtime.run_turn(&session.id, "", Some("timeout")).await,
        Err(Error::RequestTimeout(_))
    ));
    assert_eq!(storage.world_state(&session).await.unwrap(), before);
    assert!(storage.history(&session.id).await.unwrap().is_empty());
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn actual_event_close_setup_establishment_and_priority_payoff_use_final_text() {
    use nekos::drama_events::*;
    let (_dir, storage) = database().await;
    let session = storage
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
        .with_planner(Arc::new(planner.clone()))
        .with_event_designer(Arc::new(creator.clone()));
    runtime
        .run_turn(&session.id, "", Some("start"))
        .await
        .unwrap();
    let cite = |turn, quote: &str| Citation {
        turn,
        quote: quote.into(),
    };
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
        evidence: vec![cite(1, "发现贝壳了，我想做挂件。")],
    };
    planner.facts.lock().unwrap().events = vec![actual.clone()];
    runtime
        .run_turn(&session.id, "", Some("finish"))
        .await
        .unwrap();
    actual.status = EventStatus::Completed;
    actual.unresolved.clear();
    actual.changes.push("挂件做好".into());
    actual.evidence.push(cite(2, "挂件做好了。"));
    planner.facts.lock().unwrap().events = vec![actual];
    runtime
        .run_turn(&session.id, "", Some("setup"))
        .await
        .unwrap();
    let state = storage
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
    planner.facts.lock().unwrap().hooks = vec![HookReview {
        id: id.clone(),
        status: HookStatus::Ready,
        evidence: vec![cite(3, "我把挂件收好了。")],
        reason: "挂件已收好，可以展示".into(),
    }];
    runtime
        .run_turn(&session.id, "", Some("payoff"))
        .await
        .unwrap();
    assert_eq!(creator.calls.lock().unwrap().len(), 2);
    assert_eq!(creator.calls.lock().unwrap()[1]["phase"], "payoff");
    let state = storage
        .world_state(&storage.get_session(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert!(state.history.is_empty()); // Priority payoff is not a facet allocation.
    assert_eq!(state.creative.hooks[0].status, HookStatus::Ready); // No uncommitted success.
    assert!(received_inputs.lock().unwrap()[3].contains("payoff_opening"));
    planner.facts.lock().unwrap().hooks = vec![HookReview {
        id,
        status: HookStatus::Recovered,
        evidence: vec![cite(3, "我把挂件收好了。"), cite(4, "大家看看我的挂件！")],
        reason: "已经实际展示".into(),
    }];
    runtime
        .run_turn(&session.id, "", Some("record"))
        .await
        .unwrap();
    let state = storage
        .world_state(&storage.get_session(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert_eq!(state.creative.hooks[0].status, HookStatus::Recovered);
    assert_eq!(creator.calls.lock().unwrap().len(), 2);
    assert_eq!(planner.calls.lock().unwrap().len(), 5);
}
#[tokio::test]
async fn v10_endpoint_replay_commit_fork_and_incremental_markers() {
    let (_dir, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let initial = storage.world_state(&session).await.unwrap();
    let planner = EndpointClient::default();
    let config = endpoint_prompts();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::new(vec![Err(Error::InvalidModelOutput("writer failed".into()))]),
        FakeCorrector::passing(1),
        config.clone(),
    )
    .with_planner(Arc::new(planner.clone()));
    assert!(
        runtime
            .run_turn(&session.id, "", Some("failed"))
            .await
            .is_err()
    );
    assert_eq!(storage.world_state(&session).await.unwrap(), initial);
    assert_eq!(planner.calls.lock().unwrap().len(), 1);
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeWriter::successful(2),
        FakeCorrector::passing(2),
        config,
    )
    .with_planner(Arc::new(planner.clone()));
    let first = runtime
        .run_turn(&session.id, "", Some("first"))
        .await
        .unwrap();
    assert_eq!(planner.calls.lock().unwrap().len(), 1);
    let state = storage
        .world_state(&storage.get_session(&session.id).await.unwrap())
        .await
        .unwrap();
    assert!(state.drama.as_ref().unwrap().main.is_some());
    let second = runtime
        .run_turn(&session.id, "继续", Some("second"))
        .await
        .unwrap();
    let markers = storage
        .canonical_markers_after(&session.id, Some(&first.turn_id))
        .await
        .unwrap();
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0].0, second.turn_id);
    assert!(
        storage
            .canonical_markers_after(&session.id, Some(&second.turn_id))
            .await
            .unwrap()
            .is_empty()
    );
    let fork = storage
        .fork_before_with_world(&session.id, &second.turn_id)
        .await
        .unwrap();
    assert_eq!(storage.world_state(&fork).await.unwrap(), state);
    let markers = storage
        .canonical_markers_after(&fork.id, None)
        .await
        .unwrap();
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0].0, first.turn_id);
}
#[tokio::test]
#[allow(clippy::similar_names)]
async fn v10_endpoint_repairs_atomically_and_audits_from_jump_endpoint() {
    let (_dir, storage) = database().await;
    let session = storage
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
    .with_planner(Arc::new(planner.clone()));
    let turn = runtime.run_turn(&session.id, "跳时", None).await.unwrap();
    assert_eq!(planner.calls.lock().unwrap().len(), 2);
    assert_eq!(
        nekos::world::timestamp(&turn.end_time).unwrap(),
        nekos::world::timestamp("2026-09-03T14:01:00+09:00").unwrap()
    );
    assert!(writes.lock().unwrap()[0].contains("narrative_start_time"));
    let stages = storage
        .stages(&storage.attempts(&session.id).await.unwrap()[0].id)
        .await
        .unwrap();
    assert!(stages.iter().any(|s| s.stage == "background_invalid"));
}
#[tokio::test]
async fn existing_v10_snapshots_are_rejected_without_rewriting_them() {
    let (dir, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let db = tokio_rusqlite::rusqlite::Connection::open(dir.path().join("world.sqlite3")).unwrap();
    let legacy = serde_json::json!({"version":1,"background":{"actors":{},"foreground":[]},"drama_v2":nekos::drama::InterventionState::default(),"drama":null,"activities":[],"draws":[],"events":[],"focus_history":[],"through_time":null,"observed_through_turn_id":null});
    db.execute(
        "UPDATE activity_initial_states SET state_json=?1 WHERE session_id=?2",
        tokio_rusqlite::rusqlite::params![legacy.to_string(), session.id],
    )
    .unwrap();
    assert!(matches!(
        storage.world_state(&session).await,
        Err(Error::IncompatibleWorldState)
    ));
    let mut legacy = legacy;
    legacy["background"] = serde_json::Value::Null;
    db.execute(
        "UPDATE activity_initial_states SET state_json=?1 WHERE session_id=?2",
        tokio_rusqlite::rusqlite::params![legacy.to_string(), session.id],
    )
    .unwrap();
    assert!(matches!(
        storage.world_state(&session).await,
        Err(Error::IncompatibleWorldState)
    ));
}

#[tokio::test]
async fn schema_errors_use_the_same_bounded_repair_path() {
    let (_dir, storage) = database().await;
    let session = storage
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
    .with_planner(Arc::new(planner.clone()));
    runtime.run_turn(&session.id, "", None).await.unwrap();
    assert_eq!(planner.calls.lock().unwrap().len(), 2);
    let stages = storage
        .stages(&storage.attempts(&session.id).await.unwrap()[0].id)
        .await
        .unwrap();
    assert!(
        stages
            .iter()
            .any(|s| s.stage == "background_validation_error"
                && s.output.contains("schema mismatch"))
    );
}

#[tokio::test]
async fn exhausted_endpoint_repairs_commit_no_world_or_writer_state() {
    let (_dir, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let before = storage.world_state(&session).await.unwrap();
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
    .with_planner(Arc::new(planner.clone()));
    assert!(runtime.run_turn(&session.id, "", None).await.is_err());
    assert_eq!(planner.calls.lock().unwrap().len(), 3);
    assert!(generated.lock().unwrap().is_empty());
    assert_eq!(
        storage
            .world_state(&storage.get_session(&session.id).await.unwrap())
            .await
            .unwrap(),
        before
    );
    assert!(
        storage
            .canonical_markers_after(&session.id, None)
            .await
            .unwrap()
            .is_empty()
    );
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    assert_eq!(attempt.status, "failed");
    assert_eq!(
        storage
            .stages(&attempt.id)
            .await
            .unwrap()
            .iter()
            .filter(|s| s.stage == "background_invalid")
            .count(),
        3
    );
}
