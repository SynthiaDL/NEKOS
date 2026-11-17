//! Native transport tests for the common session manager, independent of business role schemas.
mod common;
#[path = "support/process.rs"]
mod process;
use nekos::components::context::persistence::load_context;
use nekos::inference::Error as InferenceError;
use nekos::{
    inference::{
        Authority, Backend, LogicalContext, Runtime,
        types::{CallOptions, ModelContent, StructuredRequest},
    },
    storage::Storage,
};
use serde_json::json;
use std::sync::Arc;
fn backend(kind: &str) -> (Arc<dyn Backend>, common::CliEnvironmentFixture) {
    let (binary, backend_name) = match kind {
        "codex" => (env!("CARGO_BIN_EXE_fake_codex"), "codex-app-server"),
        "claude" => (env!("CARGO_BIN_EXE_fake_claude"), "claude-code"),
        "agy" => (env!("CARGO_BIN_EXE_fake_agy"), "antigravity"),
        _ => panic!(),
    };
    let environment = common::CliEnvironmentFixture::new(binary.into(), backend_name);
    let backend = backend_in_environment(kind, &environment);
    (backend, environment)
}
fn backend_in_environment(
    kind: &str,
    environment: &common::CliEnvironmentFixture,
) -> Arc<dyn Backend> {
    match kind {
        "codex" => Arc::new(
            nekos::inference::backends::codex_app_server::CodexTransport::new(
                environment.prepared(),
                "fixture".into(),
                "low".into(),
            )
            .unwrap(),
        ),
        "claude" => Arc::new(
            nekos::inference::backends::claude_code::ClaudeTransport::new(
                environment.prepared(),
                "fixture".into(),
                "low".into(),
                128_000,
            )
            .unwrap(),
        ),
        "agy" => Arc::new(
            nekos::inference::backends::antigravity::AntigravityTransport::new(
                environment.prepared(),
                "fixture".into(),
                "low".into(),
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
}
fn request() -> StructuredRequest {
    StructuredRequest {
        logical_context: None,
        name: "fixture".into(),
        instructions: "Fixed background. No tools.".into(),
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
        let (backend, _environment) = backend(kind);
        let rt = Runtime::new(backend, Some(storage.clone()));
        let mut c = context("persona");
        c.fixed = vec![ModelContent::user_text("fixed canon")];
        c.history = vec![ModelContent::user_text("SELECTED HISTORY")];
        let first = rt.execute(request(), &c).await.unwrap();
        let second = rt.execute(request(), &c).await.unwrap();
        assert_eq!(first.handle == second.handle, kind != "claude", "{kind}");
        let a = c.authority.as_mut().unwrap();
        a.lane = "audit".into();
        let other = rt.execute(request(), &c).await.unwrap();
        assert_ne!(first.handle, other.handle);
        let rows = storage
            .backend_conversations_for_session("business-one")
            .await
            .unwrap();
        assert_eq!(rows.len(), if kind == "claude" { 0 } else { 2 });
    }
}
#[tokio::test]
async fn native_failures_discard_handle_and_next_request_rebuilds() {
    for kind in ["codex", "claude", "agy"] {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::open(dir.path().join("db")).await.unwrap();
        let (backend, _environment) = backend(kind);
        let rt = Runtime::new(backend, Some(storage.clone()));
        let mut c = context("persona");
        c.input = if kind == "codex" {
            "FAKE_EOF"
        } else {
            "PROBE_TOOL"
        }
        .into();
        assert!(rt.execute(request(), &c).await.is_err(), "{kind}");
        c.input = "rebuild".into();
        rt.execute(request(), &c).await.unwrap();
        let rows = storage
            .backend_conversations_for_session("business-one")
            .await
            .unwrap();
        assert!(
            rows.iter()
                .all(|r| r.state == nekos::inference::ConversationState::Pending)
        );
    }
}
#[tokio::test]
async fn process_writer_reuses_revision_and_rebuilds_after_rollback() {
    for kind in ["claude", "agy"] {
        let dir = tempfile::tempdir().unwrap();
        let (backend, _environment) = backend(kind);
        let rt = Runtime::new(
            backend,
            Some(Storage::open(dir.path().join("db")).await.unwrap()),
        );
        let mut c = context("writer");
        c.kind = nekos::inference::ContextKind::History;
        c.fixed = vec![ModelContent::user_text("CANON")];
        c.history = vec![
            ModelContent::user_text("AUTHORITATIVE"),
            ModelContent::model_text("committed"),
        ];
        let capture = dir.path().join("workers");
        c.input = format!("current\nEVIDENCE={}", capture.display()).into();
        let a = rt.execute(request(), &c).await.unwrap();
        let handle = a.handle.clone();
        c.history.push(ModelContent::user_text(c.input.text()));
        c.history.push(a.response.unwrap());
        c.input = format!("revision\nEVIDENCE={}", capture.display()).into();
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
        assert_eq!(calls.len(), 2, "{kind}");
        assert_eq!(calls[0]["pid"], calls[1]["pid"], "{kind}");
        c.history.truncate(2);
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
        let (backend, _environment) = backend(kind);
        let rt = Runtime::new(backend, Some(storage.clone()));
        let mut c = context("persona");
        let authority = c.authority.as_mut().unwrap();
        authority.session_id = session.id.clone();
        authority.committed_turn_ids.clear();
        let ready = dir.path().join("ready");
        c.input = format!("PROBE_SLEEP\nREADY={}", ready.display()).into();
        // Poll the actual transport until the fake confirms receipt of this request.
        // Dropping this future then exercises the transport's cancellation cleanup.
        let mut pending = Box::pin(rt.execute(request(), &c));
        tokio::select! {
            result = &mut pending => panic!("{kind} completed before cancellation: {result:?}"),
            () = process::wait_for_path(&ready) => {},
        }
        let old_pid: i32 = std::fs::read_to_string(&ready).unwrap().parse().unwrap();
        drop(pending);
        process::wait_for_exit(old_pid).await;
        let rebuilt_ready = dir.path().join("rebuilt-ready");
        c.input = format!("rebuilt\nREADY={}", rebuilt_ready.display()).into();
        tokio::time::timeout(process::DEADLINE, rt.execute(request(), &c))
            .await
            .unwrap()
            .unwrap();
        let new_pid: i32 = std::fs::read_to_string(rebuilt_ready)
            .unwrap()
            .parse()
            .unwrap();
        assert_ne!(old_pid, new_pid, "{kind} must start a fresh worker");
        let rows = storage
            .backend_conversations_for_session(&session.id)
            .await
            .unwrap();
        assert_eq!(rows.len(), if kind == "claude" { 0 } else { 1 }, "{kind}");
        assert!(
            rows.iter()
                .all(|r| r.state == nekos::inference::ConversationState::Pending)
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
        let (backend, _environment) = backend(kind);
        let rt = Runtime::new(backend, None);
        for opt in [
            CallOptions {
                max_output_tokens: Some(20),
                ..Default::default()
            },
            CallOptions {
                cache_key: Some("key".into()),
                ..Default::default()
            },
            CallOptions {
                thinking_enabled: Some(false),
                ..Default::default()
            },
        ] {
            let mut r = request();
            r.options = opt;
            assert!(
                matches!(
                    rt.execute(r, &context("ordinary")).await,
                    Err(InferenceError::UnsupportedCallOption { .. })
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
    let (backend, _environment) = backend("claude");
    let rt = Runtime::new(backend, Some(s.clone()));
    let mut c = context("writer");
    c.kind = nekos::inference::ContextKind::History;
    c.input = "PROBE_MULTI_STEP".into();
    let out = rt.execute(request(), &c).await.unwrap();
    assert_eq!(out.output.usage.input_tokens, 300);
    let rows = s
        .backend_conversations_for_session("business-one")
        .await
        .unwrap();
    assert_eq!(rows[0].last_input_tokens, 150);
    assert_eq!(rows[0].cold_input_tokens, 150);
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
        let (binary, name) = if kind == "claude" {
            (env!("CARGO_BIN_EXE_fake_claude"), "claude-code")
        } else {
            (env!("CARGO_BIN_EXE_fake_agy"), "antigravity")
        };
        let environment = common::CliEnvironmentFixture::new(binary.into(), name);
        let make = || -> Arc<dyn Backend> {
            if kind == "claude" {
                Arc::new(
                    nekos::inference::backends::claude_code::ClaudeTransport::new(
                        environment.prepared(),
                        "restore-missing".into(),
                        "low".into(),
                        128_000,
                    )
                    .unwrap(),
                )
            } else {
                Arc::new(
                    nekos::inference::backends::antigravity::AntigravityTransport::new(
                        environment.prepared(),
                        "restore-missing".into(),
                        "low".into(),
                    )
                    .unwrap(),
                )
            }
        };
        let mut c = context("writer");
        c.kind = nekos::inference::ContextKind::History;
        let rt = Runtime::new(make(), Some(s.clone()));
        let first = rt.execute(request(), &c).await.unwrap();
        let handle = first.handle.clone();
        c.history.push(ModelContent::user_text(c.input.text()));
        c.history.push(first.response.unwrap());
        drop(rt);
        let rt = Runtime::new(make(), Some(s.clone()));
        c.input = "authoritative revision".into();
        let out = rt.execute(request(), &c).await.unwrap();
        assert_ne!(handle, out.handle);
        assert_eq!(out.output.metrics.request_attempts, 2, "{kind}");
        c.history.push(ModelContent::user_text(c.input.text()));
        c.history.push(out.response.unwrap());
        c.input = "PROBE_TOOL".into();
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
    let (transport, _environment) = backend("codex");
    let rt = Runtime::new(transport, Some(s.clone()));
    let mut c = context("persona");
    let handle = rt.execute(request(), &c).await.unwrap().handle;
    rt.finish_attempt(
        "a",
        nekos::inference::AttemptCompletion::TurnCommitted("turn-one"),
    )
    .await
    .unwrap();
    drop(rt);
    let rt = Runtime::new(backend_in_environment("codex", &_environment), Some(s));
    let a = c.authority.as_mut().unwrap();
    a.attempt_id = Some("b".into());
    a.parent_turn_id = Some("turn-one".into());
    assert_eq!(handle, rt.execute(request(), &c).await.unwrap().handle);
}

#[tokio::test]
async fn moving_client_into_configuration_preserves_its_lifecycle_owner() {
    use nekos::contracts::backend::ConversationState;
    use nekos::inference::{
        InferenceClient,
        types::{ConfiguredClient, StructuredClient},
    };
    let dir = tempfile::tempdir().unwrap();
    let store = Storage::open(dir.path().join("db")).await.unwrap();
    let (backend, _environment) = backend("codex");
    let first = InferenceClient::new(backend, Some(store.clone()));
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
            nekos::inference::AttemptCompletion::TurnCommitted("turn-one"),
        )
        .await
        .unwrap();
    let committed = store
        .backend_conversations_for_session("business-one")
        .await
        .unwrap();
    assert_eq!(committed[0].state, ConversationState::Clean);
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
