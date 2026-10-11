use nekos::{
    codex_app_server::CodexAppServerClient,
    llm::ModelContent,
    role_client::{CorrectorClient, CorrectorScope},
    runtime_types::{GenerationAttempt, PendingTurn, TurnDraft, Usage},
    storage::Storage,
};

fn scope(session: &str, attempt: &str, lane: &str, fingerprint: &str) -> CorrectorScope {
    CorrectorScope {
        session_id: session.into(),
        attempt_id: attempt.into(),
        request_id: attempt.into(),
        lane: lane.into(),
        parent_turn_id: None,
        context_revision: 0,
        config_fingerprint: fingerprint.into(),
        full_context: false,
        authoritative_turn_ids: Vec::new(),
        base_instructions: "base".into(),
        developer_instructions: lane.into(),
    }
}

#[tokio::test]
async fn voice_window_exception_survives_cold_and_resumed_audits() {
    let temp = tempfile::tempdir().unwrap();
    let storage = Storage::open(temp.path().join("db.sqlite")).await.unwrap();
    let session = storage
        .create_session("2026-01-01T00:00:00Z", "", "player")
        .await
        .unwrap();
    let client = CodexAppServerClient::new(
        storage,
        env!("CARGO_BIN_EXE_fake_codex").into(),
        "gpt-6.1-sol".into(),
        "medium".into(),
    )
    .unwrap();
    let mut sc = scope(&session.id, "voice", "audit:stable_character", "voice");
    sc.authoritative_turn_ids = vec!["recent-turn".into()];
    sc.developer_instructions = nekos::voice_monitor::INSTRUCTIONS.into();
    let shared = format!(
        "## 当前时间\nnow{}{{\"history\":[{{\"turn\":1,\"utterance\":1,\"text\":\"旧发言\"}}],\"candidate\":\"现在\"}}",
        nekos::voice_monitor::INPUT_MARKER
    );
    for index in 0..2 {
        let capture = temp.path().join(format!("evidence-{index}"));
        client
            .audit_scoped(
                sc.clone(),
                "prefix",
                "history",
                &shared,
                &format!("EVIDENCE={}", capture.display()),
                "k",
            )
            .await
            .unwrap();
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(capture.join("request.json")).unwrap())
                .unwrap();
        let request = value["turn"].to_string();
        assert!(request.contains("recent-turn"));
        assert!(request.contains("independent speech window"));
        assert!(request.contains("only for voice_style"));
        assert!(request.contains("旧发言"));
    }
}

#[tokio::test]
async fn rolling_cost_metrics_survive_reload_and_ignore_cache_eviction() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let storage = Storage::open(&path).await.unwrap();
    let session = storage
        .create_session("2026-01-01T00:00:00Z", "", "player")
        .await
        .unwrap();
    let thread = storage
        .replace_corrector_thread(&session.id, "audit:test", "t", "f", true)
        .await
        .unwrap();
    let mut usage = Usage::ZERO;
    usage.input_tokens = 10_000;
    storage
        .update_corrector_usage(thread.id, &usage, true, 12_000)
        .await
        .unwrap();
    usage.input_tokens = 11_000;
    usage.cached_input_tokens = 0; // complete cache eviction is not 11K of new context
    storage
        .update_corrector_usage(thread.id, &usage, false, 13_000)
        .await
        .unwrap();
    let record = storage
        .active_corrector_thread(&session.id, "audit:test")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.ewma_growth_tokens, 1_000);
    usage.input_tokens = 19_000; // one unusually large repair, clipped to 3x growth
    storage
        .update_corrector_usage(thread.id, &usage, false, 14_000)
        .await
        .unwrap();
    let reopened = Storage::open(&path).await.unwrap();
    let record = reopened
        .active_corrector_thread(&session.id, "audit:test")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.ewma_growth_tokens, 1_500);
    assert_eq!(record.usage_calls, 3);
    assert_eq!(record.seed_input_chars, 12_000);
    assert_eq!(record.cold_seed_tokens, 10_000);
    let fresh = reopened
        .replace_corrector_thread(&session.id, "audit:test", "next", "f", true)
        .await
        .unwrap();
    assert_eq!(fresh.usage_calls, 0);
    assert_eq!(fresh.seed_input_chars, 0);
}

