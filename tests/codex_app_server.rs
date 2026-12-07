mod common;
use nekos::components::expression_tasks::client::recognize;
use nekos::components::sessions::create_session;
use nekos_storage::Storage;

#[cfg(unix)]
mod lifecycle {
    use nekos_inference::{
        InferenceClient,
        backends::codex_app_server::CodexTransport,
        types::{CallOptions, StructuredClient, StructuredRequest},
    };
    use nekos_test_fakes::{
        ControlSpec, FakeBackend, FakeCliFixture, InitControl, TurnControl, sidecar_path,
    };
    use serde_json::json;
    use std::{
        path::{Path, PathBuf},
        time::Duration,
    };

    async fn fixture(
        control: &ControlSpec,
    ) -> (
        FakeCliFixture,
        InferenceClient,
        crate::common::CliEnvironmentFixture,
    ) {
        let fake = FakeCliFixture::new(FakeBackend::Codex, control);
        let cli_environment_0 = crate::common::CliEnvironmentFixture::new(
            fake.binary_string(),
            FakeBackend::Codex.backend_name(),
        );
        let client = CodexTransport::new(
            cli_environment_0.prepared(),
            "fixture".into(),
            "low".into(),
            nekos_inference::ContextLimitPolicy::new(450_000, 0.8, 0.9).unwrap(),
        )
        .unwrap();
        let storage = nekos_storage::Storage::open_in_memory().await.unwrap();
        (
            fake,
            InferenceClient::new(std::sync::Arc::new(client), storage),
            cli_environment_0,
        )
    }

    fn request() -> StructuredRequest {
        StructuredRequest {
            logical_context: None,
            name: "initialization".into(),
            instructions: "test".into(),
            input: "test".into(),
            schema: json!({"type":"object","properties":{"greeting":{"type":"string"}},"required":["greeting"]}),
            options: CallOptions::default(),
        }
    }

    #[tokio::test]
    async fn missing_review_base_is_rebuilt_before_sending_the_candidate() {
        let fake = FakeCliFixture::new(FakeBackend::Codex, &ControlSpec::default());
        let env = crate::common::CliEnvironmentFixture::new(
            fake.binary_string(),
            FakeBackend::Codex.backend_name(),
        );
        let store = nekos_storage::Storage::open_in_memory().await.unwrap();
        let session = super::create_session(&store, "2026-01-01T00:00:00Z", "player")
            .await
            .unwrap();
        let rt = nekos_inference::Runtime::new(
            std::sync::Arc::new(
                CodexTransport::new(
                    env.prepared(),
                    "fixture".into(),
                    "low".into(),
                    nekos_inference::ContextLimitPolicy::new(450_000, 0.8, 0.9).unwrap(),
                )
                .unwrap(),
            ),
            store.clone(),
        );
        let ctx = super::context(&session.id, "audit", "audit")
            .with_prefix_scope(nekos_inference::PrefixScope::Shared("shared".into()));
        rt.execute(request(), &ctx).await.unwrap();
        let mut base = store
            .backend_conversations_for_session(&session.id)
            .await
            .unwrap()
            .pop()
            .unwrap();
        let key = base.key.clone();
        base.handle = Some("missing".into());
        store.save_backend_conversation(base).await.unwrap();
        let rebuilt = rt.execute(request(), &ctx).await.unwrap();
        assert_eq!(rebuilt.output.metrics.request_attempts, 2);
        assert_ne!(
            store
                .backend_conversation(&key)
                .await
                .unwrap()
                .unwrap()
                .handle
                .as_deref(),
            Some("missing")
        );
        assert_eq!(
            rt.execute(request(), &ctx)
                .await
                .unwrap()
                .output
                .metrics
                .request_attempts,
            1
        );
    }

