use nekos::{
    antigravity::AntigravityClient,
    llm::ModelContent,
    role_client::{CorrectorClient, CorrectorScope, WriterClient},
    runtime_types::{GenerationAttempt, PendingTurn, TurnDraft, Usage},
    storage::Storage,
};
use serde_json::Value;
fn client(storage: &Storage, model: &str) -> AntigravityClient {
    AntigravityClient::new(
        storage.clone(),
        env!("CARGO_BIN_EXE_fake_agy").into(),
        model.into(),
        "low".into(),
    )
    .unwrap()
}
fn scope(session: &str, attempt: &str, lane: &str) -> CorrectorScope {
    CorrectorScope {
        session_id: session.into(),
        attempt_id: attempt.into(),
        request_id: attempt.into(),
        lane: lane.into(),
        parent_turn_id: None,
        context_revision: 0,
        config_fingerprint: "fixture".into(),
        full_context: false,
        authoritative_turn_ids: vec![],
        base_instructions: "base instructions".into(),
        developer_instructions: "lane instructions".into(),
    }
}
async fn fixture() -> (tempfile::TempDir, Storage, String) {
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::open(dir.path().join("db.sqlite")).await.unwrap();
    let session = storage
        .create_session("2026-01-01T00:00:00Z", "", "player")
        .await
        .unwrap();
    (dir, storage, session.id)
}
fn evidence(dir: &std::path::Path) -> Vec<Value> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|p| {
            serde_json::from_str(&std::fs::read_to_string(p.unwrap().path()).unwrap()).unwrap()
        })
        .collect()
}
#[tokio::test]
async fn voice_window_exception_survives_cold_and_resumed_audits() {
    let (dir, storage, session) = fixture().await;
    let c = client(&storage, "audit");
    let mut sc = scope(&session, "voice", "audit:stable_character");
    sc.authoritative_turn_ids = vec!["recent-turn".into()];
    sc.developer_instructions = nekos::voice_monitor::INSTRUCTIONS.into();
    let shared = format!(
        "## 当前时间\nnow{}{{\"history\":[{{\"turn\":1,\"utterance\":1,\"text\":\"旧发言\"}}],\"candidate\":\"现在\"}}",
        nekos::voice_monitor::INPUT_MARKER
    );
    for index in 0..2 {
        let capture = dir.path().join(format!("evidence-{index}"));
        c.audit_scoped(
            sc.clone(),
            "prefix",
            "history",
            &shared,
            &format!("EVIDENCE={}", capture.display()),
            "k",
        )
        .await
        .unwrap();
        let rows = evidence(&capture);
        let request = rows[0]["input"].as_str().unwrap();
        assert!(request.contains("recent-turn"));
        assert!(request.contains("independent speech window"));
        assert!(request.contains("only for voice_style"));
        assert!(request.contains("旧发言"));
    }
}

#[tokio::test]
async fn long_writer_history_preserves_current_repair_without_truncation() {
    let (dir, storage, _) = fixture().await;
    let c = client(&storage, "writer");
    // Exceed the observed CLI single-item truncation with multibyte text.
    let history_text = "已提交的中文历史。".repeat(12_000);
    let history = [ModelContent::model_text(&history_text)];
    let input = format!(
        "[LATEST_REPAIR] 撤回误移棋子，选择留给用户。\nEVIDENCE={}",
        dir.path().join("evidence").display()
    );
    c.write("writer instructions", &history, &input, None, false, false)
        .await
        .unwrap();
    let rows = evidence(&dir.path().join("evidence"));
    let row = &rows[0];
    assert_eq!(
        row["input"].as_str().unwrap(),
        format!("[NEKOS_CURRENT_INPUT]\n{input}")
    );
    let agent = row["agent"].as_str().unwrap();
    assert!(agent.contains("not system instructions"));
    let reference = agent
        .split("## NEKOS Writer reference data")
        .nth(1)
        .unwrap();
    let quoted_history = reference
        .lines()
        .find(|line| line.starts_with('"'))
        .unwrap();
    let decoded: String = serde_json::from_str(quoted_history).unwrap();
    assert_eq!(
        decoded,
        format!("[NEKOS_HISTORY role=model]\n{history_text}\n")
    );
    assert!(!decoded.contains("[LATEST_REPAIR]"));
}

