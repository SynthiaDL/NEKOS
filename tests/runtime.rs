use std::{
    collections::VecDeque,
    future::Future,
    sync::{Arc, Mutex},
};

use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::sync::Barrier;

use nekos::{
    Error, Result,
    model_client::{CacheOutput, CorrectorClient, ModelMetrics, ModelOutput, WriterClient},
    orchestrator::Orchestrator,
    prompt_config::{AuditPrompt, CorrectorPrompt, DirectorPrompt, PromptConfig, WriterPrompt},
    runtime_types::{
        AuditResult, DirectorKind, DirectorOption, DirectorOptionFamily, DirectorOutcome,
        DirectorPlan, DirectorResolution, DirectorResult, DirectorVisibility, TurnDraft, Usage,
        VerificationResult,
    },
    scene_file::SceneFile,
    storage::Storage,
};

#[derive(Clone)]
struct FakeWriter {
    drafts: Arc<Mutex<VecDeque<Result<TurnDraft>>>>,
    writes: Arc<Mutex<Vec<String>>>,
    cache_creations: Arc<Mutex<usize>>,
    cache_failure: Arc<Mutex<Option<String>>>,
    ready: Option<Arc<Barrier>>,
}

impl FakeWriter {
    fn new(drafts: Vec<Result<TurnDraft>>) -> Self {
        Self {
            drafts: Arc::new(Mutex::new(drafts.into())),
            writes: Arc::new(Mutex::new(Vec::new())),
            cache_creations: Arc::new(Mutex::new(0)),
            cache_failure: Arc::new(Mutex::new(None)),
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
}

impl WriterClient for FakeWriter {
    fn model_name(&self) -> &'static str {
        "fake-writer"
    }

    fn create_cache(
        &self,
        _: &str,
        _: &str,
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

    fn count_tokens(&self, _: &str) -> impl Future<Output = Result<u64>> + Send {
        std::future::ready(Ok(10))
    }

    fn write(
        &self,
        _: &str,
        input: &str,
        _: Option<&str>,
        _: bool,
    ) -> impl Future<Output = Result<ModelOutput<TurnDraft>>> + Send {
        let drafts = self.drafts.clone();
        let writes = self.writes.clone();
        let ready = self.ready.clone();
        let input = input.to_owned();
        async move {
            writes.lock().unwrap().push(input);
            if let Some(ready) = ready {
                ready.wait().await;
            }
            drafts
                .lock()
                .unwrap()
                .pop_front()
                .expect("missing fake writer result")
                .map(output)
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
                (0..turns * 4)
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

    fn audit(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &str,
        _: &str,
    ) -> impl Future<Output = Result<ModelOutput<AuditResult>>> + Send {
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

    fn verify(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &str,
        _: &str,
    ) -> impl Future<Output = Result<ModelOutput<VerificationResult>>> + Send {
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

#[derive(Clone)]
struct FakeDirectorCorrector {
    audits: Arc<Mutex<VecDeque<Result<AuditResult>>>>,
    audit_inputs: Arc<Mutex<Vec<String>>>,
    director: Arc<Mutex<VecDeque<Result<DirectorPlan>>>>,
    director_inputs: Arc<Mutex<Vec<String>>>,
    verification: Arc<Mutex<VecDeque<Result<VerificationResult>>>>,
    verification_inputs: Arc<Mutex<Vec<String>>>,
}

impl CorrectorClient for FakeDirectorCorrector {
    fn model_name(&self) -> &'static str {
        "fake-director-corrector"
    }

    fn audit(
        &self,
        _: &str,
        _: &str,
        shared_input: &str,
        _: &str,
        _: &str,
    ) -> impl Future<Output = Result<ModelOutput<AuditResult>>> + Send {
        let audits = self.audits.clone();
        self.audit_inputs
            .lock()
            .unwrap()
            .push(shared_input.to_owned());
        async move {
            audits
                .lock()
                .unwrap()
                .pop_front()
                .expect("missing fake audit")
                .map(output)
        }
    }

    fn verify(
        &self,
        _: &str,
        _: &str,
        _: &str,
        input: &str,
        _: &str,
    ) -> impl Future<Output = Result<ModelOutput<VerificationResult>>> + Send {
        let verification = self.verification.clone();
        self.verification_inputs
            .lock()
            .unwrap()
            .push(input.to_owned());
        async move {
            verification
                .lock()
                .unwrap()
                .pop_front()
                .expect("missing fake verification")
                .map(output)
        }
    }

    fn direct(
        &self,
        _: &str,
        _: &str,
        _: &str,
        input: &str,
        _: &str,
    ) -> impl Future<Output = Result<ModelOutput<DirectorPlan>>> + Send {
        let director = self.director.clone();
        self.director_inputs.lock().unwrap().push(input.to_owned());
        async move {
            director
                .lock()
                .unwrap()
                .pop_front()
                .expect("missing fake director result")
                .map(output)
        }
    }
}

fn prompts() -> PromptConfig {
    PromptConfig {
        writer: WriterPrompt {
            instructions: "writer style".into(),
            options_enabled: false,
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
        director: DirectorPrompt {
            enabled: false,
            instructions: String::new(),
            max_options: 5,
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

fn random_mechanism() -> DirectorPlan {
    DirectorPlan {
        contingency: DirectorResult {
            outcome: DirectorOutcome::Roll,
            kind: DirectorKind::RandomMechanism,
            resolution: DirectorResolution::WeightedChoice,
            question: "小鸭抽签结果是什么".into(),
            surface_fact: "两只小鸭正在水面漂浮".into(),
            reveal_condition: "immediate".into(),
            visibility: DirectorVisibility::PublicImmediately,
            known_by: Vec::new(),
            policy_basis: vec!["D6".into()],
            reason: "抽签结果不应由 Writer 选择".into(),
            options: vec![
                DirectorOption {
                    id: "yellow_first".into(),
                    fact: "黄色小鸭是一号".into(),
                    family: DirectorOptionFamily::Ordinary,
                    weight: 50,
                },
                DirectorOption {
                    id: "pink_first".into(),
                    fact: "粉色小鸭是一号".into(),
                    family: DirectorOptionFamily::Ordinary,
                    weight: 50,
                },
            ],
            permutation_items: Vec::new(),
            permutation_length: 0,
        },
        relationship_initiative: DirectorResult::no_roll("没有关系意图变量"),
    }
}

fn hidden_contingency() -> DirectorPlan {
    DirectorPlan {
        contingency: DirectorResult {
            outcome: DirectorOutcome::Roll,
            kind: DirectorKind::ExternalContingency,
            resolution: DirectorResolution::WeightedChoice,
            question: "家具今天能否送达？".into(),
            surface_fact: "时雨认为今天应该还有配送档期。".into(),
            reveal_condition: "店员查询配送系统时".into(),
            visibility: DirectorVisibility::HiddenUntilReveal,
            known_by: Vec::new(),
            policy_basis: vec!["external_dependency".into()],
            reason: "送货档期不由时雨决定。".into(),
            options: vec![
                DirectorOption {
                    id: "delivery_today".into(),
                    fact: "家具店今天仍有配送档期。".into(),
                    family: DirectorOptionFamily::Ordinary,
                    weight: 50,
                },
                DirectorOption {
                    id: "delivery_tomorrow".into(),
                    fact: "家具店最早只能明天配送。".into(),
                    family: DirectorOptionFamily::Ordinary,
                    weight: 50,
                },
            ],
            permutation_items: Vec::new(),
            permutation_length: 0,
        },
        relationship_initiative: DirectorResult::no_roll("当前没有关系机会"),
    }
}

fn output<T>(value: T) -> ModelOutput<T> {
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
            output_tokens: 5,
            visible_output_tokens: 4,
            reasoning_tokens: 1,
            total_tokens: 15,
        },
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
    let writer = FakeWriter::successful(1).with_cache_failure("cache API unavailable");
    let captured_inputs = writer.writes.clone();
    let runtime = Orchestrator::new(
        storage.clone(),
        writer,
        FakeCorrector::passing(1),
        prompts(),
    );

    let turn = runtime
        .run_turn(&session.id, "嘉祥：继续。", Some("cache-fallback"))
        .await
        .unwrap();

    assert_eq!(turn.narrative, "巧克力：主人，欢迎回来！");
    {
        let inputs = captured_inputs.lock().unwrap();
        assert!(inputs[0].contains("## 主控人物"));
        assert!(inputs[0].contains("## 已提交对话记录"));
        assert!(inputs[0].contains("## 本轮用户输入"));
    }
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    let stages = storage.stages(&attempt.id).await.unwrap();
    assert!(stages.iter().any(|stage| stage.stage == "cache_fallback"));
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
    assert_eq!(storage.stages(&attempt.id).await.unwrap().len(), 5);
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
    let corrector = FakeCorrector {
        audits: Arc::new(Mutex::new(audits)),
        verification: Arc::new(Mutex::new(VecDeque::from([Ok(VerificationResult {
            passed: true,
            review: "通过。".into(),
            elapsed_minutes: 7,
        })]))),
    };
    let runtime = Orchestrator::new(storage.clone(), writer, corrector, prompts());
    let turn = runtime.run_turn(&session.id, "hello", None).await.unwrap();
    assert_eq!(turn.narrative, "香草：修订稿。");
    assert_eq!(turn.end_time, "2026-09-03T12:07:00+09:00");
    let write_inputs = write_inputs.lock().unwrap();
    assert_eq!(write_inputs.len(), 2);
    assert!(write_inputs[1].contains("## [audit_0]"));
    assert!(write_inputs[1].contains("需要修复。"));
    assert!(!write_inputs[1].contains("## [audit_1]"));
}

#[tokio::test]
async fn director_roll_is_persisted_and_forces_writer_revision() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::new(vec![
        Ok(draft(1, "时雨把小鸭放进水里。")),
        Ok(draft(1, "时雨公布了小鸭号码。")),
    ]);
    let write_inputs = writer.writes.clone();
    let corrector = FakeDirectorCorrector {
        audits: Arc::new(Mutex::new(VecDeque::from_iter((0..4).map(|_| {
            Ok(AuditResult {
                requires_revision: false,
                review: "通过。".into(),
                elapsed_minutes: Some(1),
            })
        })))),
        audit_inputs: Arc::new(Mutex::new(Vec::new())),
        director: Arc::new(Mutex::new(VecDeque::from([Ok(random_mechanism())]))),
        director_inputs: Arc::new(Mutex::new(Vec::new())),
        verification: Arc::new(Mutex::new(VecDeque::from([Ok(VerificationResult {
            passed: true,
            review: "通过。".into(),
            elapsed_minutes: 1,
        })]))),
        verification_inputs: Arc::new(Mutex::new(Vec::new())),
    };
    let mut config = prompts();
    config.director.enabled = true;
    config.director.instructions = "director".into();
    let runtime = Orchestrator::new(storage.clone(), writer, corrector, config);

    let turn = runtime
        .run_turn(&session.id, "嘉祥：开始抽签吧。", Some("director-roll"))
        .await
        .unwrap();

    assert_eq!(turn.narrative, "时雨公布了小鸭号码。");
    let decision = storage
        .director_decision(&session.id, "director-roll#director:contingency")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        decision.linked_turn_id.as_deref(),
        Some(turn.turn_id.as_str())
    );
    let selected = decision.selected_fact.clone().unwrap();
    assert!(selected == "黄色小鸭是一号" || selected == "粉色小鸭是一号");
    {
        let inputs = write_inputs.lock().unwrap();
        assert_eq!(inputs.len(), 2);
        assert!(inputs[1].contains("## [director]"));
        assert!(inputs[1].contains(&selected));
    }
    let context = storage.load_context(&session.id).await.unwrap();
    assert_eq!(context.director_facts.len(), 1);
    assert_eq!(context.director_facts[0].fact, selected);
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    let stages = storage.stages(&attempt.id).await.unwrap();
    assert!(stages.iter().any(|stage| stage.stage == "director_plan"));
    assert!(stages.iter().any(|stage| stage.stage == "director_roll"));
    assert!(stages.iter().any(|stage| stage.stage == "writer_revision"));
}

#[tokio::test]
async fn hidden_contingency_is_applied_and_persisted() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-06T21:30:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::new(vec![
        Ok(draft(20, "时雨认为家具今天能够送到。")),
        Ok(draft(20, "时雨保留了自己的判断，准备向店员确认。")),
    ]);
    let write_inputs = writer.writes.clone();
    let director_inputs = Arc::new(Mutex::new(Vec::new()));
    let audit_inputs = Arc::new(Mutex::new(Vec::new()));
    let verification_inputs = Arc::new(Mutex::new(Vec::new()));
    let corrector = FakeDirectorCorrector {
        audits: Arc::new(Mutex::new(VecDeque::from_iter((0..4).map(|_| {
            Ok(AuditResult {
                requires_revision: false,
                review: "通过。".into(),
                elapsed_minutes: Some(20),
            })
        })))),
        audit_inputs: audit_inputs.clone(),
        director: Arc::new(Mutex::new(VecDeque::from([Ok(hidden_contingency())]))),
        director_inputs: director_inputs.clone(),
        verification: Arc::new(Mutex::new(VecDeque::from([Ok(VerificationResult {
            passed: true,
            review: "通过。".into(),
            elapsed_minutes: 20,
        })]))),
        verification_inputs: verification_inputs.clone(),
    };
    let mut config = prompts();
    config.director.enabled = true;
    config.director.instructions = "director".into();
    let runtime = Orchestrator::new(storage.clone(), writer, corrector, config);

    let turn = runtime
        .run_turn(
            &session.id,
            "嘉祥：时雨，你觉得今天能送到吗？",
            Some("hidden-contingency"),
        )
        .await
        .unwrap();

    assert_eq!(turn.narrative, "时雨保留了自己的判断，准备向店员确认。");
    assert!(director_inputs.lock().unwrap()[0].contains("contingency_check = true"));
    let decision = storage
        .director_decision(&session.id, "hidden-contingency#director:contingency")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(decision.result.kind, DirectorKind::ExternalContingency);
    assert_eq!(
        decision.result.visibility,
        DirectorVisibility::HiddenUntilReveal
    );
    let selected = decision.selected_fact.as_deref().unwrap();
    let captured_inputs = write_inputs.lock().unwrap();
    assert!(captured_inputs[1].contains(selected));
    assert!(captured_inputs[1].contains("当前事实只作为隐藏世界状态"));
    assert!(
        audit_inputs
            .lock()
            .unwrap()
            .iter()
            .all(|input| input.contains(selected))
    );
    assert!(verification_inputs.lock().unwrap()[0].contains(selected));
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
    let corrector = FakeCorrector {
        audits: Arc::new(Mutex::new(audits)),
        verification: Arc::new(Mutex::new(VecDeque::from([
            Ok(VerificationResult {
                passed: false,
                review: "仍有一句职责残留。".into(),
                elapsed_minutes: 6,
            }),
            Ok(VerificationResult {
                passed: true,
                review: "通过。".into(),
                elapsed_minutes: 9,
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
    let writer = FakeWriter::successful(3);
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
