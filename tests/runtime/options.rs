use crate::common::{StartupFixture, checked_planning, load_config};
use nekos::components::planning::PlanningTask;
use nekos::components::planning::background::BackgroundAction;
use nekos::components::planning::drama::events::{
    ActualEvent, ComedyBeatMode, ComedyOpening, EventStatus, Hook, HookCandidate, HookStatus,
    RunningGag, RunningGagOrigin, RunningGagStatus, SelectedComedyBeat, StandaloneComedyKind,
};
use nekos::components::planning::drama::{Direction, DirectionCore, Status as DirectionStatus};
use nekos::components::planning::persistence::{planning_document, planning_state};
use nekos::components::sessions::create_session;
use nekos::orchestrator::{Clients, Orchestrator, TurnProgress};
use nekos_contracts::Usage;
use nekos_contracts::persistence::{AttemptKind, AttemptStatus};
use nekos_inference::types::{
    CacheFuture, ModelMetrics, ModelOutput, NativeOutput, StructuredClient, StructuredRequest,
};
use nekos_storage::Storage;
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct ScriptedOptionsClient {
    responses: Arc<Mutex<VecDeque<Value>>>,
    requests: Arc<Mutex<Vec<StructuredRequest>>>,
}

impl ScriptedOptionsClient {
    fn new(responses: Vec<Value>) -> Self {
        Self {
            responses: Arc::new(Mutex::new(VecDeque::from(responses))),
            requests: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl StructuredClient for ScriptedOptionsClient {
    fn model_name(&self) -> &'static str {
        "scripted-options-model"
    }

    fn backend_name(&self) -> &'static str {
        "fixture"
    }

    fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
        self.requests.lock().unwrap().push(request);
        let value = self
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("scripted options response available");
        Box::pin(async move {
            Ok(ModelOutput {
                value,
                usage: Usage {
                    input_tokens: 15,
                    output_tokens: 9,
                    total_tokens: 24,
                    ..Usage::ZERO
                },
                metrics: ModelMetrics {
                    duration_ms: 12,
                    request_attempts: 1,
                    retry_wait_ms: 0,
                    ..ModelMetrics::default()
                },
                input: None,
                context: (),
            })
        })
    }

    fn complete_native(&self, request: StructuredRequest) -> CacheFuture<'_, NativeOutput<Value>> {
        Box::pin(async move { Ok(self.complete(request).await?.with_context(None)) })
    }
}

#[derive(Clone)]
struct UnusedTurnClient;

impl StructuredClient for UnusedTurnClient {
    fn model_name(&self) -> &'static str {
        "unused-turn"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete(&self, _: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
        panic!("unused turn client should not be called")
    }
}

fn fixture_with_options(
    runtime_fixture: &crate::common::RuntimeFixture,
    enabled: bool,
    option_count: usize,
    repair_attempts: usize,
) -> StartupFixture {
    let mut cfg = load_config(Path::new("runtime.toml"), runtime_fixture).unwrap();
    cfg.review.expression_tasks = std::mem::take(&mut cfg.review.expression_tasks)
        .into_iter()
        .map(|task| {
            let mut task = task.into_unchecked();
            task.enabled = false;
            task.writer_model = "unused-turn".into();
            task.check().unwrap()
        })
        .collect();
    cfg.review.repetition.enabled = false;
    cfg.options.enabled = enabled;
    cfg.options.option_count = option_count;
    cfg.options.protocol_repair_attempts = repair_attempts;
    cfg
}

