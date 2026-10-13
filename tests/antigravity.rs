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
    let output = c
        .write("writer instructions", &history, &input, None, false, false)
        .await
        .unwrap();
    let rows = evidence(&dir.path().join("evidence"));
    let row = &rows[0];
    assert_eq!(
        row["input"].as_str().unwrap(),
        format!(
            "[NEKOS_WRITER_HISTORY_SYNC retain_messages=1 discard_messages=0 append_messages=0]\n[NEKOS_CURRENT_INPUT]\n{input}"
        )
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
        format!("[NEKOS_HISTORY role=model]\n[NEKOS_HISTORY_INDEX=0]\n{history_text}\n")
    );
    assert!(!decoded.contains("[LATEST_REPAIR]"));
    let capture = dir.path().join("second");
    let resumed_history = vec![
        history[0].clone(),
        ModelContent::user_text(&input),
        output.context.unwrap(),
    ];
    c.write(
        "writer instructions",
        &resumed_history,
        &format!("EVIDENCE={}\nsecond repair", capture.display()),
        None,
        false,
        false,
    )
    .await
    .unwrap();
    let second = evidence(&capture).remove(0);
    assert_eq!(row["conversation"], second["conversation"]);
    assert!(second["input"].as_str().unwrap().len() < 1000);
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
    drop(c);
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
    drop(c);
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
    drop(c);
    let c = client(&storage, "restore-missing");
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
    let instructions = "You are a JSON inference endpoint. Use finish to return the schema fields directly. No workspace actions. Padding in reference history is irrelevant.";
    let mut history = vec![ModelContent::user_text(format!(
        "Reference padding: {}",
        " alpha".repeat(6000)
    ))];
    let first_input = "Call finish with narrative set to lavender. Do not call a tool named narrative or any workspace tool.";
    let output = c
        .write(instructions, &history, first_input, None, false, false)
        .await
        .unwrap();
    assert!(output.value.narrative.contains("lavender"));
    println!("live Writer usage: {:?}", output.usage);
    history.push(ModelContent::user_text(first_input));
    history.push(output.context.unwrap());
    let revised = c
        .write(
            instructions,
            &history,
            "Revise narrative to the word cedar.",
            None,
            false,
            false,
        )
        .await
        .unwrap();
    assert!(revised.value.narrative.contains("cedar"));
    assert!(
        revised.usage.input_tokens < output.usage.input_tokens + output.usage.output_tokens + 1500,
        "revision resent large history: {:?}",
        revised.usage
    );
    println!("live resumed Writer usage: {:?}", revised.usage);
    history.truncate(1);
    history.push(ModelContent::user_text("## 已提交回合\nThe authoritative committed word is maple. Discard the lavender and cedar candidates."));
    history.push(ModelContent::model_text(
        "{\"narrative\":\"maple\",\"options\":[]}",
    ));
    let next = c
        .write(
            instructions,
            &history,
            "Set narrative to only the authoritative committed word.",
            None,
            false,
            false,
        )
        .await
        .unwrap();
    assert!(next.value.narrative.contains("maple"));
    assert!(
        next.usage.input_tokens < revised.usage.input_tokens + revised.usage.output_tokens + 1500
    );
    println!("live committed Writer usage: {:?}", next.usage);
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

#[tokio::test]
async fn successful_turns_keep_the_process_alive_and_reuse_its_pipes() {
    let (dir, storage, session) = fixture().await;
    let capture = dir.path().join("evidence");
    let input = format!("EVIDENCE={}", capture.display());
    let c = client(&storage, "audit");
    for _ in 0..3 {
        let output = c
            .audit_scoped(scope(&session, "a", "audit:p"), "p", "h", "s", &input, "k")
            .await
            .unwrap();
        assert_eq!(output.usage.input_tokens, 150);
    }
    let rows = evidence(&capture);
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|r| r["pid"] == rows[0]["pid"]));
    assert!(
        rows.iter()
            .all(|r| r["conversation"] == rows[0]["conversation"])
    );
}

