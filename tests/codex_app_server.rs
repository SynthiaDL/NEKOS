use nekos::{
    codex_app_server::CodexAppServerClient,
    role_client::{CorrectorClient, CorrectorScope},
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
            )
            .await
            .unwrap();
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(capture.join("request.json")).unwrap())
                .unwrap();
        let request = value.to_string();
        assert!(request.contains("recent-turn"));
        assert!(request.contains("independent speech window"));
        assert!(request.contains("only for voice_style"));
        assert!(request.contains("旧发言"));
    }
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