fn build_orchestrator(
    storage: Storage,
    cfg: StartupFixture,
    options_client: Option<Box<dyn StructuredClient>>,
) -> Orchestrator<UnusedTurnClient, UnusedTurnClient, crate::common::TestPlanningClient> {
    let planner = checked_planning(cfg.planner, cfg.drama_designer).unwrap();
    let planning_clients: BTreeMap<PlanningTask, crate::common::TestPlanningClient> = planner
        .as_ref()
        .map(|p| {
            use strum::VariantArray;
            PlanningTask::VARIANTS
                .iter()
                .copied()
                .filter(|t| p.enabled(*t))
                .map(|t| {
                    (
                        t,
                        crate::common::TestPlanningClient(Arc::new(UnusedTurnClient)),
                    )
                })
                .collect()
        })
        .unwrap_or_default();

    let clients = Clients {
        draft: UnusedTurnClient,
        revision: UnusedTurnClient,
        audits: cfg
            .review
            .audits
            .iter()
            .map(|a| (a.id.clone(), UnusedTurnClient))
            .collect(),
        verification: UnusedTurnClient,
        revision_continuity: UnusedTurnClient,
        expression_tasks: BTreeMap::new(),
        repetition: None,
        options: options_client,
        planning: planning_clients,
    };
    Orchestrator::new(
        storage,
        clients,
        cfg.workflow.check().unwrap(),
        planner,
        cfg.writer.check().unwrap(),
        cfg.revision_writer.check().unwrap(),
        cfg.review.check().unwrap(),
        cfg.options.check().unwrap(),
    )
    .unwrap()
}

#[tokio::test]
async fn run_options_rejects_when_disabled() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::open(dir.path().join("disabled.sqlite3"))
        .await
        .unwrap();
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let cfg = fixture_with_options(&runtime_fixture, false, 2, 1);
    let orchestrator = build_orchestrator(storage, cfg, None);

    let err = orchestrator
        .run_options(&session.id, None, "req-disabled")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("已禁用"), "{err}");
}

#[tokio::test]
async fn run_options_records_repair_stages_on_success_and_on_exhausted_failure() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::open(dir.path().join("repair.sqlite3"))
        .await
        .unwrap();
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();

    let bad_npc = json!({
        "options": [
            {"input": "巧克力：主人早安！", "note": null},
            {"input": "嘉祥：早安。", "note": null}
        ]
    });
    let valid = json!({
        "options": [
            {"input": "嘉祥：先检查烤箱温度。", "note": "确认预热"},
            {"input": "[整理围裙]", "note": null}
        ]
    });

    let client = ScriptedOptionsClient::new(vec![
        bad_npc.clone(),
        valid.clone(),
        bad_npc.clone(),
        bad_npc,
    ]);
    let mut cfg = fixture_with_options(&runtime_fixture, true, 2, 1);
    cfg.planner = None;
    cfg.drama_designer = None;
    let orchestrator = build_orchestrator(storage.clone(), cfg, Some(Box::new(client)));

    let progress_events = Arc::new(Mutex::new(Vec::new()));
    let progress_clone = Arc::clone(&progress_events);
    let stored = orchestrator
        .run_options_cancellable(
            &session.id,
            Some("  帮我想想开场  "),
            "req-repair-ok",
            &move |p| progress_clone.lock().unwrap().push(p),
            None,
        )
        .await
        .unwrap();

    assert_eq!(stored.options.len(), 2);
    assert_eq!(stored.player_hint.as_deref(), Some("帮我想想开场"));
    assert_eq!(
        *progress_events.lock().unwrap(),
        vec![TurnProgress::OptionsGeneration]
    );

    let attempts = storage.attempts(&session.id).await.unwrap();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].kind, AttemptKind::Options);
    assert_eq!(attempts[0].status, AttemptStatus::Completed);
    assert!(attempts[0].linked_turn_id.is_none());

    let stages = storage.stages(&attempts[0].id).await.unwrap();
    assert_eq!(stages.len(), 2);
    assert_eq!(stages[0].stage, "options_generation");
    assert_eq!(stages[1].stage, "options_repair_1");
    assert!(stages[0].input.is_some());
    assert!(stages[1].input.is_some());
    assert_eq!(stages[0].usage.total_tokens, 24);
    assert_eq!(stages[1].duration_ms, 12);

    // Exhausted repair budget still persists both stages and marks AttemptStatus::Failed.
    let err = orchestrator
        .run_options(&session.id, None, "req-repair-fail")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("巧克力"), "{err}");

    let attempts = storage.attempts(&session.id).await.unwrap();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[1].kind, AttemptKind::Options);
    assert!(matches!(attempts[1].status, AttemptStatus::Failed { .. }));
    assert!(attempts[1].linked_turn_id.is_none());
    let fail_stages = storage.stages(&attempts[1].id).await.unwrap();
    assert_eq!(fail_stages.len(), 2);
    assert_eq!(fail_stages[0].stage, "options_generation");
    assert_eq!(fail_stages[1].stage, "options_repair_1");
}

