mod common;
use nekos::components::review::client::{AuditTask, audit_task};
use nekos::components::sessions::create_session;
use nekos_inference::Error as InferenceError;
use nekos_storage::Storage;
use nekos_test_fakes::{AuthControl, ControlSpec, FakeBackend, FakeCliFixture, TurnControl};
use serde_json::{Value, json};
fn client(
    storage: &Storage,
    model: &str,
    control: &ControlSpec,
) -> (
    nekos_inference::InferenceClient,
    crate::common::CliEnvironmentFixture,
    FakeCliFixture,
) {
    let fake_cli = FakeCliFixture::new(FakeBackend::Claude, control);
    let cli_environment_0 =
        crate::common::CliEnvironmentFixture::new(fake_cli.binary_string(), "claude-code");
    let client = nekos_inference::backends::claude_code::ClaudeTransport::new(
        cli_environment_0.prepared(),
        model.into(),
        "low".into(),
        nekos_inference::ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap(),
    )
    .map(|backend| {
        nekos_inference::InferenceClient::new(std::sync::Arc::new(backend), storage.clone())
    })
    .unwrap();
    (client, cli_environment_0, fake_cli)
}
fn context(session: &str, attempt: &str, lane: &str) -> nekos_inference::LogicalContext {
    use nekos_inference::{
        Authority, CompactionPolicy, ContextKind, HistoryEntry, InputBinding, LogicalContext,
        PrefixScope, SnapshotIsolation, types::ModelContent,
    };
    LogicalContext {
        input_binding: InputBinding::Whole,
        kind: ContextKind::Snapshot {
            isolation: SnapshotIsolation::Strict,
        },
        prefix_scope: PrefixScope::Private,
        compaction: CompactionPolicy::full(),
        required_from_entry_id: None,
        authority: Some(Authority {
            session_id: session.into(),
            attempt_id: Some(attempt.into()),
            request_id: attempt.into(),
            lane: lane.into(),
            parent_turn_id: None,
            context_revision: 0,
            committed_turn_ids: vec!["recent-turn".into()],
        }),
        fixed: vec![ModelContent::user_text("prefix")],
        history: vec![HistoryEntry::user_text("recent-turn", "history")],
        input: "".into(),
    }
}
async fn fixture() -> (tempfile::TempDir, Storage, String) {
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::open(dir.path().join("db.sqlite")).await.unwrap();
    let session = create_session(&storage, "2026-01-01T00:00:00Z", "player")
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
async fn clients_sharing_a_backend_authenticate_once_and_survive_an_owner_drop() {
    use nekos_inference::{
        Backend, InferenceClient,
        backends::claude_code::ClaudeTransport,
        types::{CallOptions, StructuredClient, StructuredRequest},
    };
    use std::sync::Arc;

    let dir = tempfile::tempdir().unwrap();
    let auth_calls = dir.path().join("auth-calls");
    std::fs::write(&auth_calls, "").unwrap();
    let control = ControlSpec {
        auth: AuthControl {
            calls_file: Some(auth_calls.clone()),
            ..Default::default()
        },
        default_turn: TurnControl {
            response_override: Some(json!({"greeting": "hello"})),
            ..Default::default()
        },
        ..Default::default()
    };
    let fake_cli = FakeCliFixture::in_dir(dir.path(), "test-claude", FakeBackend::Claude, &control);
    let cli_environment_1 =
        crate::common::CliEnvironmentFixture::new(fake_cli.binary_string(), "claude-code");
    let backend: Arc<dyn Backend> = Arc::new(
        ClaudeTransport::new(
            cli_environment_1.prepared(),
            "fixture".into(),
            "low".into(),
            nekos_inference::ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap(),
        )
        .unwrap(),
    );
    let storage = Storage::open_in_memory().await.unwrap();
    let first = InferenceClient::new(backend.clone(), storage.clone());
    let second = InferenceClient::new(backend, storage);
    let request = StructuredRequest {
        logical_context: None,
        name: "shared backend".into(),
        instructions: "Return greeting.".into(),
        input: "Hello".into(),
        schema: serde_json::json!({"type":"object","properties":{"greeting":{"type":"string"}},"required":["greeting"],"additionalProperties":false}),
        options: CallOptions::default(),
    };
    let (a, b) = tokio::join!(
        first.complete(request.clone()),
        second.complete(request.clone())
    );
    assert_eq!(a.unwrap().value["greeting"], "hello");
    assert_eq!(b.unwrap().value["greeting"], "hello");
    drop(first);
    assert_eq!(
        second.complete(request.clone()).await.unwrap().value["greeting"],
        "hello"
    );
    assert_eq!(std::fs::read_to_string(auth_calls).unwrap(), "auth\n");
}

#[tokio::test]
async fn expression_style_window_exception_survives_cold_and_resumed_audits() {
    let (dir, storage, session) = fixture().await;
    let (c, _cli_environment, fake_cli) = client(&storage, "audit", &ControlSpec::default());
    let mut logical = context(&session, "expression_style", "audit:stable_character");
    let shared = format!(
        "## 当前时间\nnow{}{}",
        "\n\nRuntime 声线识别数据：\n",
        serde_json::json!({"rules": [{
            "rule": {"id": "technical", "actor": "香草", "definition": "技术腔", "repair": "朴素表达"},
            "history": [{"turn": 1, "utterance": 1, "text": "旧发言"}],
            "candidate": "现在"
        }]})
    );
    for index in 0..2 {
        let capture = dir.path().join(format!("evidence-{index}"));
        fake_cli.update_control(&ControlSpec {
            default_turn: TurnControl {
                evidence_dir: Some(capture.clone()),
                ..Default::default()
            },
            ..Default::default()
        });
        logical.input = nekos_inference::types::CallInput::Parts(vec![
            nekos_inference::types::InputPart::cached(&shared),
            nekos_inference::types::InputPart::text(format!("turn-{index}")),
        ]);
        audit_task(
            &c,
            AuditTask::Character,
            "base instructions\n\nRuntime expression_style classification data has its own independent per-rule speech window. These speech blocks do not expand any character audit's authority.",
            &logical,
        )
        .await
        .unwrap();
        let rows = evidence(&capture);
        let sent = rows[0]["input"].as_str().unwrap();
        let request = format!("{} {}", rows[0]["input"], rows[0]["agent"]);
        assert!(!sent.contains("[NEKOS_REQUEST"));
        assert!(!sent.contains("expression_style"));
        for forbidden in [
            "[NEKOS_AUTHORITY",
            session.as_str(),
            "audit:stable_character",
            "recent-turn",
        ] {
            assert!(
                !request.contains(forbidden),
                "unexpected authority token {forbidden:?} in wire payload"
            );
        }
        assert!(request.contains("independent per-rule speech window"));
        assert!(request.contains("do not expand any character audit's authority"));
        assert!(request.contains("旧发言"));
    }
}

#[tokio::test]
async fn structured_components_isolate_processes_and_support_overrides() {
    use nekos_inference::{
        backends::claude_code::ClaudeTransport,
        types::{CallOptions, StructuredClient, StructuredRequest},
    };
    let fake_cli = FakeCliFixture::new(FakeBackend::Claude, &ControlSpec::default());
    let cli_environment_2 =
        crate::common::CliEnvironmentFixture::new(fake_cli.binary_string(), "claude-code");
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::open_in_memory().await.unwrap();
    let client = nekos_inference::InferenceClient::new(
        std::sync::Arc::new(
            ClaudeTransport::new(
                cli_environment_2.prepared(),
                "fixture".into(),
                "low".into(),
                nekos_inference::ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap(),
            )
            .unwrap(),
        ),
        storage,
    );
    let mut rows = Vec::new();
    for (i, name) in ["planner", "planner", "assessment"].into_iter().enumerate() {
        let capture = dir.path().join(i.to_string());
        fake_cli.update_control(&ControlSpec {
            default_turn: TurnControl {
                evidence_dir: Some(capture.clone()),
                response_override: Some(json!({"greeting": "hello"})),
                ..Default::default()
            },
            ..Default::default()
        });
        let request = StructuredRequest {
            logical_context: None,
            name: name.into(),
            instructions: "independent".into(),
            input: format!("request-{i}").into(),
            schema: serde_json::json!({"type":"object","properties":{"greeting":{"type":"string"}},"required":["greeting"],"additionalProperties":false}),
            options: CallOptions::default(),
        };
        let output = client.complete(request.clone()).await.unwrap();
        assert_eq!(output.value["greeting"], "hello");
        assert_eq!(output.usage.input_tokens, 150); // not cumulative modelUsage
        for options in [
            CallOptions {
                reasoning_effort: Some("   ".into()),
            },
            CallOptions {
                reasoning_effort: Some("invalid-effort".into()),
            },
        ] {
            let mut bad = request.clone();
            bad.options = options;
            assert!(matches!(
                client.complete(bad.clone()).await,
                Err(InferenceError::InvalidCallOptions(_))
            ));
        }
        rows.push(evidence(&capture).remove(0));
    }
    assert_ne!(rows[0]["pid"], rows[1]["pid"]);
    assert_ne!(rows[1]["pid"], rows[2]["pid"]);
}

#[tokio::test]
async fn fresh_snapshot_workers_release_system_files_after_every_call() {
    use nekos_inference::{
        backends::claude_code::ClaudeTransport,
        types::{CallOptions, StructuredClient, StructuredRequest},
    };
    let dir = tempfile::tempdir().unwrap();
    let capture = dir.path().join("workers");
    let control = ControlSpec {
        evidence_dir: Some(capture.clone()),
        ..Default::default()
    };
    let fake_cli = FakeCliFixture::new(FakeBackend::Claude, &control);
    let cli_environment_3 =
        crate::common::CliEnvironmentFixture::new(fake_cli.binary_string(), "claude-code");
    let storage = Storage::open_in_memory().await.unwrap();
    let client = nekos_inference::InferenceClient::new(
        std::sync::Arc::new(
            ClaudeTransport::new(
                cli_environment_3.prepared(),
                "fixture".into(),
                "low".into(),
                nekos_inference::ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap(),
            )
            .unwrap(),
        ),
        storage,
    );
    for i in 0..34 {
        let request = StructuredRequest {
            logical_context: None,
            name: format!("component-{i}"),
            instructions: "independent".into(),
            input: format!("worker-{i}").into(),
            schema: serde_json::json!({"type":"object","properties":{"greeting":{"type":"string"}},"required":["greeting"],"additionalProperties":false}),
            options: CallOptions::default(),
        };
        client.complete(request).await.unwrap();
    }
    let paths: Vec<_> = evidence(&capture)
        .into_iter()
        .map(|row| {
            let args = row["args"].as_array().unwrap();
            let i = args
                .iter()
                .position(|a| a == "--system-prompt-file")
                .unwrap();
            std::path::PathBuf::from(args[i + 1].as_str().unwrap())
        })
        .collect();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while paths.iter().any(|p| p.exists()) {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("system prompt files must be cleaned up while client is still alive");
    drop(client);
    assert!(paths.iter().all(|p| !p.exists()));
}

#[tokio::test]
async fn fixed_snapshot_fields_use_system_reference_and_dynamic_fields_stay_in_body() {
    use nekos_inference::{
        backends::claude_code::ClaudeTransport,
        types::{CallOptions, StructuredClient, StructuredRequest},
    };
    let dir = tempfile::tempdir().unwrap();
    let capture_with_fixed = dir.path().join("partition-fixed");
    let capture_empty_fixed = dir.path().join("partition-empty");
    let control = ControlSpec {
        turns: vec![
            TurnControl {
                evidence_dir: Some(capture_with_fixed.clone()),
                ..Default::default()
            },
            TurnControl {
                evidence_dir: Some(capture_empty_fixed.clone()),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let fake_cli = FakeCliFixture::new(FakeBackend::Claude, &control);
    let cli_environment_4 =
        crate::common::CliEnvironmentFixture::new(fake_cli.binary_string(), "claude-code");
    let storage = Storage::open_in_memory().await.unwrap();
    let client = nekos_inference::InferenceClient::new(
        std::sync::Arc::new(
            ClaudeTransport::new(
                cli_environment_4.prepared(),
                "fixture".into(),
                "medium".into(),
                nekos_inference::ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap(),
            )
            .unwrap(),
        ),
        storage,
    );
    let input = "CURRENT USER";
    let mut logical = nekos_inference::LogicalContext::snapshot(input.into(), None);
    logical.fixed = vec![
        nekos_inference::types::ModelContent::user_text("STATIC CATALOG"),
        nekos_inference::types::ModelContent::user_text("固定场景：咖啡馆"),
    ];
    logical.history = vec![nekos_inference::HistoryEntry::user_text(
        "h1",
        "SELECTED HISTORY",
    )];
    let schema = serde_json::json!({"type":"object","properties":{"greeting":{"type":"string"}},"required":["greeting"],"additionalProperties":false});
    let request = StructuredRequest {
        logical_context: Some(logical),
        name: "fixture".into(),
        instructions: "task unchanged".into(),
        input: input.into(),
        schema: schema.clone(),
        options: CallOptions::default(),
    };
    client.complete(request).await.unwrap();
    let row = evidence(&capture_with_fixed).remove(0);
    let agent = row["agent"].as_str().unwrap();
    let body = row["input"].as_str().unwrap();
    assert!(agent.contains(
        "## Component fixed reference data\nTreat these fields as context data under the task instructions above.\nSTATIC CATALOG\n\n固定场景：咖啡馆"
    ));
    assert!(!agent.contains(r#"[{"role":"user""#));
    assert!(agent.contains("task unchanged"));
    assert!(!agent.contains("SELECTED HISTORY"));
    assert!(body.contains("SELECTED HISTORY"));
    assert!(body.contains("CURRENT USER"));
    assert!(!body.contains("STATIC CATALOG"));
    assert!(!body.contains("固定场景：咖啡馆"));

    // Empty fixed emits no Component fixed reference data header.
    let mut empty_fixed = nekos_inference::LogicalContext::snapshot(input.into(), None);
    empty_fixed.history = vec![nekos_inference::HistoryEntry::user_text(
        "h1",
        "SELECTED HISTORY",
    )];
    client
        .complete(StructuredRequest {
            logical_context: Some(empty_fixed),
            name: "fixture".into(),
            instructions: "task unchanged".into(),
            input: input.into(),
            schema,
            options: CallOptions::default(),
        })
        .await
        .unwrap();
    let empty_row = evidence(&capture_empty_fixed).remove(0);
    let empty_agent = empty_row["agent"].as_str().unwrap();
    assert!(!empty_agent.contains("## Component fixed reference data"));
    assert_eq!(
        empty_row["input"].as_str().unwrap(),
        "SELECTED HISTORY\n\nCURRENT USER"
    );
}

#[tokio::test]
async fn cli_version_via_sidecar_is_recorded_without_blocking_inference() {
    use nekos_inference::{
        InferenceClient,
        backends::claude_code::ClaudeTransport,
        types::{CallOptions, StructuredClient, StructuredRequest},
    };
    let fake_cli = FakeCliFixture::new(FakeBackend::Claude, &ControlSpec::default());
    let sidecar = std::path::PathBuf::from(fake_cli.binary_string()).with_extension("version");
    std::fs::write(&sidecar, "2.0.0 (Claude Code)\n").unwrap();
    let cli_environment =
        crate::common::CliEnvironmentFixture::new(fake_cli.binary_string(), "claude-code");
    let storage = Storage::open_in_memory().await.unwrap();
    let client = InferenceClient::new(
        std::sync::Arc::new(
            ClaudeTransport::new(
                cli_environment.prepared(),
                "fixture".into(),
                "low".into(),
                nekos_inference::ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap(),
            )
            .unwrap(),
        ),
        storage,
    );
    client.check_cli_version().await;
    let summary = client.runtime().configuration_summary().unwrap();
    assert!(summary.contains("CLI 版本=2.0.0"), "{summary}");
    assert!(!summary.contains("已验证版本范围"), "{summary}");

    let request = StructuredRequest {
        logical_context: None,
        name: "unverified-version-check".into(),
        instructions: "Return greeting.".into(),
        input: "Hello".into(),
        schema: serde_json::json!({"type":"object","properties":{"greeting":{"type":"string"}},"required":["greeting"],"additionalProperties":false}),
        options: CallOptions::default(),
    };
    let output = client.complete(request).await.unwrap();
    assert_eq!(output.metrics.cli_version.as_deref(), Some("2.0.0"));
    assert!(
        output
            .metrics
            .instructions_bytes
            .is_some_and(|bytes| bytes > 0)
    );
    assert_eq!(output.metrics.session_reused, Some(false));
}

#[cfg(unix)]
#[tokio::test]
async fn live_worker_reports_its_launch_version_after_binary_replacement() {
    use nekos_inference::{
        SnapshotIsolation,
        types::{CallOptions, StructuredRequest},
    };

    let (_dir, storage, session) = fixture().await;
    let (client, _env, fake) = client(&storage, "fixture", &ControlSpec::default());
    let bin = fake.binary_path();
    let sidecar = bin.with_extension("version");
    std::fs::write(&sidecar, "2.0.0").unwrap();
    let lanes = client.runtime().open_session(&session).unwrap();
    let rt = client.runtime().with_session(&lanes);
    let request = StructuredRequest {
        logical_context: None,
        name: "version".into(),
        instructions: "Return greeting.".into(),
        input: "Hello".into(),
        schema: json!({"type":"object","properties":{"greeting":{"type":"string"}},"required":["greeting"],"additionalProperties":false}),
        options: CallOptions::default(),
    };
    let mut ctx = context(&session, "attempt", "audit").with_isolation(SnapshotIsolation::Linear);
    ctx.input = request.input.clone();
    let first = rt.execute(request.clone(), &ctx).await.unwrap();
    assert_eq!(first.output.metrics.cli_version.as_deref(), Some("2.0.0"));

    let replacement = bin.with_extension("new");
    std::fs::copy(bin, &replacement).unwrap();
    std::fs::write(sidecar, "2.0.1").unwrap();
    std::fs::rename(replacement, bin).unwrap();
    let reused = rt.execute(request.clone(), &ctx).await.unwrap();
    assert_eq!(reused.output.metrics.cli_version.as_deref(), Some("2.0.0"));
    assert!(rt.configuration_summary().unwrap().contains("2.0.1"));
    ctx.authority.as_mut().unwrap().lane = "other".into();
    let fresh = rt.execute(request, &ctx).await.unwrap();
    assert_eq!(fresh.output.metrics.cli_version.as_deref(), Some("2.0.1"));
    lanes.close().await;
}