#[tokio::test]
async fn resumes_lane_uses_cache_and_isolates_other_lanes() {
    let temp = tempfile::tempdir().unwrap();
    let storage = Storage::open(temp.path().join("db.sqlite")).await.unwrap();
    let session = storage
        .create_session("2026-01-01T00:00:00Z", "canon", "player")
        .await
        .unwrap();
    let client = CodexAppServerClient::new(
        storage.clone(),
        env!("CARGO_BIN_EXE_fake_codex").into(),
        "gpt-5.6-sol".into(),
        "medium".into(),
    )
    .unwrap();
    let first = client
        .audit_scoped(
            scope(&session.id, "a1", "audit:one", "f"),
            "p",
            "h",
            "s",
            "q",
            "k",
        )
        .await
        .unwrap();
    assert_eq!(first.usage.cached_input_tokens, 0);
    storage
        .fail_attempt("a1", "synthetic failure")
        .await
        .unwrap();
    let second = client
        .audit_scoped(
            scope(&session.id, "a2", "audit:one", "f"),
            "p",
            "h",
            "s",
            "q",
            "k",
        )
        .await
        .unwrap();
    assert_eq!(
        first.context.as_ref().unwrap().thread_id,
        second.context.as_ref().unwrap().thread_id
    );
    assert!(second.usage.cached_input_tokens > 0);
    assert_eq!(second.usage.cache_write_input_tokens, 20);
    assert_eq!(second.value.review, "injected");
    let other = client
        .audit_scoped(
            scope(&session.id, "a2", "audit:two", "f"),
            "p",
            "h",
            "s",
            "q",
            "k",
        )
        .await
        .unwrap();
    assert_ne!(
        second.context.unwrap().thread_id,
        other.context.unwrap().thread_id
    );
}

#[tokio::test]
async fn fingerprint_change_cold_starts_without_fork() {
    let temp = tempfile::tempdir().unwrap();
    let storage = Storage::open(temp.path().join("db.sqlite")).await.unwrap();
    let session = storage
        .create_session("2026-01-01T00:00:00Z", "canon", "player")
        .await
        .unwrap();
    let client = CodexAppServerClient::new(
        storage,
        env!("CARGO_BIN_EXE_fake_codex").into(),
        "gpt-5.6-sol".into(),
        "medium".into(),
    )
    .unwrap();
    let first = client
        .audit_scoped(
            scope(&session.id, "a1", "audit:one", "old"),
            "p",
            "h",
            "s",
            "q",
            "k",
        )
        .await
        .unwrap();
    let second = client
        .audit_scoped(
            scope(&session.id, "a1", "audit:one", "new"),
            "p",
            "h",
            "s",
            "q",
            "k",
        )
        .await
        .unwrap();
    assert_ne!(
        first.context.unwrap().thread_id,
        second.context.unwrap().thread_id
    );
}

#[tokio::test]
async fn a_new_session_never_reuses_the_parent_sessions_thread() {
    let temp = tempfile::tempdir().unwrap();
    let storage = Storage::open(temp.path().join("db.sqlite")).await.unwrap();
    let parent = storage
        .create_session("2026-01-01T00:00:00Z", "canon", "player")
        .await
        .unwrap();
    let branch = storage
        .create_session("2026-01-01T00:00:00Z", "canon", "player")
        .await
        .unwrap();
    let client = CodexAppServerClient::new(
        storage,
        env!("CARGO_BIN_EXE_fake_codex").into(),
        "gpt-5.6-sol".into(),
        "medium".into(),
    )
    .unwrap();
    let parent_output = client
        .audit_scoped(
            scope(&parent.id, "a", "audit:one", "same"),
            "p",
            "h",
            "s",
            "q",
            "k",
        )
        .await
        .unwrap();
    let branch_output = client
        .audit_scoped(
            scope(&branch.id, "a", "audit:one", "same"),
            "p",
            "h",
            "s",
            "q",
            "k",
        )
        .await
        .unwrap();
    assert_ne!(
        parent_output.context.unwrap().thread_id,
        branch_output.context.unwrap().thread_id
    );
}

#[tokio::test]
async fn eof_restarts_and_invalidates_the_ambiguous_attempt() {
    let temp = tempfile::tempdir().unwrap();
    let storage = Storage::open(temp.path().join("db.sqlite")).await.unwrap();
    let session = storage
        .create_session("2026-01-01T00:00:00Z", "canon", "player")
        .await
        .unwrap();
    let client = CodexAppServerClient::new(
        storage.clone(),
        env!("CARGO_BIN_EXE_fake_codex").into(),
        "gpt-5.6-sol".into(),
        "medium".into(),
    )
    .unwrap();
    let failed = client
        .audit_scoped(
            scope(&session.id, "failed", "audit:one", "f"),
            "p",
            "h",
            "s",
            "FAKE_EOF",
            "k",
        )
        .await;
    assert!(failed.is_err());
    storage.fail_attempt("failed", "eof").await.unwrap();
    let recovered = client
        .audit_scoped(
            scope(&session.id, "retry", "audit:one", "f"),
            "p",
            "h",
            "s",
            "q",
            "k",
        )
        .await
        .unwrap();
    assert_eq!(recovered.value.review, "injected");
}

#[tokio::test]
async fn player_and_canon_changes_advance_context_revision() {
    let temp = tempfile::tempdir().unwrap();
    let storage = Storage::open(temp.path().join("db.sqlite")).await.unwrap();
    let session = storage
        .create_session("2026-01-01T00:00:00Z", "canon", "player")
        .await
        .unwrap();
    assert_eq!(session.context_revision, 0);
    storage
        .set_character_canon(&session.id, "new canon")
        .await
        .unwrap();
    assert_eq!(
        storage
            .get_session(&session.id)
            .await
            .unwrap()
            .context_revision,
        1
    );
    storage
        .set_player_character(&session.id, "new player")
        .await
        .unwrap();
    assert_eq!(
        storage
            .get_session(&session.id)
            .await
            .unwrap()
            .context_revision,
        2
    );
    storage
        .set_player_character(&session.id, "new player")
        .await
        .unwrap();
    assert_eq!(
        storage
            .get_session(&session.id)
            .await
            .unwrap()
            .context_revision,
        2
    );
}