#[tokio::test]
async fn run_options_projects_epistemic_world_view_without_spoilers() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::open(dir.path().join("epistemic.sqlite3"))
        .await
        .unwrap();
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();

    // Seed PlanningState with foreground, actual_events, and hidden spoiler fields.
    let mut state = planning_state(&storage, &session.boundary()).await.unwrap();
    state.background.foreground = vec!["香草".into()];
    state.background.actors.insert(
        "红豆".into(),
        BackgroundAction {
            actor: "红豆".into(),
            location: "SECRET_OFFSCREEN_ATTIC".into(),
            action: "SECRET_ACTION".into(),
        },
    );
    let drama = state.drama.as_mut().expect("drama enabled in runtime.toml");
    drama.directions.push(Direction {
        core: DirectionCore {
            id: "dir-secret".into(),
            selections: vec![],
            created_turn: 0,
            created_at: "2026-09-03T12:00:00+09:00".into(),
            status: DirectionStatus::Pending,
            evidence: vec![],
            reason: String::new(),
        },
        opening: None,
    });
    drama.creative.events.push(ActualEvent {
        id: "ev-actual".into(),
        source_direction: None,
        actors: vec!["嘉祥".into(), "香草".into()],
        cause: "开始营业准备".into(),
        matter: "烤箱预热中".into(),
        changes: vec![],
        unresolved: vec!["确认是否需要加烤盘".into()],
        player_dependency: None,
        status: EventStatus::Paused,
        evidence: vec![],
    });
    drama.creative.hooks.push(Hook {
        id: "hook-secret".into(),
        event_id: "ev-actual".into(),
        proposal: HookCandidate {
            detail: "SECRET_HOOK_PREMISE".into(),
            existing_evidence: None,
            future_direction: "SECRET_FUTURE_DIRECTION".into(),
            earliest_time: None,
            required_conditions: vec![],
            invalidating_conditions: vec![],
        },
        status: HookStatus::Established,
        evidence: vec![],
        ready_since: None,
        payoff_backoff_until_turn: None,
        created_turn: 0,
        reason: String::new(),
    });
    drama.creative.selected_comedy_beat = Some(SelectedComedyBeat {
        id: "beat-secret".into(),
        kind: StandaloneComedyKind::Reactive,
        opening: ComedyOpening {
            mode: ComedyBeatMode::Volley,
            setup: "SECRET_REACTIVE_PREMISE".into(),
            comic_mechanism: "SECRET_MECHANISM".into(),
            foil_or_ally: Some("香草".into()),
            key_line: "SECRET_SAMPLE_LINE".into(),
            new_details: vec![],
            actors: vec!["香草".into()],
            selection_actors: vec![],
            unresolved: "香草是否拆穿".into(),
            gag_premise: None,
        },
    });
    drama.creative.running_gag = Some(RunningGag {
        id: "gag-secret".into(),
        origin: RunningGagOrigin::ReactiveComedy,
        premise: "SECRET_RUNNING_GAG".into(),
        actors: vec!["红豆".into(), "香草".into()],
        current_beat: 1,
        prior_beats: vec!["第一拍".into()],
        pending_beat_review: true,
        pending_resolution: false,
        status: RunningGagStatus::Active,
        end_reason: None,
        source_turn: 1,
    });

    // Save updated planning state into initial_documents via commit? No, update a turn or initial?
    // Let's commit 1 turn or test via a 1-turn commit, or save via storage.commit_batch!
    let doc = planning_document(&state).unwrap();
    storage
        .commit_batch(nekos_contracts::persistence::CommitBatch {
            expected: session.boundary(),
            turn_id: "turn-seed".into(),
            request_id: "req-seed".into(),
            turn_sequence: 1,
            user_input: "嘉祥：早安。".into(),
            end_time: "2026-09-03T12:01:00+09:00".into(),
            usage: vec![Usage::ZERO],
            attempt_id: "att-seed".into(),
            documents: vec![
                doc,
                nekos_contracts::persistence::Document::encode(
                    "nekos.narrative",
                    2,
                    &json!({"elapsed_minutes": 1, "narrative": "香草：早安。"}),
                )
                .unwrap(),
            ],
        })
        .await
        .unwrap();

    let client = ScriptedOptionsClient::new(vec![json!({
        "options": [
            {"input": "嘉祥：香草，帮我加个烤盘。", "note": null},
            {"input": "[检查烤箱温度]", "note": null}
        ]
    })]);
    let recorded_requests = Arc::clone(&client.requests);
    let cfg = fixture_with_options(&runtime_fixture, true, 2, 0);
    let orchestrator = build_orchestrator(storage, cfg, Some(Box::new(client)));

    orchestrator
        .run_options(&session.id, None, "req-epistemic")
        .await
        .unwrap();

    let reqs = recorded_requests.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    let input_str = reqs[0].input.text();
    assert!(input_str.contains("香草"), "{input_str}");
    assert!(input_str.contains("烤箱预热中"), "{input_str}");
    assert!(input_str.contains("确认是否需要加烤盘"), "{input_str}");
    for forbidden in [
        "SECRET_OFFSCREEN_ATTIC",
        "SECRET_ACTION",
        "dir-secret",
        "SECRET_HOOK_PREMISE",
        "SECRET_FUTURE_DIRECTION",
        "SECRET_REACTIVE_PREMISE",
        "SECRET_RUNNING_GAG",
        "SECRET_SAMPLE_LINE",
    ] {
        assert!(
            !input_str.contains(forbidden),
            "Options input leaked spoiler {forbidden:?}: {input_str}"
        );
    }
}