    async fn wait_for_path(path: &Path, exists: bool) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while path.exists() != exists {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn late_start_reply_routes_early_events_and_drains_abandoned_turn() {
        for cancel in [false, true] {
            let evidence = tempfile::tempdir().unwrap();
            let gate = evidence.path().join("release");
            let started = evidence.path().join("started");
            let control = ControlSpec {
                evidence_dir: Some(evidence.path().to_owned()),
                default_turn: TurnControl {
                    start_reply_gate: Some(gate.clone()),
                    ready_file: Some(started.clone()),
                    response_override: Some(json!({"greeting":"hello"})),
                    ..Default::default()
                },
                ..Default::default()
            };
            let (_fake, client, _environment) = fixture(&control).await;
            let mut call = client.complete(request());
            tokio::select! {
                result = &mut call => panic!("unexpected early result: {result:?}"),
                () = wait_for_path(&started, true) => {}
            }
            if cancel {
                drop(call);
                let mut drained = Box::pin(client.runtime().wait_for_cleanup());
                assert!(futures::poll!(&mut drained).is_pending());
                std::fs::write(&gate, []).unwrap();
                tokio::time::timeout(Duration::from_secs(5), drained)
                    .await
                    .unwrap()
                    .unwrap();
                let interrupt: serde_json::Value = serde_json::from_slice(
                    &std::fs::read(evidence.path().join("interrupt.json")).unwrap(),
                )
                .unwrap();
                assert_eq!(interrupt, json!({"threadId":"thread-1","turnId":"turn-1"}));
            } else {
                std::fs::write(&gate, []).unwrap();
                let response = tokio::time::timeout(Duration::from_secs(5), call)
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(response.value["greeting"], "hello");
                assert_eq!(response.usage.total_tokens, 112);
            }
        }
    }

    #[tokio::test]
    async fn concurrent_first_calls_wait_for_the_complete_handshake() {
        let control = ControlSpec {
            init: InitControl {
                delay_ms: Some(100),
                ..Default::default()
            },
            default_turn: TurnControl {
                response_override: Some(json!({"greeting": "hello"})),
                ..Default::default()
            },
            ..Default::default()
        };
        let (_fake, client, _cli_environment) = fixture(&control).await;
        let request = request();
        let other = client.clone();
        let (first, second) = tokio::join!(
            client.complete(request.clone()),
            other.complete(request.clone())
        );
        assert_eq!(first.unwrap().value["greeting"], "hello");
        assert_eq!(second.unwrap().value["greeting"], "hello");
    }

    #[tokio::test]
    async fn failed_initialization_is_discarded_before_the_next_call() {
        let control = ControlSpec {
            init: InitControl {
                fail_first: true,
                ..Default::default()
            },
            default_turn: TurnControl {
                response_override: Some(json!({"greeting": "hello"})),
                ..Default::default()
            },
            ..Default::default()
        };
        let (_fake, client, _cli_environment) = fixture(&control).await;
        let request = request();
        assert!(
            client
                .complete(request.clone())
                .await
                .unwrap_err()
                .to_string()
                .contains("injected initialization failure")
        );
        assert_eq!(
            client.complete(request.clone()).await.unwrap().value["greeting"],
            "hello"
        );
    }

    #[tokio::test]
    async fn cancelled_initialization_leaves_no_partially_initialized_peer() {
        let control = ControlSpec {
            init: InitControl {
                hang_first: true,
                ..Default::default()
            },
            default_turn: TurnControl {
                response_override: Some(json!({"greeting": "hello"})),
                ..Default::default()
            },
            ..Default::default()
        };
        let (fake, client, _cli_environment) = fixture(&control).await;
        let request = request();
        let mut call = client.complete(request.clone());
        let marker = sidecar_path(fake.binary_path(), "initialized-once");
        tokio::select! {
            result = &mut call => panic!("initialization should remain pending: {result:?}"),
            () = wait_for_path(&marker, true) => {},
        }
        drop(call);
        assert_eq!(
            client.complete(request.clone()).await.unwrap().value["greeting"],
            "hello"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn releasing_the_last_client_reaps_its_child_without_ending_the_runtime() {
        let pid_dir = tempfile::tempdir().unwrap();
        let pid_path = pid_dir.path().join("peer.pid");
        let control = ControlSpec {
            init: InitControl {
                pid_file: Some(pid_path.clone()),
                ..Default::default()
            },
            ..Default::default()
        };
        let (_fake, client, _cli_environment) = fixture(&control).await;
        client.complete(request()).await.unwrap();
        let pid = std::fs::read_to_string(&pid_path).unwrap();
        let process = PathBuf::from(format!("/proc/{pid}"));
        assert!(process.exists());
        let other = client.clone();
        drop(client);
        assert!(process.exists());
        other.complete(request()).await.unwrap();
        assert_eq!(std::fs::read_to_string(&pid_path).unwrap(), pid);
        drop(other);
        wait_for_path(&process, false).await;
    }
}

fn context(session: &str, attempt: &str, lane: &str) -> nekos_inference::LogicalContext {
    use nekos_inference::{
        Authority, CompactionPolicy, ContextKind, HistoryEntry, InputBinding, LogicalContext,
        PrefixScope, SnapshotIsolation, types::ModelContent,
    };
    LogicalContext {
        input_binding: InputBinding::Whole,
        kind: ContextKind::Snapshot {
            isolation: SnapshotIsolation::Linear,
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

#[tokio::test]
async fn expression_style_window_exception_survives_cold_and_resumed_audits() {
    use nekos_test_fakes::{ControlSpec, FakeBackend, FakeCliFixture, TurnControl};

    let temp = tempfile::tempdir().unwrap();
    let control = ControlSpec {
        turns: (0..2)
            .map(|index| TurnControl {
                evidence_dir: Some(temp.path().join(format!("evidence-{index}"))),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let fake = FakeCliFixture::new(FakeBackend::Codex, &control);
    let cli_environment_1 = crate::common::CliEnvironmentFixture::new(
        fake.binary_string(),
        FakeBackend::Codex.backend_name(),
    );
    let storage = Storage::open(temp.path().join("db.sqlite")).await.unwrap();
    let session = create_session(&storage, "2026-01-01T00:00:00Z", "player")
        .await
        .unwrap();
    let client = nekos_inference::backends::codex_app_server::CodexTransport::new(
        cli_environment_1.prepared(),
        "gpt-6.1-sol".into(),
        "medium".into(),
        nekos_inference::ContextLimitPolicy::new(450_000, 0.8, 0.9).unwrap(),
    )
    .map(|backend| nekos_inference::InferenceClient::new(std::sync::Arc::new(backend), storage))
    .unwrap();
    let mut logical = context(&session.id, "expression_style", "audit:stable_character");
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
        let capture = temp.path().join(format!("evidence-{index}"));
        logical.input = nekos_inference::types::CallInput::Parts(vec![
            nekos_inference::types::InputPart::cached(&shared),
            nekos_inference::types::InputPart::text("classify"),
        ]);
        recognize(
            &client,
            "base\n\nRuntime expression_style classification data has its own independent per-rule speech window. These speech blocks do not expand any character audit's authority.",
            logical.clone(),
        )
        .await
        .unwrap();
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(capture.join("request.json")).unwrap())
                .unwrap();
        let request = value.to_string();
        let turn_input = value["turn"]["input"][0]["text"].as_str().unwrap();
        if index == 0 {
            assert!(!turn_input.contains("[NEKOS_REQUEST"));
        } else {
            assert!(turn_input.contains(
                "[NEKOS_REQUEST rev=0 turns=1]\nKeep the cumulative committed history entries from earlier turns; ignore earlier request payloads and earlier replies in this thread.\n"
            ));
        }
        for forbidden in [
            "[NEKOS_AUTHORITY",
            session.id.as_str(),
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
async fn player_changes_advance_context_revision() {
    let temp = tempfile::tempdir().unwrap();
    let storage = Storage::open(temp.path().join("db.sqlite")).await.unwrap();
    let session = create_session(&storage, "2026-01-01T00:00:00Z", "player")
        .await
        .unwrap();
    assert_eq!(session.context_revision, 0);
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
        1
    );
}

#[tokio::test]
async fn snapshot_fixed_reference_uses_developer_instructions_and_rebuilds_on_change() {
    use nekos_inference::types::{
        CallOptions, ModelContent, StructuredClient, StructuredRequest,
    };
    use nekos_test_fakes::{ControlSpec, FakeBackend, FakeCliFixture, TurnControl};
    use serde_json::{Value, json};

    let temp = tempfile::tempdir().unwrap();
    let captures: Vec<_> = (0..4)
        .map(|index| temp.path().join(format!("fixed-{index}")))
        .collect();
    let control = ControlSpec {
        turns: captures
            .iter()
            .map(|capture| TurnControl {
                evidence_dir: Some(capture.clone()),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let fake = FakeCliFixture::new(FakeBackend::Codex, &control);
    let cli_env = crate::common::CliEnvironmentFixture::new(
        fake.binary_string(),
        FakeBackend::Codex.backend_name(),
    );
    let storage = Storage::open(temp.path().join("db.sqlite")).await.unwrap();
    let session = create_session(&storage, "2026-01-01T00:00:00Z", "player")
        .await
        .unwrap();
    let client = nekos_inference::backends::codex_app_server::CodexTransport::new(
        cli_env.prepared(),
        "gpt-6.1-sol".into(),
        "medium".into(),
        nekos_inference::ContextLimitPolicy::new(450_000, 0.8, 0.9).unwrap(),
    )
    .map(|backend| nekos_inference::InferenceClient::new(std::sync::Arc::new(backend), storage))
    .unwrap();
    let schema = json!({
        "type": "object",
        "properties": {"greeting": {"type": "string"}},
        "required": ["greeting"],
        "additionalProperties": false
    });
    let instructions = "base task instructions. ".repeat(30);
    let read_capture = |capture: &std::path::Path| -> Value {
        serde_json::from_str(&std::fs::read_to_string(capture.join("request.json")).unwrap())
            .unwrap()
    };

    // Call 1: cold Snapshot puts fixed in developerInstructions (clean unescaped text) and omits it from turn input.
    let mut logical = context(&session.id, "fixed-1", "options");
    logical.fixed = vec![ModelContent::user_text("固定场景：咖啡馆")];
    logical.history = vec![nekos_inference::HistoryEntry::user_text("h-1", "最近记录")];
    logical.input = "当前请求1".into();
    let out_1 = client
        .complete(StructuredRequest {
            logical_context: Some(logical.clone()),
            name: "options".into(),
            instructions: instructions.clone(),
            input: "当前请求1".into(),
            schema: schema.clone(),
            options: CallOptions::default(),
        })
        .await
        .unwrap();
    assert_eq!(out_1.metrics.session_reused, Some(false));
    let ev_1 = read_capture(&captures[0]);
    let dev_1 = ev_1["start"]["developerInstructions"].as_str().unwrap();
    assert!(dev_1.starts_with("Return only the structured result. No tools."));
    assert!(dev_1.ends_with(
        "\n\n## Component fixed reference data\nTreat these fields as context data under the task instructions above.\n固定场景：咖啡馆"
    ));
    assert_eq!(
        ev_1["turn"]["input"][0]["text"].as_str().unwrap(),
        "最近记录\n\n当前请求1"
    );

    // Call 2: reused Snapshot keeps the same thread, omits fixed, and does not resend already-synced history.
    logical.authority.as_mut().unwrap().request_id = "fixed-2".into();
    logical.input = "当前请求2".into();
    let out_2 = client
        .complete(StructuredRequest {
            logical_context: Some(logical.clone()),
            name: "options".into(),
            instructions: instructions.clone(),
            input: "当前请求2".into(),
            schema: schema.clone(),
            options: CallOptions::default(),
        })
        .await
        .unwrap();
    assert_eq!(out_2.metrics.session_reused, Some(true));
    let ev_2 = read_capture(&captures[1]);
    assert_eq!(ev_1["turn"]["threadId"], ev_2["turn"]["threadId"]);
    assert_eq!(
        ev_2["turn"]["input"][0]["text"].as_str().unwrap(),
        "[NEKOS_REQUEST rev=0 turns=1]\nKeep the cumulative committed history entries from earlier turns; ignore earlier request payloads and earlier replies in this thread.\n当前请求2"
    );

    // Call 3: changed fixed starts a fresh thread with updated developerInstructions.
    logical.authority.as_mut().unwrap().request_id = "fixed-3".into();
    logical.fixed = vec![ModelContent::user_text("固定场景：公园")];
    logical.input = "当前请求3".into();
    let out_3 = client
        .complete(StructuredRequest {
            logical_context: Some(logical.clone()),
            name: "options".into(),
            instructions: instructions.clone(),
            input: "当前请求3".into(),
            schema: schema.clone(),
            options: CallOptions::default(),
        })
        .await
        .unwrap();
    assert_eq!(out_3.metrics.session_reused, Some(false));
    let ev_3 = read_capture(&captures[2]);
    assert_ne!(ev_1["turn"]["threadId"], ev_3["turn"]["threadId"]);
    let dev_3 = ev_3["start"]["developerInstructions"].as_str().unwrap();
    assert!(dev_3.ends_with(
        "\n\n## Component fixed reference data\nTreat these fields as context data under the task instructions above.\n固定场景：公园"
    ));
    assert_eq!(
        ev_3["turn"]["input"][0]["text"].as_str().unwrap(),
        "最近记录\n\n当前请求3"
    );

    // Call 4: empty fixed emits no Component fixed reference data header.
    logical.authority.as_mut().unwrap().request_id = "fixed-4".into();
    logical.fixed.clear();
    logical.input = "当前请求4".into();
    let out_4 = client
        .complete(StructuredRequest {
            logical_context: Some(logical),
            name: "options".into(),
            instructions,
            input: "当前请求4".into(),
            schema,
            options: CallOptions::default(),
        })
        .await
        .unwrap();
    assert_eq!(out_4.metrics.session_reused, Some(false));
    let ev_4 = read_capture(&captures[3]);
    assert_ne!(ev_3["turn"]["threadId"], ev_4["turn"]["threadId"]);
    let dev_4 = ev_4["start"]["developerInstructions"].as_str().unwrap();
    assert!(dev_4.starts_with("Return only the structured result. No tools."));
    assert!(!dev_4.contains("## Component fixed reference data"));
    assert_eq!(
        ev_4["turn"]["input"][0]["text"].as_str().unwrap(),
        "最近记录\n\n当前请求4"
    );
}

#[tokio::test]
async fn ephemeral_base_keeps_fixed_in_shared_base_thread_not_developer_instructions() {
    use nekos_inference::types::{
        CallOptions, ModelContent, StructuredClient, StructuredRequest,
    };
    use nekos_test_fakes::{ControlSpec, FakeBackend, FakeCliFixture, TurnControl};
    use serde_json::{Value, json};

    let temp = tempfile::tempdir().unwrap();
    let base_capture = temp.path().join("base-sync");
    let leaf_capture = temp.path().join("leaf-fork");
    let control = ControlSpec {
        turns: vec![
            TurnControl {
                evidence_dir: Some(base_capture.clone()),
                ..Default::default()
            },
            TurnControl {
                evidence_dir: Some(leaf_capture.clone()),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let fake = FakeCliFixture::new(FakeBackend::Codex, &control);
    let cli_env = crate::common::CliEnvironmentFixture::new(
        fake.binary_string(),
        FakeBackend::Codex.backend_name(),
    );
    let storage = Storage::open(temp.path().join("db.sqlite")).await.unwrap();
    let session = create_session(&storage, "2026-01-01T00:00:00Z", "player")
        .await
        .unwrap();
    let client = nekos_inference::backends::codex_app_server::CodexTransport::new(
        cli_env.prepared(),
        "gpt-6.1-sol".into(),
        "medium".into(),
        nekos_inference::ContextLimitPolicy::new(450_000, 0.8, 0.9).unwrap(),
    )
    .map(|backend| nekos_inference::InferenceClient::new(std::sync::Arc::new(backend), storage))
    .unwrap();
    let mut logical = context(&session.id, "audit-1", "audit:char")
        .with_prefix_scope(nekos_inference::PrefixScope::Shared("review".into()));
    logical.fixed = vec![ModelContent::user_text("固定场景：咖啡馆")];
    logical.history = vec![nekos_inference::HistoryEntry::user_text("h-1", "最近记录")];
    logical.input = "候选评审".into();
    client
        .complete(StructuredRequest {
            logical_context: Some(logical),
            name: "audit".into(),
            instructions: "audit instructions".into(),
            input: "候选评审".into(),
            schema: json!({
                "type": "object",
                "properties": {"greeting": {"type": "string"}},
                "required": ["greeting"],
                "additionalProperties": false
            }),
            options: CallOptions::default(),
        })
        .await
        .unwrap();

    let base_ev: Value =
        serde_json::from_str(&std::fs::read_to_string(base_capture.join("request.json")).unwrap())
            .unwrap();
    let leaf_ev: Value =
        serde_json::from_str(&std::fs::read_to_string(leaf_capture.join("request.json")).unwrap())
            .unwrap();
    assert_eq!(
        base_ev["start"]["developerInstructions"].as_str().unwrap(),
        "Return only the structured result. No tools."
    );
    let base_input = base_ev["turn"]["input"][0]["text"].as_str().unwrap();
    assert!(base_input.contains("固定场景：咖啡馆"));
    assert!(base_input.contains("最近记录"));
    assert_ne!(base_ev["turn"]["threadId"], leaf_ev["turn"]["threadId"]);
    assert_eq!(
        leaf_ev["turn"]["input"][0]["text"].as_str().unwrap(),
        "候选评审"
    );
}

#[tokio::test]
async fn shared_base_sync_reloads_via_unsubscribe_and_retries_closing_while_linear_stays_direct() {
    use nekos_inference::types::{CallOptions, ModelContent, StructuredClient, StructuredRequest};
    use nekos_test_fakes::{ControlSpec, FakeBackend, FakeCliFixture, InitControl};
    use serde_json::{Value, json};

    let temp = tempfile::tempdir().unwrap();
    let lifecycle_log = temp.path().join("lifecycle.jsonl");
    let control = ControlSpec {
        init: InitControl {
            closing_resume_rejects: 2,
            lifecycle_log_file: Some(lifecycle_log.clone()),
            ..Default::default()
        },
        ..Default::default()
    };
    let fake = FakeCliFixture::new(FakeBackend::Codex, &control);
    let cli_env = crate::common::CliEnvironmentFixture::new(
        fake.binary_string(),
        FakeBackend::Codex.backend_name(),
    );
    let storage = Storage::open(temp.path().join("db.sqlite")).await.unwrap();
    let session = create_session(&storage, "2026-01-01T00:00:00Z", "player")
        .await
        .unwrap();
    let client = nekos_inference::backends::codex_app_server::CodexTransport::new(
        cli_env.prepared(),
        "gpt-6.2-sol".into(),
        "medium".into(),
        nekos_inference::ContextLimitPolicy::new(450_000, 0.8, 0.9).unwrap(),
    )
    .map(|backend| nekos_inference::InferenceClient::new(std::sync::Arc::new(backend), storage))
    .unwrap();

    let schema = json!({
        "type": "object",
        "properties": {"greeting": {"type": "string"}},
        "required": ["greeting"],
        "additionalProperties": false
    });
    let make_req = |logical: nekos_inference::LogicalContext, input: &str| StructuredRequest {
        logical_context: Some(logical),
        name: "audit".into(),
        instructions: "shared instructions".into(),
        input: input.into(),
        schema: schema.clone(),
        options: CallOptions::default(),
    };

    // 1. Shared base thread: Turn 1 creates base + forks; Turn 2 advances history ->
    //    must unsubscribe, wait for thread/closed, retry transient "is closing" resume, then fork.
    let mut shared_ctx = context(&session.id, "audit-1", "audit:char")
        .with_prefix_scope(nekos_inference::PrefixScope::Shared("review".into()));
    shared_ctx.fixed = vec![ModelContent::user_text("固定场景")];
    shared_ctx.history = vec![nekos_inference::HistoryEntry::user_text("t-1", "第一轮")];
    shared_ctx.input = "候选一".into();
    client.complete(make_req(shared_ctx.clone(), "候选一")).await.unwrap();

    shared_ctx.authority.as_mut().unwrap().attempt_id = Some("audit-2".into());
    shared_ctx.authority.as_mut().unwrap().request_id = "audit-2".into();
    shared_ctx
        .authority
        .as_mut()
        .unwrap()
        .committed_turn_ids
        .push("t-2".into());
    shared_ctx
        .history
        .push(nekos_inference::HistoryEntry::user_text("t-2", "第二轮"));
    shared_ctx.input = "候选二".into();
    client.complete(make_req(shared_ctx, "候选二")).await.unwrap();

    // 2. Private linear snapshot lane: Turn 1 starts thread; Turn 2 resumes directly
    //    without calling thread/unsubscribe.
    let mut linear_ctx = context(&session.id, "linear-1", "planning:interaction");
    linear_ctx.authority.as_mut().unwrap().attempt_id = None;
    linear_ctx.fixed = vec![ModelContent::user_text("线性固定")];
    linear_ctx.history = vec![nekos_inference::HistoryEntry::user_text("t-1", "第一轮")];
    linear_ctx.input = "线性一".into();
    client.complete(make_req(linear_ctx.clone(), "线性一")).await.unwrap();

    linear_ctx.authority.as_mut().unwrap().request_id = "linear-2".into();
    linear_ctx
        .authority
        .as_mut()
        .unwrap()
        .committed_turn_ids
        .push("t-2".into());
    linear_ctx
        .history
        .push(nekos_inference::HistoryEntry::user_text("t-2", "第二轮"));
    linear_ctx.input = "线性二".into();
    client.complete(make_req(linear_ctx, "线性二")).await.unwrap();

    let events: Vec<Value> = std::fs::read_to_string(&lifecycle_log)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();

    // Shared base (thread-1): start -> fork -> unsubscribe(unsubscribed) -> resume(closing x2) -> resume(ok) -> fork
    let base_events: Vec<_> = events
        .iter()
        .filter(|e| e["threadId"] == "thread-1")
        .collect();
    assert_eq!(
        base_events
            .iter()
            .filter(|e| e["method"] == "thread/unsubscribe" && e["status"] == "unsubscribed")
            .count(),
        1,
        "shared base advance must unsubscribe loaded base thread: {base_events:?}"
    );
    assert_eq!(
        base_events
            .iter()
            .filter(|e| e["method"] == "thread/resume" && e["outcome"] == "closing")
            .count(),
        2,
        "shared base reload must retry transient closing rejections: {base_events:?}"
    );
    assert_eq!(
        base_events
            .iter()
            .filter(|e| e["method"] == "thread/resume" && e["outcome"] == "ok")
            .count(),
        1,
        "shared base reload must eventually resume: {base_events:?}"
    );

    // Private linear lane (started after shared base + 2 forks = thread-4): must never unsubscribe.
    let linear_tid = events
        .iter()
        .filter(|e| e["method"] == "thread/start")
        .nth(1)
        .unwrap()["threadId"]
        .as_str()
        .unwrap()
        .to_owned();
    let linear_events: Vec<_> = events
        .iter()
        .filter(|e| e["threadId"] == linear_tid)
        .collect();
    assert!(
        linear_events
            .iter()
            .all(|e| e["method"] != "thread/unsubscribe"),
        "private linear lane must stay direct without unsubscribe: {linear_events:?}"
    );
    assert_eq!(
        linear_events
            .iter()
            .filter(|e| e["method"] == "thread/resume" && e["outcome"] == "ok")
            .count(),
        1,
        "private linear lane must still resume directly: {linear_events:?}"
    );
}