#[tokio::test]
async fn committed_attempt_syncs_a_canonical_marker() {
    let temp = tempfile::tempdir().unwrap();
    let storage = Storage::open(temp.path().join("db.sqlite")).await.unwrap();
    let session = storage
        .create_session("2026-01-01T00:00:00Z", "canon", "player")
        .await
        .unwrap();
    storage
        .start_attempt(GenerationAttempt {
            id: "commit-attempt".into(),
            session_id: session.id.clone(),
            request_id: "request".into(),
            parent_turn_id: None,
            status: "running".into(),
            error: None,
        })
        .await
        .unwrap();
    let client = CodexAppServerClient::new(
        storage.clone(),
        env!("CARGO_BIN_EXE_fake_codex").into(),
        "gpt-5.6-sol".into(),
        "medium".into(),
    )
    .unwrap();
    client
        .audit_scoped(
            scope(&session.id, "commit-attempt", "audit:one", "f"),
            "p",
            "h",
            "s",
            "q",
            "k",
        )
        .await
        .unwrap();
    storage
        .commit_turn(PendingTurn {
            world_snapshot: None,
            turn_id: "turn-final".into(),
            request_id: "request".into(),
            session_id: session.id.clone(),
            parent_turn_id: None,
            turn_sequence: 1,
            user_input: "final user".into(),
            end_time: "2026-01-01T00:01:00Z".into(),
            result: TurnDraft {
                elapsed_minutes: 1,
                narrative: "final narrative".into(),
                options: Vec::new(),
            },
            usage: vec![Usage::ZERO],
            attempt_id: "commit-attempt".into(),
            writer_model: "fake".into(),
            writer_response: ModelContent::model_text("final narrative"),
            context_revision: 0,
        })
        .await
        .unwrap();
    client
        .sync_committed_attempt("commit-attempt")
        .await
        .unwrap();
    let record = storage
        .active_corrector_thread(&session.id, "audit:one")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.state, "clean");
    assert_eq!(record.last_synced_turn_id.as_deref(), Some("turn-final"));
    let marker = storage.canonical_turn_marker("turn-final").await.unwrap();
    assert!(marker.contains("audit reviews for this turn are revision-process records only"));
    assert!(marker.contains("issues resolved in FINAL must not be treated as defects"));
    assert!(!marker.contains("DIRECTOR_DECISIONS"));
}

#[tokio::test]
#[ignore = "uses the installed Codex login or CODEX_ACCESS_TOKEN"]
async fn live_codex_two_turn_cache_invalidation_and_cold_session() {
    let temp = tempfile::tempdir().unwrap();
    let storage = Storage::open(temp.path().join("db.sqlite")).await.unwrap();
    let session = storage
        .create_session("2026-01-01T00:00:00Z", "canon", "player")
        .await
        .unwrap();
    let client = CodexAppServerClient::new(
        storage.clone(),
        std::env::var("NEKOS_CODEX_BIN").unwrap_or_else(|_| "codex".into()),
        std::env::var("NEKOS_CORRECTOR_MODEL").unwrap_or_else(|_| "gpt-5.6-sol".into()),
        "medium".into(),
    )
    .unwrap();
    let first = client
        .audit_scoped(
            scope(&session.id, "live-1", "audit:live", "same"),
            "canon",
            "history",
            "## 当前时间\nnow\n\n## Writer 候选\ntext",
            "Check it.",
            "unused",
        )
        .await
        .unwrap();
    storage
        .fail_attempt("live-1", "exercise tombstone")
        .await
        .unwrap();
    let second = client
        .audit_scoped(
            scope(&session.id, "live-2", "audit:live", "same"),
            "canon",
            "history",
            "## 当前时间\nnow\n\n## Writer 候选\ntext",
            "Check it.",
            "unused",
        )
        .await
        .unwrap();
    let first_thread = first.context.as_ref().unwrap().thread_id.clone();
    let second_thread = second.context.as_ref().unwrap().thread_id.clone();
    assert_eq!(first_thread, second_thread);
    assert!(second.usage.cached_input_tokens > 0);

    storage
        .set_player_character(&session.id, "changed")
        .await
        .unwrap();
    let revision = storage
        .get_session(&session.id)
        .await
        .unwrap()
        .context_revision;
    let mut changed = scope(&session.id, "live-3", "audit:live", "changed");
    changed.context_revision = revision;
    let cold = client
        .audit_scoped(
            changed,
            "canon",
            "history",
            "## 当前时间\nnow",
            "Check it.",
            "unused",
        )
        .await
        .unwrap();
    assert_ne!(second_thread, cold.context.unwrap().thread_id);
}