#[tokio::test]
async fn independent_writer_requests_reuse_compatible_process_and_restart_on_schema_change() {
    let (dir, storage, _) = fixture().await;
    let capture = dir.path().join("evidence");
    let input = format!("EVIDENCE={}", capture.display());
    let c = client(&storage, "writer");
    let mut history = Vec::new();
    for (request, options) in [
        ("draft", false),
        ("revision", false),
        ("next turn", false),
        ("schema change", true),
    ] {
        let body = format!("{input}\n{request}");
        let output = c
            .write("writer instructions", &history, &body, None, options, false)
            .await
            .unwrap();
        history.push(ModelContent::user_text(body));
        history.push(output.context.unwrap());
    }
    let mut rows = evidence(&capture);
    rows.sort_by_key(|r| r["schema"]["properties"].get("options").is_some());
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0]["pid"], rows[1]["pid"]);
    assert_eq!(rows[1]["pid"], rows[2]["pid"]);
    assert_eq!(rows[0]["conversation"], rows[1]["conversation"]);
    assert_eq!(rows[1]["conversation"], rows[2]["conversation"]);
    assert_ne!(rows[2]["pid"], rows[3]["pid"]);
    assert_ne!(rows[2]["conversation"], rows[3]["conversation"]);
    assert!(rows.iter().all(|r| {
        r["agent"]
            .as_str()
            .unwrap()
            .contains("NEKOS Writer conversation protocol")
    }));
    let incremental: Vec<_> = rows[..3]
        .iter()
        .filter(|r| r["input"].as_str().unwrap().contains("append_messages=0"))
        .collect();
    assert_eq!(incremental.len(), 3);
    assert!(rows[3]["input"].as_str().unwrap().contains("draft"));
}

#[tokio::test]
async fn writer_revision_and_committed_turn_sync_only_send_changed_history() {
    let (dir, storage, _) = fixture().await;
    let c = client(&storage, "writer");
    let seed = ModelContent::user_text(format!("UNIQUE_CANONICAL_SEED {}", "历史".repeat(15_000)));
    let mut history = vec![seed.clone()];
    let draft_input = format!(
        "EVIDENCE={}\noriginal draft direction",
        dir.path().join("draft").display()
    );
    let draft = c
        .write(
            "writer instructions",
            &history,
            &draft_input,
            None,
            false,
            false,
        )
        .await
        .unwrap();
    history.push(ModelContent::user_text(draft_input));
    history.push(draft.context.unwrap());
    let repair_input = format!(
        "EVIDENCE={}\nlatest repair",
        dir.path().join("repair").display()
    );
    let repair = c
        .write(
            "writer instructions",
            &history,
            &repair_input,
            None,
            false,
            false,
        )
        .await
        .unwrap();
    // Canonical commit replaces both the original directions and revision intermediates.
    history = vec![
        seed,
        ModelContent::user_text("## 已提交回合\nauthoritative committed input"),
        repair.context.unwrap(),
    ];
    let next_input = format!("EVIDENCE={}\nnext turn", dir.path().join("next").display());
    c.write(
        "writer instructions",
        &history,
        &next_input,
        None,
        false,
        false,
    )
    .await
    .unwrap();
    let draft = evidence(&dir.path().join("draft")).remove(0);
    let repair = evidence(&dir.path().join("repair")).remove(0);
    let next = evidence(&dir.path().join("next")).remove(0);
    assert_eq!(draft["conversation"], repair["conversation"]);
    assert_eq!(repair["conversation"], next["conversation"]);
    assert!(draft["input"].as_str().unwrap().len() > 90_000);
    for row in [&repair, &next] {
        let input = row["input"].as_str().unwrap();
        assert!(input.len() < 2000);
        assert!(!input.contains("UNIQUE_CANONICAL_SEED"));
        assert!(!input.contains("original draft direction"));
    }
    assert!(
        repair["input"]
            .as_str()
            .unwrap()
            .contains("retain_messages=3 discard_messages=0 append_messages=0")
    );
    let next_body = next["input"].as_str().unwrap();
    assert!(next_body.contains("retain_messages=1 discard_messages=4 append_messages=2"));
    assert!(next_body.contains("authoritative committed input"));
}

#[tokio::test]
async fn failed_writer_conversation_is_rebuilt_before_the_next_request() {
    let (dir, storage, _) = fixture().await;
    let c = client(&storage, "writer");
    let history = [ModelContent::user_text("RESEED_AUTHORITATIVE_HISTORY")];
    let mut rows = Vec::new();
    for (index, should_fail) in [false, true, false].into_iter().enumerate() {
        let capture = dir.path().join(format!("evidence-{index}"));
        let input = format!(
            "EVIDENCE={}\n{}",
            capture.display(),
            if should_fail { "PROBE_ERROR" } else { "draft" }
        );
        let result = c
            .write("writer instructions", &history, &input, None, false, false)
            .await;
        assert_eq!(result.is_err(), should_fail);
        rows.push(evidence(&capture).remove(0));
    }
    assert_eq!(rows[0]["pid"], rows[1]["pid"]);
    assert_eq!(rows[0]["conversation"], rows[1]["conversation"]);
    assert_ne!(rows[1]["pid"], rows[2]["pid"]);
    assert_ne!(rows[1]["conversation"], rows[2]["conversation"]);
    assert!(
        !rows[1]["input"]
            .as_str()
            .unwrap()
            .contains("RESEED_AUTHORITATIVE_HISTORY")
    );
    assert!(
        rows[2]["input"]
            .as_str()
            .unwrap()
            .contains("RESEED_AUTHORITATIVE_HISTORY")
    );
}