#[test]
fn disabled_options_allows_unconfigured_client_while_enabled_requires_valid_client() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let mut raw: toml::Value = toml::from_str(include_str!("../../runtime.toml")).unwrap();
    // Point options.backend to disabled claude-code; fails when enabled, succeeds when disabled.
    raw["options"]["backend"] = "claude-code".into();
    let runtime_toml = toml::to_string(&raw).unwrap();

    let disabled_options_toml =
        include_str!("../../options.toml").replace("enabled = true", "enabled = false");
    let options_file = tempfile::NamedTempFile::new_in(".").unwrap();
    std::fs::write(options_file.path(), disabled_options_toml).unwrap();

    // Enabled options with disabled backend must fail check().
    let err = runtime_fixture
        .parse(&runtime_toml)
        .unwrap()
        .resolve(Path::new("runtime.toml"), |_| None)
        .err()
        .unwrap();
    let msg = format!("{err:?}");
    assert!(msg.contains("disabled") || msg.contains("claude"), "{msg}");

    // Disabled options with disabled backend must succeed check() and prepare().
    raw["options_config"] = options_file
        .path()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .into();
    let disabled_runtime_toml = toml::to_string(&raw).unwrap();
    let checked = runtime_fixture
        .parse(&disabled_runtime_toml)
        .unwrap()
        .resolve(Path::new("runtime.toml"), |_| None)
        .unwrap();
    let ready = checked.prepare().unwrap();
    assert!(ready.bindings().options.is_none());
}