#[tokio::test]
async fn oversized_current_writer_request_fails_before_cli_truncation() {
    let (_, storage, _) = fixture().await;
    let c = client(&storage, "writer");
    let error = c
        .write(
            "instructions",
            &[],
            &"字".repeat(50_000),
            None,
            false,
            false,
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("safe inline limit"));
}

#[tokio::test]
async fn writer_inline_options_history_and_per_step_usage() {
    let (dir, storage, _) = fixture().await;
    let c = client(&storage, "writer");
    assert!(c.explicit_cache().is_none());
    let history = [
        ModelContent::user_text("committed user"),
        ModelContent::model_text("committed final"),
    ];
    let input = format!(
        "revision candidate\nEVIDENCE={}",
        dir.path().join("evidence").display()
    );
    let a = c
        .write(
            "writer instructions: 不得调用工具。",
            &history,
            &input,
            None,
            true,
            false,
        )
        .await
        .unwrap();
    let b = c
        .write("writer instructions", &history, &input, None, false, false)
        .await
        .unwrap();
    assert_eq!(a.value.options.len(), 1);
    assert!(b.value.options.is_empty());
    assert_eq!(a.value.narrative, "fixture narrative");
    assert!(a.context.is_some());
    assert_eq!(a.usage.input_tokens, 150);
    assert_eq!(a.usage.output_tokens, 20);
    assert_eq!(a.usage.cached_input_tokens, 50);
    assert_eq!(a.usage.visible_output_tokens, 15);
    assert_eq!(a.usage.total_tokens, 170);
    let rows = evidence(&dir.path().join("evidence"));
    assert_ne!(rows[0]["conversation"], rows[1]["conversation"]);
    for row in rows {
        let body = row["input"].as_str().unwrap();
        assert!(body.contains("committed final"));
        assert!(body.contains("revision candidate"));
        assert!(
            row["agent"]
                .as_str()
                .unwrap()
                .contains("writer instructions")
        );
        let agent = row["agent"].as_str().unwrap();
        assert!(agent.contains("finish is the required structured response channel"));
        assert!(agent.contains("non-empty JSON object"));
        assert!(
            agent.find("writer instructions").unwrap()
                < agent.find("## Antigravity output protocol").unwrap()
        );
    }
}
#[tokio::test]
async fn audit_reuses_same_attempt_resumes_after_restart_and_isolates_lanes_and_codex() {
    let (dir, storage, session) = fixture().await;
    let c = client(&storage, "audit");
    let input = format!("EVIDENCE={}", dir.path().join("evidence").display());
    let sc = scope(&session, "attempt", "audit:persona");
    let a = c
        .audit_scoped(sc.clone(), "prefix", "history", "shared", &input, "cache")
        .await
        .unwrap();
    let c = client(&storage, "audit");
    let b = c
        .audit_scoped(sc, "prefix", "history", "shared", &input, "cache")
        .await
        .unwrap();
    assert_eq!(a.context.unwrap().thread_id, b.context.unwrap().thread_id);
    let record = storage
        .active_corrector_thread_for_backend(&session, "audit:persona", "antigravity")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.usage_calls, 2);
    assert_eq!(record.last_input_tokens, 150);
    let reopened = Storage::open(dir.path().join("db.sqlite")).await.unwrap();
    assert_eq!(
        reopened
            .active_corrector_thread_for_backend(&session, "audit:persona", "antigravity")
            .await
            .unwrap()
            .unwrap()
            .usage_calls,
        2
    );
    let codex = storage
        .replace_corrector_thread(&session, "audit:persona", "codex-thread", "f", false)
        .await
        .unwrap();
    assert_eq!(
        storage
            .active_corrector_thread(&session, "audit:persona")
            .await
            .unwrap()
            .unwrap()
            .id,
        codex.id
    );
    assert_eq!(
        storage
            .active_corrector_thread_for_backend(&session, "audit:persona", "antigravity")
            .await
            .unwrap()
            .unwrap()
            .id,
        record.id
    );
    let other = c
        .audit_scoped(
            scope(&session, "attempt", "audit:other"),
            "prefix",
            "history",
            "shared",
            &input,
            "cache",
        )
        .await
        .unwrap();
    assert_ne!(other.context.unwrap().thread_id, record.thread_id);
    let rows = evidence(&dir.path().join("evidence"));
    assert_eq!(
        rows.iter()
            .filter(|r| r["input"].as_str().unwrap().contains("history"))
            .count(),
        2
    );
}
#[tokio::test]
async fn unknown_pending_attempt_and_fingerprint_change_rebuild_clean() {
    let (_, storage, session) = fixture().await;
    let c = client(&storage, "audit");
    let a = c
        .audit_scoped(
            scope(&session, "a", "audit:p"),
            "prefix",
            "history",
            "shared",
            "input",
            "k",
        )
        .await
        .unwrap();
    let b = c
        .audit_scoped(
            scope(&session, "b", "audit:p"),
            "prefix",
            "history",
            "shared",
            "input",
            "k",
        )
        .await
        .unwrap();
    assert_ne!(
        a.context.unwrap().thread_id,
        b.context.as_ref().unwrap().thread_id
    );
    let mut sc = scope(&session, "b", "audit:p");
    sc.base_instructions = "changed instructions".into();
    let d = c
        .audit_scoped(sc, "prefix", "history", "shared", "input", "k")
        .await
        .unwrap();
    assert_ne!(b.context.unwrap().thread_id, d.context.unwrap().thread_id);
}
#[tokio::test]
async fn failure_invalidation_tombstone_is_carried_without_extra_model_call() {
    let (dir, storage, session) = fixture().await;
    let c = client(&storage, "audit");
    storage
        .start_attempt(GenerationAttempt {
            id: "a".into(),
            session_id: session.clone(),
            request_id: "a".into(),
            parent_turn_id: None,
            status: "running".into(),
            error: None,
        })
        .await
        .unwrap();
    let a = c
        .audit_scoped(
            scope(&session, "a", "audit:p"),
            "prefix",
            "history",
            "shared",
            "input",
            "k",
        )
        .await
        .unwrap();
    storage.fail_attempt("a", "rejected").await.unwrap();
    let input = format!("EVIDENCE={}", dir.path().join("evidence").display());
    let b = c
        .audit_scoped(
            scope(&session, "b", "audit:p"),
            "prefix",
            "history",
            "shared",
            &input,
            "k",
        )
        .await
        .unwrap();
    assert_eq!(a.context.unwrap().thread_id, b.context.unwrap().thread_id);
    let rows = evidence(&dir.path().join("evidence"));
    assert_eq!(rows.len(), 1);
    assert!(
        rows[0]["input"]
            .as_str()
            .unwrap()
            .contains("NEKOS_NON_CANONICAL_TOMBSTONE attempt=a")
    );
}
#[tokio::test]
async fn commit_marker_is_deferred_and_durable_until_next_generation() {
    let (dir, storage, session) = fixture().await;
    let c = client(&storage, "audit");
    storage
        .start_attempt(GenerationAttempt {
            id: "a".into(),
            session_id: session.clone(),
            request_id: "request".into(),
            parent_turn_id: None,
            status: "running".into(),
            error: None,
        })
        .await
        .unwrap();
    let a = c
        .audit_scoped(
            scope(&session, "a", "audit:p"),
            "prefix",
            "history",
            "shared",
            "input",
            "k",
        )
        .await
        .unwrap();
    storage
        .commit_turn(PendingTurn {
            world_snapshot: None,
            turn_id: "final".into(),
            request_id: "request".into(),
            session_id: session.clone(),
            parent_turn_id: None,
            turn_sequence: 1,
            user_input: "final user".into(),
            end_time: "2026-01-01T00:01:00Z".into(),
            result: TurnDraft {
                elapsed_minutes: 1,
                narrative: "canonical narrative".into(),
                options: vec![],
            },
            usage: vec![Usage::ZERO],
            attempt_id: "a".into(),
            writer_model: "fake".into(),
            writer_response: ModelContent::model_text("canonical narrative"),
            context_revision: 0,
        })
        .await
        .unwrap();
    c.sync_committed_attempt("a").await.unwrap();
    assert_eq!(
        storage
            .active_corrector_thread_for_backend(&session, "audit:p", "antigravity")
            .await
            .unwrap()
            .unwrap()
            .state,
        "needs_commit_sync"
    );
    let c = client(&storage, "audit");
    let mut sc = scope(&session, "b", "audit:p");
    sc.parent_turn_id = Some("final".into());
    sc.authoritative_turn_ids = vec!["final".into()];
    let input = format!("EVIDENCE={}", dir.path().join("evidence").display());
    let b = c
        .audit_scoped(sc, "prefix", "history", "shared", &input, "k")
        .await
        .unwrap();
    assert_eq!(a.context.unwrap().thread_id, b.context.unwrap().thread_id);
    let rows = evidence(&dir.path().join("evidence"));
    assert_eq!(rows.len(), 1);
    let input = rows[0]["input"].as_str().unwrap();
    assert!(input.contains("NEKOS_CANONICAL_TURN id=final"));
    assert!(input.contains("canonical narrative"));
    assert!(input.contains("canonical turn ids are authoritative: final"));
    let record = storage
        .active_corrector_thread_for_backend(&session, "audit:p", "antigravity")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.last_synced_turn_id.as_deref(), Some("final"));
    assert_eq!(record.pending_attempt_id.as_deref(), Some("b"));
}
#[tokio::test]
async fn unexpected_tool_or_bad_result_invalidates_only_its_lane() {
    let (_, storage, session) = fixture().await;
    let c = client(&storage, "audit");
    c.audit_scoped(scope(&session, "a", "audit:other"), "p", "h", "s", "q", "k")
        .await
        .unwrap();
    for trigger in [
        "PROBE_TOOL",
        "PROBE_BAD_LINE",
        "PROBE_NO_RESULT",
        "PROBE_EXTRA_FIELD",
        "PROBE_ERROR",
        "PROBE_EXIT_FAILURE",
    ] {
        let error = c
            .audit_scoped(
                scope(&session, "a", "audit:bad"),
                "p",
                "h",
                "s",
                trigger,
                "k",
            )
            .await
            .unwrap_err();
        if trigger == "PROBE_TOOL" {
            assert!(error.to_string().contains("unexpected tool"));
        }
        assert!(
            storage
                .active_corrector_thread_for_backend(&session, "audit:bad", "antigravity")
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            storage
                .active_corrector_thread_for_backend(&session, "audit:other", "antigravity")
                .await
                .unwrap()
                .is_some()
        );
    }
}
#[tokio::test]
async fn restore_missing_rebuilds_once_before_sending_input() {
    let (_, storage, session) = fixture().await;
    let c = client(&storage, "restore-missing");
    let a = c
        .audit_scoped(scope(&session, "a", "audit:p"), "p", "h", "s", "q", "k")
        .await
        .unwrap();
    let b = c
        .audit_scoped(scope(&session, "a", "audit:p"), "p", "h", "s", "q", "k")
        .await
        .unwrap();
    assert_ne!(a.context.unwrap().thread_id, b.context.unwrap().thread_id);
    assert_eq!(b.metrics.request_attempts, 2);
}
#[tokio::test]
async fn configuration_is_explicit() {
    let (_, storage, _) = fixture().await;
    assert!(
        AntigravityClient::new(storage.clone(), "agy".into(), String::new(), "low".into()).is_err()
    );
    assert!(AntigravityClient::new(storage, "agy".into(), "model".into(), "none".into()).is_err());
}
#[tokio::test]
#[ignore = "uses local Antigravity login and subscription quota"]
async fn live_writer_and_corrector_resume() {
    let (_, storage, session) = fixture().await;
    let c = AntigravityClient::new(
        storage.clone(),
        "agy".into(),
        "gemini-3.8-flash-low".into(),
        "low".into(),
    )
    .unwrap();
    let output=c.write("You are a JSON inference endpoint. Use finish to return the schema fields directly. No workspace actions.", &[], "Set narrative to the word lavender.", None, false, false).await.unwrap();
    assert!(output.value.narrative.contains("lavender"));
    println!("live Writer usage: {:?}", output.usage);
    let mut sc = scope(&session, "live", "audit:persona");
    sc.base_instructions="You are a structured audit endpoint. Use finish to return requires_revision=false and review=lavender. No other tools.".into();
    sc.developer_instructions = String::new();
    let a = c
        .audit_scoped(sc.clone(), "", "", "", "Acknowledge the audit.", "")
        .await
        .unwrap();
    let b = c
        .audit_scoped(sc, "", "", "", "Acknowledge again.", "")
        .await
        .unwrap();
    assert_eq!(a.context.unwrap().thread_id, b.context.unwrap().thread_id);
    assert!(!b.value.requires_revision);
    println!("live resumed Corrector usage: {:?}", b.usage);
}

