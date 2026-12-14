//! Native transport tests for the common session manager, independent of business role schemas.
mod common;
#[path = "support/process.rs"]
mod process;
use nekos::components::context::persistence::load_context;
use nekos_inference::Error as InferenceError;

use nekos_inference::{
    Authority, Backend, HistoryEntry, LogicalContext, Runtime, SnapshotIsolation,
    types::{CallOptions, ModelContent, StructuredRequest},
};
use nekos_storage::Storage;
use nekos_test_fakes::{ControlSpec, FakeBackend, FakeCliFixture, TurnControl};
use serde_json::json;
use std::sync::Arc;
fn fake_backend(kind: &str) -> FakeBackend {
    match kind {
        "codex" => FakeBackend::Codex,
        "claude" => FakeBackend::Claude,
        "agy" => FakeBackend::Antigravity,
        _ => panic!(),
    }
}
fn backend_with_control(
    kind: &str,
    control: &ControlSpec,
) -> (
    Arc<dyn Backend>,
    FakeCliFixture,
    common::CliEnvironmentFixture,
) {
    let fake_kind = fake_backend(kind);
    let fixture = FakeCliFixture::new(fake_kind, control);
    let environment =
        common::CliEnvironmentFixture::new(fixture.binary_string(), fake_kind.backend_name());
    let backend = backend_in_environment(kind, &environment);
    (backend, fixture, environment)
}
fn backend(
    kind: &str,
) -> (
    Arc<dyn Backend>,
    FakeCliFixture,
    common::CliEnvironmentFixture,
) {
    backend_with_control(kind, &ControlSpec::default())
}
fn backend_in_environment(
    kind: &str,
    environment: &common::CliEnvironmentFixture,
) -> Arc<dyn Backend> {
    match kind {
        "codex" => Arc::new(
            nekos_inference::backends::codex_app_server::CodexTransport::new(
                environment.prepared(),
                "fixture".into(),
                "low".into(),
                nekos_inference::ContextLimitPolicy::new(450_000, 0.8, 0.9).unwrap(),
            )
            .unwrap(),
        ),
        "claude" => Arc::new(
            nekos_inference::backends::claude_code::ClaudeTransport::new(
                environment.prepared(),
                "fixture".into(),
                "low".into(),
                nekos_inference::ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap(),
            )
            .unwrap(),
        ),
        "agy" => Arc::new(
            nekos_inference::backends::antigravity::AntigravityTransport::new(
                environment.prepared(),
                "fixture".into(),
                "low".into(),
                nekos_inference::ContextLimitPolicy::new(256_000, 0.8, 0.9).unwrap(),
            )
            .unwrap(),
        ),
        _ => panic!(),
    }
}
fn context(lane: &str) -> LogicalContext {
    LogicalContext::snapshot(
        "current".into(),
        Some(Authority {
            session_id: "business-one".into(),
            lane: lane.into(),
            context_revision: 0,
            parent_turn_id: None,
            attempt_id: Some("a".into()),
            request_id: "request-a".into(),
            committed_turn_ids: vec!["selected-turn".into()],
        }),
    )
    .with_isolation(SnapshotIsolation::Linear)
}
fn request() -> StructuredRequest {
    StructuredRequest {
        logical_context: None,
        name: "fixture".into(),
        instructions: format!(
            "Fixed background. No tools. {}",
            "Shared canon guide context. ".repeat(12)
        ),
        input: "input".into(),
        schema: json!({"type":"object","properties":{"greeting":{"type":"string"}},"required":["greeting"],"additionalProperties":false}),
        options: CallOptions::default(),
    }
}
#[tokio::test]
async fn native_scoped_snapshot_policy_and_isolation() {
    for kind in ["codex", "claude", "agy"] {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::open(dir.path().join("db")).await.unwrap();
        let (backend, _fixture, _environment) = backend(kind);
        let rt = Runtime::new(backend, storage.clone());
        let rt = rt.with_session(&rt.open_session("business-one").unwrap());
        let mut c = context("persona");
        c.fixed = vec![ModelContent::user_text("fixed canon")];
        c.history = vec![HistoryEntry::user_text("selected-turn", "SELECTED HISTORY")];
        let first = rt.execute(request(), &c).await.unwrap();
        let second = rt.execute(request(), &c).await.unwrap();
        assert_eq!(first.handle, second.handle, "{kind}");
        let a = c.authority.as_mut().unwrap();
        a.lane = "audit".into();
        let other = rt.execute(request(), &c).await.unwrap();
        assert_ne!(first.handle, other.handle);
        let rows = storage
            .backend_conversations_for_session("business-one")
            .await
            .unwrap();
        assert_eq!(rows.len(), 2, "{kind}");
    }
}
#[tokio::test]
async fn native_failures_discard_handle_and_next_request_rebuilds() {
    for kind in ["codex", "claude", "agy"] {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::open(dir.path().join("db")).await.unwrap();
        let control = ControlSpec {
            turns: vec![TurnControl {
                eof: kind == "codex",
                emit_forbidden_tool: kind != "codex",
                ..Default::default()
            }],
            ..Default::default()
        };
        let (backend, _fixture, _environment) = backend_with_control(kind, &control);
        let rt = Runtime::new(backend, storage.clone());
        let rt = rt.with_session(&rt.open_session("business-one").unwrap());
        let mut c = context("persona");
        c.input = "first".into();
        assert!(rt.execute(request(), &c).await.is_err(), "{kind}");
        c.input = "rebuild".into();
        rt.execute(request(), &c).await.unwrap();
        let rows = storage
            .backend_conversations_for_session("business-one")
            .await
            .unwrap();
        assert!(
            rows.iter()
                .all(|r| r.state == nekos_inference::ConversationState::Pending)
        );
    }
}
#[tokio::test]
async fn process_writer_reuses_revision_and_rebuilds_after_rollback() {
    for kind in ["claude", "agy"] {
        let dir = tempfile::tempdir().unwrap();
        let capture = dir.path().join("workers");
        let control = ControlSpec {
            evidence_dir: Some(capture.clone()),
            ..Default::default()
        };
        let (backend, _fixture, _environment) = backend_with_control(kind, &control);
        let rt = Runtime::new(backend, Storage::open(dir.path().join("db")).await.unwrap());
        let rt = rt.with_session(&rt.open_session("business-one").unwrap());
        let mut c = context("writer");
        c.kind = nekos_inference::ContextKind::History;
        c.fixed = vec![ModelContent::user_text("CANON")];
        c.history = vec![HistoryEntry::new(
            "turn-1",
            vec![
                ModelContent::user_text("AUTHORITATIVE"),
                ModelContent::model_text("committed"),
            ],
        )];
        c.input = "current".into();
        let a = rt.execute(request(), &c).await.unwrap();
        let handle = a.handle.clone();
        c.history.push(HistoryEntry::new(
            "turn-2",
            vec![
                ModelContent::user_text(c.input.text()),
                a.response.unwrap(),
            ],
        ));
        c.input = "revision".into();
        let shared = rt.clone();
        drop(rt);
        let rt = shared;
        let b = rt.execute(request(), &c).await.unwrap();
        assert_eq!(handle, b.handle, "{kind}");
        let calls: Vec<serde_json::Value> = std::fs::read_dir(&capture)
            .unwrap()
            .map(|entry| {
                serde_json::from_str(&std::fs::read_to_string(entry.unwrap().path()).unwrap())
                    .unwrap()
            })
            .collect();
        let expected_calls = if kind == "agy" { 3 } else { 2 };
        assert_eq!(calls.len(), expected_calls, "{kind}");
        assert!(
            calls.iter().all(|c| c["pid"] == calls[0]["pid"]),
            "{kind} must reuse one worker process"
        );
        c.history.truncate(1);
        let d = rt.execute(request(), &c).await.unwrap();
        assert_ne!(handle, d.handle, "{kind}");
    }
}
#[cfg(unix)]
#[tokio::test]
async fn cli_cancellation_rebuilds_and_does_not_commit_story() {
    for kind in ["claude", "agy"] {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::open(dir.path().join("db")).await.unwrap();
        let session = storage
            .create_session_with_documents("2026-01-01T00:00:00Z", "player", vec![])
            .await
            .unwrap();
        let boundary = storage.boundary(&session.id).await.unwrap();
        let ready = dir.path().join("ready");
        let rebuilt_ready = dir.path().join("rebuilt-ready");
        let lifecycle_log = dir.path().join("lifecycle.jsonl");
        let mut control = ControlSpec {
            turns: vec![
                TurnControl {
                    ready_file: Some(ready.clone()),
                    delay_ms: Some(20_000),
                    ..Default::default()
                },
                TurnControl {
                    ready_file: Some(rebuilt_ready.clone()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        control.init.lifecycle_log_file = Some(lifecycle_log.clone());
        let (backend, _fixture, _environment) = backend_with_control(kind, &control);
        let rt = Runtime::new(backend, storage.clone());
        let rt = rt.with_session(&rt.open_session(&session.id).unwrap());
        let mut c = context("persona");
        let authority = c.authority.as_mut().unwrap();
        authority.session_id = session.id.clone();
        authority.committed_turn_ids.clear();
        c.input = "sleep".into();
        // Poll the actual transport until the fake confirms receipt of this request.
        // Dropping this future then exercises the transport's cancellation cleanup.
        let mut pending = Box::pin(rt.execute(request(), &c));
        tokio::select! {
            result = &mut pending => panic!("{kind} completed before cancellation: {result:?}"),
            () = process::wait_for_path(&ready) => {},
        }
        let old_pid: u32 = std::fs::read_to_string(&ready).unwrap().parse().unwrap();
        drop(pending);
        if kind == "claude" {
            process::wait_for_exit(old_pid).await;
        }
        c.input = "rebuilt".into();
        tokio::time::timeout(process::DEADLINE, rt.execute(request(), &c))
            .await
            .unwrap()
            .unwrap();
        let new_pid: u32 = std::fs::read_to_string(rebuilt_ready)
            .unwrap()
            .parse()
            .unwrap();
        if kind == "claude" {
            assert_ne!(old_pid, new_pid, "{kind} must start a fresh worker");
        } else {
            // Antigravity ACP keeps the pooled process alive while cancelling and closing the
            // aborted session, then runs the rebuilt request in a fresh ACP session.
            let events: Vec<serde_json::Value> = std::fs::read_to_string(&lifecycle_log)
                .unwrap()
                .lines()
                .filter(|line| !line.trim().is_empty())
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            assert!(
                events.iter().any(|e| e["method"] == "session/cancel"),
                "agy cancellation must send ACP session/cancel: {events:?}"
            );
            assert!(
                events.iter().any(|e| e["method"] == "session/close"),
                "agy cancellation must retire the cancelled session via session/close: {events:?}"
            );
            rt.backend().shutdown().await.unwrap();
        }
        let rows = storage
            .backend_conversations_for_session(&session.id)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1, "{kind}");
        assert!(
            rows.iter()
                .all(|r| r.state == nekos_inference::ConversationState::Pending)
        );
        assert_eq!(
            storage.boundary(&session.id).await.unwrap(),
            boundary,
            "{kind}"
        );
        assert!(
            storage.history(&session.id).await.unwrap().is_empty(),
            "{kind}"
        );
    }
}
#[tokio::test]
async fn native_unsupported_options_are_errors() {
    for kind in ["codex", "claude", "agy"] {
        let (backend, _fixture, _environment) = backend(kind);
        let storage = Storage::open_in_memory().await.unwrap();
        let rt = Runtime::new(backend, storage);
        let mut r = request();
        r.options = CallOptions {
            reasoning_effort: Some("   ".into()),
        };
        assert!(
            matches!(
                rt.execute(r, &context("ordinary")).await,
                Err(InferenceError::InvalidCallOptions(_))
            ),
            "{kind}"
        );
        if kind == "codex" {
            let mut history_ctx = context("ordinary");
            history_ctx.kind = nekos_inference::ContextKind::History;
            assert!(
                matches!(
                    rt.execute(request(), &history_ctx).await,
                    Err(InferenceError::UnsupportedCallOption { .. })
                ),
                "{kind}"
            );
        } else {
            let mut r = request();
            r.options = CallOptions {
                reasoning_effort: Some("unsupported-effort".into()),
            };
            assert!(
                matches!(
                    rt.execute(r, &context("ordinary")).await,
                    Err(InferenceError::InvalidCallOptions(_))
                ),
                "{kind}"
            );
        }
    }
}
#[tokio::test]
async fn claude_physical_input_is_separate_from_billing_and_used_for_rotation() {
    let dir = tempfile::tempdir().unwrap();
    let s = Storage::open(dir.path().join("db")).await.unwrap();
    let control = ControlSpec {
        default_turn: TurnControl {
            multi_step_usage: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let (backend, _fixture, _environment) = backend_with_control("claude", &control);
    let rt = Runtime::new(backend, s.clone());
    let rt = rt.with_session(&rt.open_session("business-one").unwrap());
    let mut c = context("writer");
    c.kind = nekos_inference::ContextKind::History;
    c.input = "multi-step".into();
    let out = rt.execute(request(), &c).await.unwrap();
    assert_eq!(out.output.usage.input_tokens, 300);
    let rows = s
        .backend_conversations_for_session("business-one")
        .await
        .unwrap();
    assert_eq!(rows[0].last_input_tokens, Some(180));
}
#[tokio::test]
async fn migration_invalidates_legacy_handles_once_without_changing_story() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    let session_id = "session";
    {
        let db = tokio_rusqlite::rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(include_str!("fixtures/storage_legacy.sql"))
            .unwrap();
        db.execute_batch("INSERT INTO schema_migrations(name) VALUES ('narrative-newlines-and-history-v1'), ('canonical-scene-layout-v1');
            INSERT INTO sessions(id, player_character, initial_time) VALUES ('session', 'player', '2026-01-01T00:00:00Z');
            INSERT INTO session_last_turns(session_id) VALUES ('session');
            INSERT INTO character_canon(session_id, natural_language_text) VALUES ('session', 'canon');").unwrap();
        db
            .execute(
                "INSERT INTO activity_initial_states VALUES ('session', ?1)",
                [serde_json::to_string(
                    &nekos::components::planning::state::PlanningState::default(),
                )
                .unwrap()],
            )
            .unwrap();
    }
    insert_old_thread(&path, session_id, "old-handle");
    nekos_storage_migrate::apply(&path).unwrap();
    let s = Storage::open(&path).await.unwrap();
    assert_eq!(active_old_threads(&path), 0);
    let context = load_context(&s, session_id).await.unwrap();
    assert_eq!(context.current_time, "2026-01-01T00:00:00Z");
    assert_eq!(context.session.player_character, "player");
    assert!(s.history(session_id).await.unwrap().is_empty());
    {
        let db = tokio_rusqlite::rusqlite::Connection::open(&path).unwrap();
        assert_eq!(
            db.query_row::<String, _, _>("SELECT thread_id FROM corrector_threads", [], |r| r
                .get(0))
                .unwrap(),
            "old-handle"
        );
    }
    insert_old_thread(&path, session_id, "diagnostic-new");
    drop(s);
    nekos_storage_migrate::apply(&path).unwrap();
    let _s = Storage::open(&path).await.unwrap();
    assert_eq!(active_old_threads(&path), 1);
}

#[tokio::test]
async fn missing_native_session_rebuilds_once_and_does_not_replay_accepted_input() {
    for kind in ["claude", "agy"] {
        let dir = tempfile::tempdir().unwrap();
        let s = Storage::open(dir.path().join("db")).await.unwrap();
        let control = ControlSpec {
            restore_missing: true,
            turns: if kind == "agy" {
                vec![
                    // Call 1: base ACK + draft fork
                    TurnControl::default(),
                    TurnControl::default(),
                    // Call 2 after restart: missing S_attempt triggers 1 rebuild (base ACK + fresh fork)
                    TurnControl::default(),
                    TurnControl::default(),
                    // Call 3: accepted input fails with forbidden tool and is never replayed
                    TurnControl {
                        emit_forbidden_tool: true,
                        ..Default::default()
                    },
                ]
            } else {
                vec![
                    TurnControl::default(),
                    TurnControl::default(),
                    TurnControl {
                        emit_forbidden_tool: true,
                        ..Default::default()
                    },
                ]
            },
            ..Default::default()
        };
        let (first_backend, _fixture, environment) = backend_with_control(kind, &control);
        let mut c = context("writer");
        c.kind = nekos_inference::ContextKind::History;
        let rt = Runtime::new(first_backend, s.clone());
        let first = rt.execute(request(), &c).await.unwrap();
        let handle = first.handle.clone();
        c.history.push(HistoryEntry::new(
            "turn-1",
            vec![
                ModelContent::user_text(c.input.text()),
                first.response.unwrap(),
            ],
        ));
        drop(rt);
        let rt = Runtime::new(backend_in_environment(kind, &environment), s.clone());
        c.input = "authoritative revision".into();
        let out = rt.execute(request(), &c).await.unwrap();
        assert_ne!(handle, out.handle);
        assert_eq!(out.output.metrics.request_attempts, 2, "{kind}");
        c.history.push(HistoryEntry::new(
            "turn-2",
            vec![
                ModelContent::user_text(c.input.text()),
                out.response.unwrap(),
            ],
        ));
        c.input = "forbidden".into();
        assert!(
            rt.execute(request(), &c).await.is_err(),
            "accepted input cannot be retried"
        );
    }
}
#[tokio::test]
async fn codex_scoped_snapshot_survives_manager_restart() {
    let dir = tempfile::tempdir().unwrap();
    let s = Storage::open(dir.path().join("db")).await.unwrap();
    let (transport, _fixture, environment) = backend("codex");
    let rt = Runtime::new(transport, s.clone());
    let mut c = context("persona");
    let handle = rt.execute(request(), &c).await.unwrap().handle;
    rt.finish_attempt(
        "a",
        nekos_inference::AttemptCompletion::TurnCommitted("turn-one"),
    )
    .await
    .unwrap();
    drop(rt);
    let rt = Runtime::new(backend_in_environment("codex", &environment), s);
    let a = c.authority.as_mut().unwrap();
    a.attempt_id = Some("b".into());
    a.parent_turn_id = Some("turn-one".into());
    assert_eq!(handle, rt.execute(request(), &c).await.unwrap().handle);
}

#[tokio::test]
async fn moving_client_into_configuration_preserves_its_lifecycle_owner() {
    use nekos_contracts::backend::ConversationState;
    use nekos_inference::{
        InferenceClient,
        types::{ConfiguredClient, StructuredClient},
    };
    let dir = tempfile::tempdir().unwrap();
    let store = Storage::open(dir.path().join("db")).await.unwrap();
    let (backend, _fixture, _environment) = backend("codex");
    let first = InferenceClient::new(backend, store.clone());
    let mut request = request();
    request.logical_context = Some(context("persona"));
    first.complete(request.clone()).await.unwrap();
    let before = store
        .backend_conversations_for_session("business-one")
        .await
        .unwrap();
    assert_eq!(before.len(), 1);
    assert!(before[0].handle.is_some());
    let second = ConfiguredClient::new(first, CallOptions::default());
    second.complete(request).await.unwrap();
    let after = store
        .backend_conversations_for_session("business-one")
        .await
        .unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(before[0].owner_id, after[0].owner_id);
    assert_eq!(before[0].handle, after[0].handle);
    second
        .runtime()
        .unwrap()
        .finish_attempt(
            "a",
            nekos_inference::AttemptCompletion::TurnCommitted("turn-one"),
        )
        .await
        .unwrap();
    let committed = store
        .backend_conversations_for_session("business-one")
        .await
        .unwrap();
    assert_eq!(committed[0].state, ConversationState::Clean);
}

#[tokio::test]
async fn cli_backends_populate_audit_metadata_on_cold_and_warm_calls() {
    for (kind, expected_version) in [
        ("codex", "0.166.0"),
        ("claude", "2.1.303"),
        ("agy", "1.5.25"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::open(dir.path().join("db")).await.unwrap();
        let (backend, _fixture, _environment) = backend(kind);
        let rt = Runtime::new(backend, storage);
        let rt = rt.with_session(&rt.open_session("business-one").unwrap());
        let mut c = context(if kind == "claude" { "writer" } else { "persona" });
        if kind == "claude" {
            c.kind = nekos_inference::ContextKind::History;
        } else {
            c.kind = nekos_inference::ContextKind::Snapshot {
                isolation: SnapshotIsolation::Linear,
            };
        }
        c.fixed = vec![ModelContent::user_text("CANON")];
        c.history = vec![HistoryEntry::new(
            "turn-1",
            vec![
                ModelContent::user_text("AUTHORITATIVE"),
                ModelContent::model_text("committed"),
            ],
        )];
        c.input = "cold-turn".into();

        let first = rt.execute(request(), &c).await.unwrap();
        assert_eq!(
            first.output.metrics.cli_version.as_deref(),
            Some(expected_version),
            "{kind} cold cli_version"
        );
        assert!(
            first
                .output
                .metrics
                .instructions_bytes
                .is_some_and(|bytes| bytes > 0),
            "{kind} cold instructions_bytes: {:?}",
            first.output.metrics.instructions_bytes
        );
        assert_eq!(
            first.output.metrics.session_reused,
            Some(false),
            "{kind} cold session_reused"
        );

        if kind == "claude" {
            c.history.push(HistoryEntry::new(
                "turn-2",
                vec![
                    ModelContent::user_text(c.input.text()),
                    first.response.unwrap(),
                ],
            ));
        }
        c.input = "warm-turn".into();

        let second = rt.execute(request(), &c).await.unwrap();
        assert_eq!(first.handle, second.handle, "{kind} must reuse session");
        assert_eq!(
            second.output.metrics.cli_version.as_deref(),
            Some(expected_version),
            "{kind} warm cli_version"
        );
        assert!(
            second
                .output
                .metrics
                .instructions_bytes
                .is_some_and(|bytes| bytes > 0),
            "{kind} warm instructions_bytes: {:?}",
            second.output.metrics.instructions_bytes
        );
        assert_eq!(
            second.output.metrics.session_reused,
            Some(true),
            "{kind} warm session_reused"
        );
    }
}

#[tokio::test]
async fn codex_strict_snapshot_uses_ephemeral_fork_without_mutating_base_thread() {
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::open(dir.path().join("db")).await.unwrap();
    let (backend, _fixture, _environment) = backend("codex");
    let rt = Runtime::new(backend, storage.clone());

    let mut req = request();
    req.instructions = "Short instructions.".into();
    let mut c = context("audit:continuity_provenance").with_isolation(SnapshotIsolation::Strict);
    c.history = vec![HistoryEntry::user_text(
        "turn-1",
        "长对话历史记录。".repeat(200),
    )];
    c.input = "candidate".into();

    let first = rt.execute(req.clone(), &c).await.unwrap();
    let second = rt.execute(req, &c).await.unwrap();
    assert!(first.handle.is_none());
    assert!(second.handle.is_none());
    assert_eq!(second.output.metrics.session_reused, Some(true));
    let rows = storage
        .backend_conversations_for_session("business-one")
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].state, nekos_inference::ConversationState::Clean);
}

#[tokio::test]
async fn antigravity_long_options_history_survives_restart_and_large_increment() {
    let dir = tempfile::tempdir().unwrap();
    let capture = dir.path().join("calls");
    let control = ControlSpec {
        evidence_dir: Some(capture.clone()),
        ..Default::default()
    };
    let (backend, _fixture, environment) = backend_with_control("agy", &control);
    let storage = Storage::open(dir.path().join("db")).await.unwrap();
    let rt = Runtime::new(backend, storage.clone());
    let mut ctx = context("options_generation");
    ctx.authority.as_mut().unwrap().attempt_id = None;
    let old = "已提交的早期场景。".repeat(7000);
    ctx.history = vec![
        HistoryEntry::new("old", vec![ModelContent::user_text(&old)]),
        HistoryEntry::new("latest", vec![ModelContent::user_text("bubble shop")]),
    ];
    ctx.input = "current request".into();
    rt.execute(request(), &ctx).await.unwrap();
    rt.backend().shutdown().await.unwrap();
    let rt = Runtime::new(backend_in_environment("agy", &environment), storage);
    ctx.input = "second request".into();
    rt.execute(request(), &ctx).await.unwrap();
    ctx.history.push(HistoryEntry::new(
        "large",
        vec![ModelContent::user_text("x".repeat(140_000))],
    ));
    ctx.history.push(HistoryEntry::new(
        "new",
        vec![ModelContent::user_text("new destination")],
    ));
    rt.execute(request(), &ctx).await.unwrap();
    ctx.input = "y".repeat(140_000).into();
    assert!(
        rt.execute(request(), &ctx)
            .await
            .unwrap_err()
            .to_string()
            .contains("safe inline limit")
    );
    rt.backend().shutdown().await.unwrap();

    let mut files: Vec<_> = std::fs::read_dir(capture)
        .unwrap()
        .map(|f| f.unwrap().path())
        .collect();
    files.sort();
    let calls: Vec<serde_json::Value> = files
        .iter()
        .map(|f| serde_json::from_slice(&std::fs::read(f).unwrap()).unwrap())
        .collect();
    assert_eq!(calls.len(), 3);
    for call in &calls {
        assert!(call["agent"].as_str().unwrap().contains(&old));
        assert!(call["input"].as_str().unwrap().len() < 1000);
    }
    assert!(
        calls[0]["input"]
            .as_str()
            .unwrap()
            .ends_with("bubble shop\n\ncurrent request")
    );
    assert_eq!(calls[0]["agent"], calls[1]["agent"]);
    assert_eq!(calls[0]["conversation"], calls[1]["conversation"]);
    assert_ne!(calls[1]["conversation"], calls[2]["conversation"]);
    assert!(
        calls[2]["input"]
            .as_str()
            .unwrap()
            .contains("new destination")
    );
}

#[tokio::test]
async fn antigravity_writer_prewarms_history_once_at_the_opening_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::open(dir.path().join("db")).await.unwrap();
    let session = storage
        .create_session_with_documents("2026-01-01T00:00:00Z", "player", vec![])
        .await
        .unwrap();
    let (backend, _fixture, _environment) = backend("agy");
    let rt = Runtime::new(backend, storage);
    let rt = rt.with_session(&rt.open_session(&session.id).unwrap());
    let mut ctx = context("writer");
    ctx.kind = nekos_inference::ContextKind::History;
    ctx.fixed = vec![ModelContent::user_text("Opening scene")];
    let authority = ctx.authority.as_mut().unwrap();
    authority.session_id = session.id;
    authority.committed_turn_ids.clear();
    let cancel = tokio_util::sync::CancellationToken::new();
    assert!(
        rt.prewarm_history(request(), &ctx, cancel.clone())
            .await
            .unwrap()
    );
    assert!(!rt.prewarm_history(request(), &ctx, cancel).await.unwrap());
}

#[tokio::test]
async fn antigravity_writer_preserves_canonical_base_across_reconcile_and_revision_invalidate() {
    let dir = tempfile::tempdir().unwrap();
    let capture = dir.path().join("workers");
    let control = ControlSpec {
        evidence_dir: Some(capture.clone()),
        ..Default::default()
    };
    let storage = Storage::open(dir.path().join("db")).await.unwrap();
    let (backend, _fixture, _environment) = backend_with_control("agy", &control);
    let rt = Runtime::new(backend, storage.clone());

    let rt = rt.with_session(&rt.open_session("business-one").unwrap());
    let long_history = "已提交的长对话历史。".repeat(6000);
    let fixed = ModelContent::user_text("CANON");
    let initial_history = vec![HistoryEntry::new(
        "turn-0",
        vec![ModelContent::model_text(&long_history)],
    )];

    let mut turn1 = context("writer");
    turn1.kind = nekos_inference::ContextKind::History;
    {
        let auth = turn1.authority.as_mut().unwrap();
        auth.attempt_id = Some("attempt-1".into());
        auth.committed_turn_ids = vec!["turn-0".into()];
    }
    turn1.fixed = vec![fixed.clone()];
    turn1.history = initial_history.clone();
    turn1.input = "## 当前时间\n2026-09-05\n## 本轮用户输入\n你好\n## 后台\n{transient}".into();

    let first = rt.execute(request(), &turn1).await.unwrap();
    assert_eq!(first.output.metrics.session_reused, Some(true));
    let first_response = first.response.clone().unwrap();

    // Unrevised turn commits: S_attempt retires while canonical base S remains clean.
    let mut committed_after_t1 = vec![fixed.clone()];
    committed_after_t1.extend(
        initial_history
            .iter()
            .flat_map(|entry| entry.messages.iter().cloned()),
    );
    let committed_t1_user = ModelContent::user_text("## 已提交回合\n\n### 用户输入\n\n你好");
    committed_after_t1.push(committed_t1_user.clone());
    committed_after_t1.push(first_response.clone());
    rt.finish_attempt_with_history(
        "attempt-1",
        nekos_inference::AttemptCompletion::TurnCommitted("turn-1"),
        &[nekos_inference::HistoryLaneOutcome::Reconcile {
            lane: "writer",
            committed_messages: &committed_after_t1,
        }],
    )
    .await
    .unwrap();

    // Turn 2 advances canonical base S incrementally (+1 turn) and forks a fresh S_attempt.
    let mut turn2 = context("writer");
    turn2.kind = nekos_inference::ContextKind::History;
    {
        let auth = turn2.authority.as_mut().unwrap();
        auth.parent_turn_id = Some("turn-1".into());
        auth.attempt_id = Some("attempt-2".into());
        auth.request_id = "request-2".into();
        auth.committed_turn_ids = vec!["turn-0".into(), "turn-1".into()];
    }
    turn2.fixed = vec![fixed.clone()];
    turn2.history = initial_history.clone();
    turn2.history.push(HistoryEntry::new(
        "turn-1",
        vec![committed_t1_user.clone(), first_response.clone()],
    ));
    turn2.input = "## 当前时间\n2026-09-05\n## 本轮用户输入\n继续".into();

    let second = rt.execute(request(), &turn2).await.unwrap();
    assert_ne!(
        first.handle, second.handle,
        "each attempt must fork a fresh ephemeral S_attempt from canonical base S"
    );
    assert_eq!(second.output.metrics.session_reused, Some(true));

    // Turn 2 triggers revision: Invalidate retires S_attempt while canonical base S stays clean!
    rt.finish_attempt_with_history(
        "attempt-2",
        nekos_inference::AttemptCompletion::TurnCommitted("turn-2"),
        &[nekos_inference::HistoryLaneOutcome::Invalidate { lane: "writer" }],
    )
    .await
    .unwrap();
    let rows = storage
        .backend_conversations_for_session("business-one")
        .await
        .unwrap();
    assert!(
        rows.iter()
            .any(|r| r.authority.lane.starts_with("base:")
                && r.state == nekos_inference::ConversationState::Clean),
        "canonical committed base S must remain Clean after revision invalidation"
    );
    assert!(
        rows.iter()
            .any(|r| r.authority.lane == "writer"
                && r.state == nekos_inference::ConversationState::Stale),
        "ephemeral attempt fork S_attempt must be marked Stale on finish"
    );

    // Turn 3 still reuses canonical base S incrementally without cold rebuild or rejected draft!
    let mut turn3 = context("writer");
    turn3.kind = nekos_inference::ContextKind::History;
    {
        let auth = turn3.authority.as_mut().unwrap();
        auth.parent_turn_id = Some("turn-2".into());
        auth.attempt_id = Some("attempt-3".into());
        auth.request_id = "request-3".into();
        auth.committed_turn_ids = vec!["turn-0".into(), "turn-1".into(), "turn-2".into()];
    }
    turn3.fixed = vec![fixed];
    turn3.history = initial_history;
    turn3.history.push(HistoryEntry::new(
        "turn-1",
        vec![committed_t1_user, first_response],
    ));
    turn3.history.push(HistoryEntry::new(
        "turn-2",
        vec![
            ModelContent::user_text("## 已提交回合\n\n### 用户输入\n\n继续"),
            ModelContent::model_text("{\"greeting\":\"revised\"}"),
        ],
    ));
    turn3.input = "## 当前时间\n2026-09-05\n## 本轮用户输入\n第三轮".into();

    let third = rt.execute(request(), &turn3).await.unwrap();
    assert_ne!(second.handle, third.handle);
    assert_eq!(third.output.metrics.session_reused, Some(true));
    rt.backend().shutdown().await.unwrap();

    let mut paths: Vec<_> = std::fs::read_dir(&capture)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    paths.sort();
    let calls: Vec<serde_json::Value> = paths
        .into_iter()
        .map(|path| serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap())
        .collect();
    // 6 calls total: (base ACK + fork) x 3 turns, all reusing the SAME canonical base session & pid!
    assert_eq!(calls.len(), 6, "expected 3x(base ACK + attempt fork)");
    for call in &calls {
        assert!(call["agent"].as_str().unwrap().contains(&long_history));
        assert!(!call["input"].as_str().unwrap().contains(&long_history));
    }
    let base_id = &calls[0]["conversation"];
    assert_eq!(&calls[2]["conversation"], base_id, "Turn 2 ACK must reuse canonical base S");
    assert_eq!(&calls[4]["conversation"], base_id, "Turn 3 ACK must reuse canonical base S");
    assert!(
        calls[4]["input"]
            .as_str()
            .unwrap()
            .contains("{\"greeting\":\"revised\"}"),
        "Turn 3 ACK must append only the newly committed Turn 2 revision"
    );
    assert!(
        !calls[4]["input"].as_str().unwrap().contains("已提交的长对话历史"),
        "Turn 3 ACK must not cold-resend Turn 0 history"
    );
    assert!(
        calls.iter().all(|c| c["pid"] == calls[0]["pid"]),
        "all 3 turns share one pooled ACP process"
    );
}

fn insert_old_thread(path: &std::path::Path, session: &str, handle: &str) {
    let db = tokio_rusqlite::rusqlite::Connection::open(path).unwrap();
    db.execute("INSERT INTO corrector_threads(session_id,lane,thread_id,fingerprint,full_context) VALUES(?1,'audit',?2,'old',1)", [session,handle]).unwrap();
}
fn active_old_threads(path: &std::path::Path) -> i64 {
    let db = tokio_rusqlite::rusqlite::Connection::open(path).unwrap();
    db.query_row(
        "SELECT count(*) FROM corrector_threads WHERE active=1",
        [],
        |r| r.get(0),
    )
    .unwrap()
}