#[tokio::test]
async fn options_persistence_errors_finalize_attempt_and_allow_retry() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    for trigger in [
        "CREATE TRIGGER fail_options BEFORE INSERT ON derived_documents WHEN NEW.namespace = 'nekos.options' BEGIN SELECT RAISE(ABORT, 'injected options save failure'); END;",
        "CREATE TRIGGER fail_options BEFORE UPDATE ON generation_attempts WHEN NEW.kind = 'options' AND NEW.status = 'completed' BEGIN SELECT RAISE(ABORT, 'injected options completion failure'); END;",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("options.sqlite3");
        let storage = Storage::open(&path).await.unwrap();
        let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
            .await
            .unwrap();
        let boundary = storage.boundary(&session.id).await.unwrap();
        let connection = tokio_rusqlite::rusqlite::Connection::open(&path).unwrap();
        connection.execute_batch(trigger).unwrap();
        let valid = json!({"options": [
            {"input": "嘉祥：先检查烤箱温度。", "note": null},
            {"input": "[整理围裙]", "note": null}
        ]});
        let mut cfg = fixture_with_options(&runtime_fixture, true, 2, 0);
        cfg.planner = None;
        cfg.drama_designer = None;
        let backend = Arc::new(OptionsBackend {
            client: ScriptedOptionsClient::new(vec![valid.clone(), valid]),
            closed: std::sync::atomic::AtomicUsize::new(0),
        });
        let engine = build_orchestrator(
            storage.clone(),
            cfg,
            Some(Box::new(nekos_inference::InferenceClient::new(
                backend.clone(),
                storage.clone(),
            ))),
        );
        let error = engine
            .run_options(&session.id, None, "persistence-failure")
            .await
            .unwrap_err();
        assert!(
            format!("{error:#}").contains("injected options"),
            "{error:#}"
        );
        let attempts = storage.attempts(&session.id).await.unwrap();
        assert_eq!(attempts.len(), 1);
        assert!(matches!(attempts[0].status, AttemptStatus::Failed { .. }));
        assert!(
            attempts[0]
                .status
                .error()
                .unwrap()
                .contains("injected options")
        );
        assert!(attempts[0].finished_at.is_some());
        assert_eq!(backend.closed.load(std::sync::atomic::Ordering::SeqCst), 1);
        let conversations = storage
            .backend_conversations_for_session(&session.id)
            .await
            .unwrap();
        assert_eq!(conversations.len(), 1);
        assert_eq!(
            conversations[0].state,
            nekos_contracts::backend::ConversationState::Stale
        );
        let stages = storage.stages(&attempts[0].id).await.unwrap();
        assert_eq!(stages.len(), 1);
        assert_eq!(stages[0].stage, "options_generation");
        assert!(stages[0].input.is_some());
        assert_eq!(stages[0].usage.total_tokens, 24);
        assert_eq!(storage.boundary(&session.id).await.unwrap(), boundary);
        assert!(
            nekos::components::options::load_options(
                &storage,
                &boundary,
                &session.player_character
            )
            .await
            .unwrap()
            .is_none()
        );
        let visible: usize = connection
            .query_row(
                "SELECT count(*) FROM derived_documents WHERE namespace='nekos.options'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            visible, 0,
            "neither the original session nor a fork should see a failed attempt's result"
        );
        connection
            .execute_batch("DROP TRIGGER fail_options")
            .unwrap();
        engine
            .run_options(&session.id, None, "retry")
            .await
            .unwrap();
        assert!(
            storage
                .attempts(&session.id)
                .await
                .unwrap()
                .iter()
                .any(|a| a.request_id == "retry" && a.status == AttemptStatus::Completed)
        );
    }
}

struct OptionsBackend {
    client: ScriptedOptionsClient,
    closed: std::sync::atomic::AtomicUsize,
}
impl nekos_inference::Backend for OptionsBackend {
    fn name(&self) -> &'static str {
        "codex-app-server"
    }
    fn model(&self) -> &'static str {
        "options-fixture"
    }
    fn identity(&self) -> String {
        "options-failure-fixture".into()
    }
    fn policy(&self) -> nekos_inference::SessionPolicy {
        nekos_inference::SessionPolicy::new(
            true,
            nekos_inference::ContextLimitPolicy::new(256_000, 0.8, 0.9).unwrap(),
            Some(nekos_inference::CacheReadRatio::new(0.1).unwrap()),
        )
    }
    fn generate<'a>(
        &'a self,
        _request: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        _context: &'a nekos_inference::LogicalContext,
        handle: Option<&'a str>,
        events: &'a dyn nekos_inference::SessionEvents,
        _delivery: &'a nekos_inference::Delivery<'a>,
    ) -> nekos_inference::BackendFuture<'a, nekos_inference::BackendResponse> {
        Box::pin(async move {
            let handle = handle.map_or_else(|| uuid::Uuid::now_v7().to_string(), str::to_owned);
            events.initialized(&handle).await?;
            let value = self.client.responses.lock().unwrap().pop_front().unwrap();
            Ok(nekos_inference::BackendResponse {
                physical_input_tokens: Some(15),
                response: None,
                handle: Some(handle),
                output: ModelOutput {
                    value,
                    usage: Usage {
                        input_tokens: 15,
                        output_tokens: 9,
                        total_tokens: 24,
                        ..Usage::ZERO
                    },
                    metrics: ModelMetrics {
                        duration_ms: 12,
                        request_attempts: 1,
                        retry_wait_ms: 0,
                        ..ModelMetrics::default()
                    },
                    input: None,
                    context: (),
                },
            })
        })
    }
    fn close<'a>(&'a self, _handle: &'a str) -> nekos_inference::BackendFuture<'a, ()> {
        Box::pin(async move {
            self.closed
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        })
    }
}