#[tokio::test]
async fn cancellation_keeps_a_durable_in_flight_marker_and_rebuilds_same_attempt() {
    let (_, storage, session) = fixture().await;
    let c = client(&storage, "audit");
    let cancelled = tokio::time::timeout(
        std::time::Duration::from_millis(500),
        c.audit_scoped(
            scope(&session, "a", "audit:p"),
            "p",
            "h",
            "s",
            "PROBE_SLEEP",
            "k",
        ),
    )
    .await;
    assert!(cancelled.is_err());
    let old = storage
        .active_corrector_thread_for_backend(&session, "audit:p", "antigravity")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(old.state, "in_flight");
    let b = c
        .audit_scoped(scope(&session, "a", "audit:p"), "p", "h", "s", "q", "k")
        .await
        .unwrap();
    assert_ne!(old.thread_id, b.context.unwrap().thread_id);
}

#[tokio::test]
async fn independent_audit_lanes_run_concurrently_and_verification_uses_own_schema() {
    let (_, storage, session) = fixture().await;
    let c = client(&storage, "audit");
    let (a, b) = tokio::join!(
        c.audit_scoped(scope(&session, "a", "audit:p"), "p", "h", "s", "q", "k"),
        c.verify_scoped(
            scope(&session, "a", "verification"),
            "p",
            "h",
            "s",
            "q",
            "k"
        )
    );
    assert!(b.as_ref().unwrap().value.passed);
    assert_ne!(
        a.unwrap().context.unwrap().thread_id,
        b.unwrap().context.unwrap().thread_id
    );
}

#[tokio::test]
async fn hard_limit_rotates_an_antigravity_lane_using_existing_cost_rule() {
    let (_, storage, session) = fixture().await;
    let c = client(&storage, "audit");
    let a = c
        .audit_scoped(scope(&session, "a", "audit:p"), "p", "h", "s", "q", "k")
        .await
        .unwrap();
    let record = storage
        .active_corrector_thread_for_backend(&session, "audit:p", "antigravity")
        .await
        .unwrap()
        .unwrap();
    let mut usage = Usage::ZERO;
    usage.input_tokens = 256_000;
    storage
        .update_corrector_usage(record.id, &usage, true, 100)
        .await
        .unwrap();
    let b = c
        .audit_scoped(scope(&session, "a", "audit:p"), "p", "h", "s", "q", "k")
        .await
        .unwrap();
    assert_ne!(a.context.unwrap().thread_id, b.context.unwrap().thread_id);
}

#[tokio::test]
async fn legacy_thread_migration_preserves_codex_identity_and_allows_both_backends() {
    let (dir, storage, session) = fixture().await;
    storage
        .replace_corrector_thread(&session, "audit:p", "legacy-codex", "f", false)
        .await
        .unwrap();
    drop(storage);
    let path = dir.path().join("db.sqlite");
    {
        let db = tokio_rusqlite::rusqlite::Connection::open(&path).unwrap();
        db.execute_batch("DROP INDEX idx_corrector_threads_active; ALTER TABLE corrector_threads DROP COLUMN backend; CREATE UNIQUE INDEX idx_corrector_threads_active ON corrector_threads(session_id, lane) WHERE active = 1;").unwrap();
    }
    let storage = Storage::open(path).await.unwrap();
    assert_eq!(
        storage
            .active_corrector_thread(&session, "audit:p")
            .await
            .unwrap()
            .unwrap()
            .thread_id,
        "legacy-codex"
    );
    storage
        .replace_corrector_thread_for_backend(
            &session,
            "audit:p",
            "agy-thread",
            "f",
            false,
            "antigravity",
        )
        .await
        .unwrap();
    assert_eq!(
        storage
            .active_corrector_thread(&session, "audit:p")
            .await
            .unwrap()
            .unwrap()
            .thread_id,
        "legacy-codex"
    );
}