#[tokio::test]
async fn session_attempt_lease_allows_options_and_cancellable_turn_waits() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let storage = Storage::open_in_memory().await.unwrap();
    let session = create_session(&storage, "2026-09-04T06:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let cfg = fixture_with_options(&runtime_fixture, true, 1, 0);
    let backend = Arc::new(OptionsBackend {
        client: ScriptedOptionsClient::new(vec![json!({
            "options": [{"input": "嘉祥：先看看茶具吧。", "note": null}]
        })]),
        closed: std::sync::atomic::AtomicUsize::new(0),
    });
    let inference_client = nekos_inference::InferenceClient::new(backend, storage.clone());
    let runtime = inference_client.runtime().clone();
    let engine = build_orchestrator(storage.clone(), cfg, Some(Box::new(inference_client)));

    // Simulate background recognition prewarm holding the whole-session attempt-boundary lease.
    let _held_lease = nekos_inference::lock_session_reuse(&[&runtime], &session.id)
        .await
        .expect("reusable snapshot backend acquires session lease");

    let (cancel, cancelled) = tokio::sync::oneshot::channel();
    let mut turn = Box::pin(engine.run_turn_cancellable(
        &session.id,
        "input",
        "queued-turn",
        &|_| {},
        Some(cancelled),
    ));
    assert!(futures::poll!(&mut turn).is_pending());
    cancel.send(()).unwrap();
    let error = tokio::time::timeout(std::time::Duration::from_secs(2), turn)
        .await
        .unwrap()
        .unwrap_err();
    assert!(error.is::<nekos::orchestrator::TurnCancelled>());
    let attempts = storage.attempts(&session.id).await.unwrap();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].status, AttemptStatus::Cancelled);

    let stored = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        engine.run_options(&session.id, None, "req-concurrent-with-prewarm"),
    )
    .await
    .expect("options must not block behind attempt-boundary lease")
    .unwrap();
    assert_eq!(stored.options.len(), 1);
}

#[tokio::test]
async fn options_context_warning_and_rejection_keep_their_own_stage_and_input() {
    let fixture = crate::common::RuntimeFixture::new();
    for (error_ratio, accepted) in [(0.9, true), (0.75, false)] {
        let storage = Storage::open_in_memory().await.unwrap();
        let session = create_session(&storage, "2026-09-04T06:00:00+09:00", "嘉祥")
            .await
            .unwrap();
        let backend = Arc::new(OptionsBackend {
            client: ScriptedOptionsClient::new(vec![
                json!({"options":[{"input":"嘉祥：先看看茶具吧。","note":null}]}),
            ]),
            closed: 0.into(),
        });
        let client = nekos_inference::InferenceClient::new(backend, storage.clone());
        let mut policy = client.runtime().policy().clone();
        policy.context_limit =
            nekos_inference::ContextLimitPolicy::new(20, 0.7, error_ratio).unwrap();
        let engine = build_orchestrator(
            storage.clone(),
            fixture_with_options(&fixture, true, 1, 0),
            Some(Box::new(client.with_policy(policy).unwrap())),
        );
        let outcome = engine
            .run_options_execution(&session.id, Some("茶具"), "context", &|_| {}, None)
            .await;
        let diagnostic = if accepted {
            assert_eq!(
                outcome.unwrap().context_warnings[0].stage,
                "options_generation"
            );
            "context_warning"
        } else {
            assert!(nekos::orchestrator::find_context_limit_error(&outcome.unwrap_err()).is_some());
            "context_limit_exceeded"
        };
        let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
        let stages = storage.stages(&attempt.id).await.unwrap();
        assert_eq!(
            stages.iter().map(|s| s.stage.as_str()).collect::<Vec<_>>(),
            ["options_generation", diagnostic]
        );
        assert_eq!(stages[0].usage.input_tokens, 15);
        assert!(stages[0].input.as_deref().unwrap().contains("茶具"));
    }
}
