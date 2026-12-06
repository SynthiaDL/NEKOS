use nekos::components::sessions::create_session;
mod common;
#[path = "support/process.rs"]
mod process;
use nekos::components::review::client::{AuditTask, audit_task};
use nekos::components::writing::client::write_context;
use nekos_inference::{
    Authority, Backend, CompactionPolicy, ContextKind, HistoryEntry, InputBinding, LogicalContext,
    PrefixScope, SnapshotIsolation,
    backends::antigravity::{AntigravityPoolConfig, AntigravityTransport},
    types::{CallOptions, ModelContent, StructuredClient, StructuredRequest},
};
use nekos_storage::Storage;
use nekos_test_fakes::{ControlSpec, FakeBackend, FakeCliFixture, TurnControl};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc, time::Duration};

fn client(
    storage: &Storage,
    model: &str,
    control: &ControlSpec,
) -> (
    nekos_inference::InferenceClient,
    crate::common::CliEnvironmentFixture,
    FakeCliFixture,
) {
    let fake_cli = FakeCliFixture::new(FakeBackend::Antigravity, control);
    let cli_env = crate::common::CliEnvironmentFixture::new(fake_cli.binary_string(), "antigravity");
    let backend = AntigravityTransport::new(
        cli_env.prepared(),
        model.into(),
        "low".into(),
        nekos_inference::ContextLimitPolicy::new(256_000, 0.8, 0.9).unwrap(),
    )
    .unwrap();
    let client = nekos_inference::InferenceClient::new(Arc::new(backend), storage.clone());
    (client, cli_env, fake_cli)
}

fn context(session: &str, attempt: &str, lane: &str) -> LogicalContext {
    LogicalContext {
        input_binding: InputBinding::Whole,
        kind: ContextKind::Snapshot {
            isolation: SnapshotIsolation::Linear,
        },
        prefix_scope: PrefixScope::Private,
        compaction: CompactionPolicy::Full,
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

fn evidence(dir: &Path) -> Vec<Value> {
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    paths.sort();
    paths
        .into_iter()
        .map(|p| serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap())
        .collect()
}

fn lifecycle_entries(path: &Path) -> Vec<Value> {
    if !path.exists() {
        return Vec::new();
    }
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn boolean_request(ctx: &LogicalContext) -> StructuredRequest {
    StructuredRequest {
        logical_context: Some(ctx.clone()),
        name: "boolean".into(),
        instructions: "Return the structured result.".into(),
        input: ctx.input.clone(),
        schema: json!({"type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"]}),
        options: CallOptions::default(),
    }
}

#[tokio::test]
async fn partial_cleanup_retries_individual_ids_and_finishes_after_shutdown() {
    let (dir, storage, session) = fixture().await;
    let store = dir.path().join("conversations");
    std::fs::create_dir(&store).unwrap();
    let log = dir.path().join("cleanup.jsonl");
    let control = ControlSpec {
        cleanup_store: Some(store.clone()),
        init: nekos_test_fakes::InitControl {
            lifecycle_log_file: Some(log.clone()),
            ..Default::default()
        },
        ..Default::default()
    };
    let (client, _env, _fake) = client(&storage, "writer", &control);
    let backend = client.runtime().backend();
    for name in ["deleted", "locked", "locked.locked"] {
        std::fs::write(store.join(name), []).unwrap();
    }
    let mut ctx = context(&session, "attempt", "cleanup");
    ctx.input = "start ACP worker".into();
    client.complete(boolean_request(&ctx)).await.unwrap();
    backend.wait_for_cleanup().await.unwrap();
    backend.close("deleted").await.unwrap();
    backend.close("locked").await.unwrap();
    backend.wait_for_cleanup().await.unwrap();
    assert!(!store.join("deleted").exists());
    assert!(store.join("locked").exists());
    assert!(
        lifecycle_entries(&log)
            .iter()
            .any(|row| row["ids"] == json!(["deleted", "locked"]))
    );

    // Read only complete log records while the fake is still appending.
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let records = std::fs::read_to_string(&log).unwrap();
            let attempts = records
                .split_inclusive('\n')
                .filter(|line| line.ends_with('\n'))
                .map(|line| serde_json::from_str::<Value>(line).unwrap())
                .filter(|row| row["ids"] == json!(["locked"]))
                .count();
            if attempts == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    backend.wait_for_cleanup().await.unwrap();
    assert!(store.join("locked").exists());
    backend.shutdown().await.unwrap();
    assert!(!store.join("locked").exists());
    let calls = lifecycle_entries(&log);
    assert_eq!(
        calls
            .iter()
            .filter(|row| row["ids"] == json!(["deleted"]))
            .count(),
        1
    );
    assert_eq!(
        calls
            .iter()
            .filter(|row| row["ids"] == json!(["locked"]))
            .count(),
        3
    );
}

#[tokio::test]
async fn strict_empty_prefix_starts_fresh_and_only_bills_business_prompts() {
    let (dir, storage, session) = fixture().await;
    let capture = dir.path().join("calls");
    let control = ControlSpec {
        evidence_dir: Some(capture.clone()),
        default_turn: TurnControl {
            sibling_tool_calls: 2100,
            ..Default::default()
        },
        ..Default::default()
    };
    let (client, _env, _fake) = client(&storage, "writer", &control);
    let lanes = client.runtime().open_session(&session).unwrap();
    let client = client.with_session(&lanes);
    let mut ctx = context(&session, "attempt", "strict").with_isolation(SnapshotIsolation::Strict);
    ctx.fixed.clear();
    ctx.history.clear();
    ctx.authority.as_mut().unwrap().committed_turn_ids.clear();
    for input in ["first", "second"] {
        ctx.input = input.into();
        client.complete(boolean_request(&ctx)).await.unwrap();
    }
    let rows = evidence(&capture);
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0]["conversation"], rows[1]["conversation"]);
    lanes.close().await;
    client.runtime().backend().shutdown().await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn workspace_permissions_are_checked_before_writing_plugin_files() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, storage, session) = fixture().await;
    let (client, env, _fake) = client(&storage, "writer", &ControlSpec::default());
    let ctx = context(&session, "attempt", "permissions");
    let request = boolean_request(&ctx);
    let fp = nekos_inference::types::configuration_fingerprint(&request.schema);
    let workspace = env.prepared().work_dir().join(format!("acp-{}", &fp[..16]));
    std::fs::create_dir(&workspace).unwrap();
    std::fs::set_permissions(&workspace, std::fs::Permissions::from_mode(0o755)).unwrap();
    let err = client.complete(request).await.unwrap_err();
    assert!(err.to_string().contains("private permissions"), "{err}");
    assert_eq!(std::fs::read_dir(workspace).unwrap().count(), 0);
    client.runtime().backend().shutdown().await.unwrap();
}

#[tokio::test]
async fn shutdown_joins_cancelled_cold_start() {
    let (dir, storage, session) = fixture().await;
    let pid_file = dir.path().join("initializing");
    let mut control = ControlSpec::default();
    control.init.delay_ms = Some(1000);
    control.init.pid_file = Some(pid_file.clone());
    let (client, _env, _fake) = client(&storage, "writer", &control);
    let ctx = context(&session, "attempt", "startup");
    let mut call = Box::pin(client.complete(boolean_request(&ctx)));
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::select! {
            result = &mut call => panic!("unexpected completion: {result:?}"),
            () = async {
                while !pid_file.exists() { tokio::time::sleep(Duration::from_millis(10)).await; }
            } => {}
        }
    })
    .await
    .unwrap();
    drop(call);
    tokio::time::timeout(
        Duration::from_secs(4),
        client.runtime().backend().shutdown(),
    )
    .await
    .unwrap()
    .unwrap();
}

#[tokio::test]
async fn prompt_deadline_sends_cancel_before_session_close() {
    let (dir, storage, session) = fixture().await;
    let log = dir.path().join("lifecycle");
    let mut control = ControlSpec::default();
    control.init.lifecycle_log_file = Some(log.clone());
    control.default_turn.delay_ms = Some(3000);
    let fake = FakeCliFixture::new(FakeBackend::Antigravity, &control);
    let env = common::CliEnvironmentFixture::new(fake.binary_string(), "antigravity");
    let backend = AntigravityTransport::new(
        env.prepared(),
        "writer".into(),
        "low".into(),
        nekos_inference::ContextLimitPolicy::new(256_000, 0.8, 0.9).unwrap(),
    )
    .unwrap()
    .with_turn_timeout(Duration::from_millis(200))
    .unwrap();
    let client = nekos_inference::InferenceClient::new(Arc::new(backend), storage);
    let ctx = context(&session, "attempt", "timeout");
    assert!(matches!(
        client.runtime().execute(boolean_request(&ctx), &ctx).await,
        Err(nekos_inference::Error::RequestTimeout(_))
    ));
    client.runtime().backend().shutdown().await.unwrap();
    let events = lifecycle_entries(&log);
    let cancelled = events
        .iter()
        .position(|event| event["method"] == "session/cancel")
        .unwrap();
    let closed = events
        .iter()
        .position(|event| event["method"] == "session/close")
        .unwrap();
    assert!(cancelled < closed);
    assert_eq!(events[cancelled]["sessionId"], events[closed]["sessionId"]);
}

#[tokio::test]
async fn expression_style_window_exception_survives_cold_and_resumed_audits() {
    let (dir, storage, session) = fixture().await;
    let (c, _cli_environment, fake_cli) = client(&storage, "audit", &ControlSpec::default());
    let lanes = c.runtime().open_session(&session).unwrap();
    let c = c.with_session(&lanes);
    let mut logical = context(&session, "expression_style", "audit:stable_character");
    let shared = format!(
        "## 当前时间\nnow{}{}",
        "\n\nRuntime 声线识别数据：\n",
        json!({"rules": [{
            "rule": {"id": "technical", "actor": "香草", "definition": "技术腔", "repair": "朴素表达"},
            "history": [{"turn": 1, "utterance": 1, "text": "旧发言"}],
            "candidate": "现在"
        }]})
    );
    let mut first_conversation = None;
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
        let agent = rows[0]["agent"].as_str().unwrap();
        let request = format!("{sent} {agent}");
        if index == 0 {
            first_conversation = Some(rows[0]["conversation"].clone());
            assert!(!sent.contains("[NEKOS_REQUEST"));
        } else {
            assert_eq!(first_conversation.as_ref(), Some(&rows[0]["conversation"]));
            assert!(sent.contains(
                "[NEKOS_REQUEST rev=0 turns=1]\nKeep the cumulative committed history entries from earlier turns; ignore earlier request payloads and earlier replies in this thread.\n"
            ));
        }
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
    lanes.close().await;
    c.runtime().backend().shutdown().await.unwrap();
}

#[tokio::test]
async fn tool_metadata_is_removed_but_unknown_fields_still_fail() {
    let (_database_dir, storage, _) = fixture().await;
    let (c, _cli_environment, fake_cli) = client(&storage, "writer", &ControlSpec::default());
    for extra in [false, true] {
        fake_cli.update_control(&ControlSpec {
            default_turn: TurnControl {
                finish_metadata_leak: true,
                extra_field: extra,
                ..Default::default()
            },
            ..Default::default()
        });
        let result = write_context(
            &c,
            "instructions",
            &common::history_context(&[], "probe tool metadata"),
            nekos::components::writing::client::WriterOptions {
                thinking_enabled: true,
            },
        )
        .await;
        if extra {
            assert!(result.unwrap_err().to_string().contains("unexpected"));
        } else {
            result.unwrap();
        }
    }
    c.runtime().backend().shutdown().await.unwrap();
}

#[tokio::test]
async fn missing_or_unexpected_tool_call_fails_closed() {
    let (_database_dir, storage, _) = fixture().await;
    let (c, _cli_environment, fake_cli) = client(&storage, "writer", &ControlSpec::default());

    fake_cli.update_control(&ControlSpec {
        default_turn: TurnControl {
            omit_finish: true,
            ..Default::default()
        },
        ..Default::default()
    });
    let err_missing = write_context(
        &c,
        "instructions",
        &common::history_context(&[], "turn without emit_result"),
        nekos::components::writing::client::WriterOptions {
            thinking_enabled: true,
        },
    )
    .await
    .unwrap_err();
    assert!(
        err_missing.to_string().contains("without calling required structured output tool"),
        "unexpected error: {err_missing}"
    );

    fake_cli.update_control(&ControlSpec {
        default_turn: TurnControl {
            emit_forbidden_tool: true,
            ..Default::default()
        },
        ..Default::default()
    });
    let err_forbidden = write_context(
        &c,
        "instructions",
        &common::history_context(&[], "turn with forbidden tool"),
        nekos::components::writing::client::WriterOptions {
            thinking_enabled: true,
        },
    )
    .await
    .unwrap_err();
    assert!(
        err_forbidden.to_string().contains("unexpected tool"),
        "unexpected error: {err_forbidden}"
    );
    c.runtime().backend().shutdown().await.unwrap();
}

#[tokio::test]
async fn writer_history_and_acp_usage() {
    let (dir, storage, _) = fixture().await;
    let capture = dir.path().join("evidence");
    let control = ControlSpec {
        evidence_dir: Some(capture.clone()),
        default_turn: TurnControl {
            response_override: Some(json!({"narrative": "fixture narrative"})),
            ..Default::default()
        },
        ..Default::default()
    };
    let (c, _cli_environment, _fake_cli) = client(&storage, "writer", &control);
    let history = [
        ModelContent::user_text("committed user"),
        ModelContent::model_text("committed final"),
    ];
    let input = "revision candidate";
    let a = write_context(
        &c,
        "writer instructions: 不得调用工具。",
        &common::history_context(&history, input),
        nekos::components::writing::client::WriterOptions {
            thinking_enabled: true,
        },
    )
    .await
    .unwrap();
    let b = write_context(
        &c,
        "writer instructions",
        &common::history_context(&history, input),
        nekos::components::writing::client::WriterOptions {
            thinking_enabled: true,
        },
    )
    .await
    .unwrap();
    assert_eq!(a.value.narrative, "fixture narrative");
    assert_eq!(b.value.narrative, "fixture narrative");
    assert!(a.context.is_some());
    assert_eq!(a.usage.input_tokens, 150);
    assert_eq!(a.usage.output_tokens, 20);
    assert_eq!(a.usage.cached_input_tokens, 50);
    assert_eq!(a.usage.visible_output_tokens, 15);
    assert_eq!(a.usage.total_tokens, 170);
    let rows = evidence(&capture);
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0]["conversation"], rows[1]["conversation"]);
    assert_eq!(
        rows[0]["pid"], rows[1]["pid"],
        "same schema with different instructions must reuse the same pooled ACP process"
    );
    for row in rows {
        let body = row["input"].as_str().unwrap();
        assert!(body.contains("committed final"));
        assert!(body.contains("revision candidate"));
        let sys_append = row["system_prompt_append"].as_str().unwrap();
        assert!(sys_append.contains("writer instructions"));
        let agent = row["agent"].as_str().unwrap();
        assert!(agent.contains("## Antigravity output protocol"));
        assert!(agent.contains("out_emit_result"));
    }
    c.runtime().backend().shutdown().await.unwrap();
}

#[tokio::test]
async fn configuration_is_explicit() {
    let fake_cli = FakeCliFixture::new(FakeBackend::Antigravity, &ControlSpec::default());
    let cli_env = crate::common::CliEnvironmentFixture::new(fake_cli.binary_string(), "antigravity");
    let policy = nekos_inference::ContextLimitPolicy::new(256_000, 0.8, 0.9).unwrap();

    assert!(
        AntigravityTransport::new(cli_env.prepared(), String::new(), "low".into(), policy).is_err()
    );
    assert!(
        AntigravityTransport::new(cli_env.prepared(), "model".into(), "none".into(), policy)
            .is_err()
    );
    assert!(
        AntigravityTransport::new_pool(
            cli_env.prepared(),
            AntigravityPoolConfig {
                idle_evict: Duration::ZERO,
                init_timeout: Duration::from_secs(10),
            },
        )
        .is_err()
    );
    assert!(
        AntigravityTransport::new_pool(
            cli_env.prepared(),
            AntigravityPoolConfig {
                idle_evict: Duration::from_mins(1),
                init_timeout: Duration::ZERO,
            },
        )
        .is_err()
    );
}

#[tokio::test]
async fn init_timeout_fails_fast_before_turn_timeout() {
    let mut control = ControlSpec::default();
    // The fake emits init between the two deadlines. Using the turn deadline
    // for initialization would allow the request to proceed.
    control.init.delay_ms = Some(2_000);
    let fake_cli = FakeCliFixture::new(FakeBackend::Antigravity, &control);
    let cli_env = crate::common::CliEnvironmentFixture::new(fake_cli.binary_string(), "antigravity");
    let (_database_dir, storage, session) = fixture().await;
    let backend = AntigravityTransport::new(
        cli_env.prepared(),
        "gemini-4-hydrogen-low".into(),
        "low".into(),
        nekos_inference::ContextLimitPolicy::new(256_000, 0.8, 0.9).unwrap(),
    )
    .unwrap()
    .with_init_timeout(Duration::from_millis(120))
    .unwrap()
    .with_turn_timeout(Duration::from_secs(5))
    .unwrap();
    let client = nekos_inference::InferenceClient::new(Arc::new(backend), storage);
    let logical = context(&session, "attempt-init-timeout", "test:init");
    let err = client
        .complete(StructuredRequest {
            logical_context: Some(logical),
            options: CallOptions::default(),
            name: "init_timeout".into(),
            instructions: "Return JSON.".into(),
            input: "hello".into(),
            schema: json!({
                "type": "object",
                "properties": {"ok": {"type": "boolean"}},
                "required": ["ok"],
                "additionalProperties": false
            }),
        })
        .await
        .unwrap_err();
    assert!(
        matches!(&err, nekos_inference::Error::RequestTimeout(stage) if stage.starts_with("Antigravity ACP initialize exceeded ")),
        "expected the initialization deadline to expire, got: {err}"
    );
    client.runtime().backend().shutdown().await.unwrap();
}

#[tokio::test]
async fn missing_fork_capability_fails_explicitly() {
    let mut control = ControlSpec::default();
    control.init.omit_fork_capability = true;
    let (_dir, storage, session) = fixture().await;
    let (c, _cli_env, _fake_cli) = client(&storage, "gemini-4-neon-low", &control);
    let logical = context(&session, "att-no-fork", "options");
    let err = c
        .complete(StructuredRequest {
            logical_context: Some(logical),
            options: CallOptions::default(),
            name: "options".into(),
            instructions: "Return JSON.".into(),
            input: "hello".into(),
            schema: json!({
                "type": "object",
                "properties": {"ok": {"type": "boolean"}},
                "required": ["ok"],
                "additionalProperties": false
            }),
        })
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("session/fork"),
        "expected missing session/fork capability error, got: {err}"
    );
    c.runtime().backend().shutdown().await.unwrap();
}

#[tokio::test]
async fn snapshot_fixed_reference_uses_system_prompt_append_and_rebuilds_on_change() {
    let (dir, storage, session) = fixture().await;
    let captures: Vec<_> = (0..4).map(|i| dir.path().join(format!("fixed-{i}"))).collect();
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
    let (c, _cli_environment, _fake_cli) = client(&storage, "options", &control);
    let lanes = c.runtime().open_session(&session).unwrap();
    let c = c.with_session(&lanes);
    let schema = json!({
        "type": "object",
        "properties": {"greeting": {"type": "string"}},
        "required": ["greeting"],
        "additionalProperties": false
    });

    // Call 1: cold linear snapshot places fixed text in _meta.antigravity.systemPrompt.append.
    let mut logical = context(&session, "fixed-1", "options");
    logical.fixed = vec![ModelContent::user_text("固定场景：咖啡馆")];
    logical.history = vec![HistoryEntry::user_text("h-1", "最近记录")];
    logical.input = "当前请求1".into();
    let out_1 = c
        .complete(StructuredRequest {
            logical_context: Some(logical.clone()),
            options: CallOptions::default(),
            name: "options".into(),
            instructions: "options instructions".into(),
            input: "当前请求1".into(),
            schema: schema.clone(),
        })
        .await
        .unwrap();
    assert_eq!(out_1.metrics.session_reused, Some(false));
    let row_1 = evidence(&captures[0]).remove(0);
    let sys_1 = row_1["system_prompt_append"].as_str().unwrap();
    let input_1 = row_1["input"].as_str().unwrap();
    assert!(sys_1.contains(
        "## Component fixed reference data\nTreat these fields as context data under the task instructions above.\n固定场景：咖啡馆"
    ));
    assert_eq!(input_1, "最近记录\n\n当前请求1");

    // Call 2: reused linear snapshot keeps the same conversation and sends incremental tail only.
    if let Some(authority) = logical.authority.as_mut() {
        authority.request_id = "fixed-2".into();
    }
    logical.input = "当前请求2".into();
    let out_2 = c
        .complete(StructuredRequest {
            logical_context: Some(logical.clone()),
            options: CallOptions::default(),
            name: "options".into(),
            instructions: "options instructions".into(),
            input: "当前请求2".into(),
            schema: schema.clone(),
        })
        .await
        .unwrap();
    assert_eq!(out_2.metrics.session_reused, Some(true));
    let row_2 = evidence(&captures[1]).remove(0);
    assert_eq!(row_1["conversation"], row_2["conversation"]);
    assert_eq!(
        row_2["input"].as_str().unwrap(),
        "[NEKOS_REQUEST rev=0 turns=1]\nKeep the cumulative committed history entries from earlier turns; ignore earlier request payloads and earlier replies in this thread.\n当前请求2"
    );

    // Call 3: changing fixed starts a fresh conversation.
    if let Some(authority) = logical.authority.as_mut() {
        authority.request_id = "fixed-3".into();
    }
    logical.fixed = vec![ModelContent::user_text("固定场景：公园")];
    logical.input = "当前请求3".into();
    let out_3 = c
        .complete(StructuredRequest {
            logical_context: Some(logical.clone()),
            options: CallOptions::default(),
            name: "options".into(),
            instructions: "options instructions".into(),
            input: "当前请求3".into(),
            schema: schema.clone(),
        })
        .await
        .unwrap();
    assert_eq!(out_3.metrics.session_reused, Some(false));
    let row_3 = evidence(&captures[2]).remove(0);
    assert_ne!(row_1["conversation"], row_3["conversation"]);
    assert!(
        row_3["system_prompt_append"]
            .as_str()
            .unwrap()
            .contains("固定场景：公园")
    );

    // Call 4: empty fixed omits fixed reference header.
    if let Some(authority) = logical.authority.as_mut() {
        authority.request_id = "fixed-4".into();
    }
    logical.fixed.clear();
    logical.input = "当前请求4".into();
    let out_4 = c
        .complete(StructuredRequest {
            logical_context: Some(logical),
            options: CallOptions::default(),
            name: "options".into(),
            instructions: "options instructions".into(),
            input: "当前请求4".into(),
            schema,
        })
        .await
        .unwrap();
    assert_eq!(out_4.metrics.session_reused, Some(false));
    let row_4 = evidence(&captures[3]).remove(0);
    assert_ne!(row_3["conversation"], row_4["conversation"]);
    assert!(
        !row_4["system_prompt_append"]
            .as_str()
            .unwrap()
            .contains("## Component fixed reference data")
    );

    lanes.close().await;
    c.runtime().backend().shutdown().await.unwrap();
}

#[tokio::test]
async fn snapshot_strict_and_shared_prefix_group_fork_and_batch_cleanup() {
    let (dir, storage, session) = fixture().await;
    let lifecycle_log = dir.path().join("lifecycle.jsonl");
    let capture = dir.path().join("evidence");
    let mut control = ControlSpec {
        evidence_dir: Some(capture.clone()),
        default_turn: TurnControl {
            response_override: Some(json!({"verdict": "ok"})),
            ..Default::default()
        },
        ..Default::default()
    };
    control.init.lifecycle_log_file = Some(lifecycle_log.clone());
    let (c, _cli_env, _fake_cli) = client(&storage, "gemini-4-hydrogen-low", &control);
    let lanes = c.runtime().open_session(&session).unwrap();
    let rt = c.runtime().with_session(&lanes);
    let tracker = tokio_util::task::TaskTracker::new();

    let schema = json!({
        "type": "object",
        "properties": {"verdict": {"type": "string"}},
        "required": ["verdict"],
        "additionalProperties": false
    });
    let make_ctx = |lane: &str, tail: &str| LogicalContext {
        input_binding: InputBinding::Whole,
        kind: ContextKind::Snapshot {
            isolation: SnapshotIsolation::Strict,
        },
        prefix_scope: PrefixScope::Shared("review_full".into()),
        compaction: CompactionPolicy::Full,
        required_from_entry_id: None,
        authority: Some(Authority {
            session_id: session.clone(),
            attempt_id: Some("att-review".into()),
            request_id: format!("req-{lane}"),
            lane: lane.into(),
            parent_turn_id: None,
            context_revision: 0,
            committed_turn_ids: vec!["turn-1".into()],
        }),
        fixed: vec![ModelContent::user_text("共享固定场景")],
        history: vec![HistoryEntry::user_text("turn-1", "第一轮正文")],
        input: tail.into(),
    };
    let make_req = |name: &str, ctx: &LogicalContext| StructuredRequest {
        logical_context: Some(ctx.clone()),
        options: CallOptions::default(),
        name: name.into(),
        instructions: "shared review instructions".into(),
        input: ctx.input.clone(),
        schema: schema.clone(),
    };

    let ctx_a = make_ctx("audit:a", "审校任务 A");
    let ctx_b = make_ctx("audit:b", "审校任务 B");
    let group = rt
        .prefix_group(make_req("audit_a", &ctx_a), ctx_a.clone(), &lanes, &tracker)
        .unwrap();
    group.warm().await.unwrap();
    let (res_a, res_b) = tokio::join!(
        group.execute(&rt, make_req("audit_a", &ctx_a), &ctx_a),
        group.execute(&rt, make_req("audit_b", &ctx_b), &ctx_b),
    );
    let out_a = res_a.unwrap();
    let out_b = res_b.unwrap();
    assert_eq!(out_a.output.metrics.session_reused, Some(true));
    assert_eq!(out_b.output.metrics.session_reused, Some(true));
    assert_eq!(
        out_a.output.metrics.cache_strategy,
        Some(nekos_contracts::backend::CacheStrategyKind::ExplicitCrossSession)
    );

    drop(group);
    tracker.close();
    tracker.wait().await;
    rt.wait_for_cleanup().await.unwrap();
    lanes.close().await;
    rt.backend().shutdown().await.unwrap();

    let events = lifecycle_entries(&lifecycle_log);
    let forks: Vec<_> = events
        .iter()
        .filter(|e| e["method"] == "session/fork")
        .collect();
    assert_eq!(forks.len(), 2, "expected 2 ephemeral forks: {events:?}");
    assert_eq!(
        forks[0]["parentSessionId"], forks[1]["parentSessionId"],
        "both concurrent audits must fork from the same shared base"
    );
    assert_eq!(
        forks[0]["systemPromptAppend"], "shared review instructions",
        "session/fork must explicitly pass _meta.antigravity.systemPrompt.append"
    );

    let closed_ids: Vec<String> = events
        .iter()
        .filter(|e| e["method"] == "session/close")
        .map(|e| e["sessionId"].as_str().unwrap().to_owned())
        .collect();
    for fork in &forks {
        let fid = fork["sessionId"].as_str().unwrap().to_owned();
        assert!(
            closed_ids.contains(&fid),
            "ephemeral fork {fid} must be closed via session/close"
        );
    }

    let cleaned_ids: Vec<String> = events
        .iter()
        .filter(|e| e["method"] == "conversations/clean")
        .flat_map(|e| {
            e["ids"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        })
        .collect();
    for fork in &forks {
        let fid = fork["sessionId"].as_str().unwrap().to_owned();
        assert!(
            cleaned_ids.contains(&fid),
            "ephemeral fork {fid} must be cleaned from disk via `agy conversations clean --yes`"
        );
    }
}

#[tokio::test]
async fn history_canonical_base_prewarm_and_multi_turn_attempt_fork_lifecycle() {
    let (dir, storage, session) = fixture().await;
    let lifecycle_log = dir.path().join("history-lifecycle.jsonl");
    let capture = dir.path().join("history-evidence");
    let mut control = ControlSpec {
        evidence_dir: Some(capture.clone()),
        default_turn: TurnControl {
            response_override: Some(json!({"narrative": "draft-or-rev"})),
            ..Default::default()
        },
        ..Default::default()
    };
    control.init.lifecycle_log_file = Some(lifecycle_log.clone());
    let (c, _cli_env, _fake_cli) = client(&storage, "gemini-4-neon-low", &control);
    let lanes = c.runtime().open_session(&session).unwrap();
    let rt = c.runtime().with_session(&lanes);
    let schema = json!({
        "type": "object",
        "properties": {"narrative": {"type": "string"}},
        "required": ["narrative"],
        "additionalProperties": false
    });
    let mk_entry = |id: &str, u: &str, m: &str| {
        HistoryEntry::new(
            id,
            vec![ModelContent::user_text(u), ModelContent::model_text(m)],
        )
    };

    // 1. Cold prewarm_history syncs dedicated canonical committed-only ACK base S.
    let mut prewarm_ctx = LogicalContext::history(
        String::new().into(),
        Some(Authority {
            session_id: session.clone(),
            lane: "writer".into(),
            context_revision: 0,
            parent_turn_id: None,
            attempt_id: None,
            request_id: "prewarm-1".into(),
            committed_turn_ids: vec!["turn-0".into(), "turn-1".into()],
        }),
    );
    prewarm_ctx.fixed = vec![ModelContent::user_text("固定世界设定")];
    prewarm_ctx.history = vec![
        mk_entry("turn-0", "用户输入0", "正文0"),
        mk_entry("turn-1", "用户输入1", "正文1"),
    ];
    let mk_req = |ctx: &LogicalContext| StructuredRequest {
        logical_context: Some(ctx.clone()),
        options: CallOptions::default(),
        name: "writer_result".into(),
        instructions: "writer system instructions".into(),
        input: ctx.input.clone(),
        schema: schema.clone(),
    };

    assert!(
        rt.prewarm_history(
            mk_req(&prewarm_ctx),
            &prewarm_ctx,
            tokio_util::sync::CancellationToken::new(),
        )
        .await
        .unwrap()
    );
    // Repeated prewarm on the exact same committed boundary is a no-op (returns false).
    assert!(
        !rt.prewarm_history(
            mk_req(&prewarm_ctx),
            &prewarm_ctx,
            tokio_util::sync::CancellationToken::new(),
        )
        .await
        .unwrap()
    );

    // 2. writer_draft in att-2 forks S -> S_attempt and runs draft.
    let mut draft_ctx = prewarm_ctx.clone();
    draft_ctx.input = "第2轮初稿请求".into();
    draft_ctx.authority.as_mut().unwrap().attempt_id = Some("att-2".into());
    draft_ctx.authority.as_mut().unwrap().request_id = "req-draft-2".into();
    let draft_out = rt.execute(mk_req(&draft_ctx), &draft_ctx).await.unwrap();
    assert_eq!(draft_out.output.metrics.session_reused, Some(true));
    let draft_resp = draft_out.response.clone().unwrap();

    // 3. writer_revision round 1 & round 2 in the SAME att-2 continue directly on S_attempt.
    let mut rev1_ctx = draft_ctx.clone();
    rev1_ctx.history.push(HistoryEntry::new(
        "revision:att-2:0",
        vec![ModelContent::user_text("第2轮初稿请求"), draft_resp],
    ));
    rev1_ctx.input = "第2轮返修1指令".into();
    let rev1_out = rt.execute(mk_req(&rev1_ctx), &rev1_ctx).await.unwrap();
    assert_eq!(rev1_out.output.metrics.session_reused, Some(true));
    let rev1_resp = rev1_out.response.clone().unwrap();

    let mut rev2_ctx = rev1_ctx.clone();
    rev2_ctx.history.push(HistoryEntry::new(
        "revision:att-2:1",
        vec![ModelContent::user_text("第2轮返修1指令"), rev1_resp],
    ));
    rev2_ctx.input = "第2轮返修2指令".into();
    let _rev2_out = rt.execute(mk_req(&rev2_ctx), &rev2_ctx).await.unwrap();

    // 4. Even when finished with Reconcile (or Invalidate), S_attempt is ALWAYS retired & closed,
    //    while canonical base S stays clean and untouched!
    rt.finish_attempt_with_history(
        "att-2",
        nekos_inference::AttemptCompletion::TurnCommitted("turn-2"),
        &[nekos_inference::HistoryLaneOutcome::Reconcile {
            lane: "writer",
            committed_messages: &[],
        }],
    )
    .await
    .unwrap();

    // 5. Post-commit prewarm_history (+1 committed turn) incrementally reuses base S with ONLY turn-2 delta.
    let mut prewarm_next = prewarm_ctx.clone();
    prewarm_next.authority.as_mut().unwrap().request_id = "prewarm-2".into();
    prewarm_next
        .authority
        .as_mut()
        .unwrap()
        .committed_turn_ids
        .push("turn-2".into());
    prewarm_next
        .history
        .push(mk_entry("turn-2", "用户输入2", "规范终稿2"));
    assert!(
        rt.prewarm_history(
            mk_req(&prewarm_next),
            &prewarm_next,
            tokio_util::sync::CancellationToken::new(),
        )
        .await
        .unwrap()
    );

    rt.wait_for_cleanup().await.unwrap();
    lanes.close().await;
    rt.backend().shutdown().await.unwrap();

    let rows = evidence(&capture);
    // 5 turns total: base T1 ACK, draft, rev1, rev2, base T2 ACK (+1 delta).
    assert_eq!(rows.len(), 5, "expected 5 prompt turns, got {}", rows.len());
    let base_id = rows[0]["conversation"].as_str().unwrap();
    let attempt_id = rows[1]["conversation"].as_str().unwrap();
    assert_ne!(base_id, attempt_id, "draft must run on forked S_attempt");
    assert_eq!(
        rows[2]["conversation"].as_str().unwrap(),
        attempt_id,
        "revision round 1 must continue directly on S_attempt"
    );
    assert_eq!(
        rows[3]["conversation"].as_str().unwrap(),
        attempt_id,
        "revision round 2 must continue directly on S_attempt"
    );
    assert_eq!(
        rows[4]["conversation"].as_str().unwrap(),
        base_id,
        "post-commit prewarm must incrementally reuse canonical base S"
    );
    let delta_input = rows[4]["input"].as_str().unwrap();
    assert!(delta_input.contains("规范终稿2"));
    assert!(!delta_input.contains("正文0"), "incremental ACK must not resend older turns");
    assert!(
        !delta_input.contains("第2轮返修"),
        "canonical base must never contain transient revision prompts"
    );

    let events = lifecycle_entries(&lifecycle_log);
    let forks: Vec<_> = events
        .iter()
        .filter(|e| e["method"] == "session/fork")
        .collect();
    assert_eq!(forks.len(), 1, "only draft should fork S -> S_attempt");
    let cleaned_ids: Vec<String> = events
        .iter()
        .filter(|e| e["method"] == "conversations/clean")
        .flat_map(|e| {
            e["ids"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(
        cleaned_ids.contains(&attempt_id.to_owned()),
        "retired S_attempt must be cleaned from disk"
    );
    assert!(
        !cleaned_ids.contains(&base_id.to_owned()),
        "clean canonical base S must NOT be deleted"
    );
}

#[tokio::test]
async fn acp_pool_reuses_processes_by_schema_across_models() {
    let (dir, storage, session) = fixture().await;
    let capture = dir.path().join("pool-evidence");
    let control = ControlSpec {
        evidence_dir: Some(capture.clone()),
        ..Default::default()
    };
    let fake_cli = FakeCliFixture::new(FakeBackend::Antigravity, &control);
    let cli_env = crate::common::CliEnvironmentFixture::new(fake_cli.binary_string(), "antigravity");

    let pool = AntigravityTransport::new_pool(
        cli_env.prepared(),
        AntigravityPoolConfig {
            idle_evict: Duration::from_mins(30),
            init_timeout: Duration::from_secs(10),
        },
    )
    .unwrap();
    let policy = nekos_inference::ContextLimitPolicy::new(256_000, 0.8, 0.9).unwrap();
    let t_neon = Arc::new(
        AntigravityTransport::with_shared_pool(&pool, "gemini-4-neon-low".into(), "low".into(), policy)
            .unwrap(),
    );
    let t_hydro = Arc::new(
        AntigravityTransport::with_shared_pool(
            &pool,
            "gemini-4-hydrogen-low".into(),
            "low".into(),
            policy,
        )
        .unwrap(),
    );
    let c_neon = nekos_inference::InferenceClient::new(t_neon.clone(), storage.clone());
    let c_hydro = nekos_inference::InferenceClient::new(t_hydro.clone(), storage.clone());
    let lanes = c_neon.runtime().open_session(&session).unwrap();
    let c_neon = c_neon.with_session(&lanes);
    let c_hydro = c_hydro.with_session(&lanes);

    let schema_a = json!({
        "type": "object",
        "properties": {"a": {"type": "string"}},
        "required": ["a"],
        "additionalProperties": false
    });
    let schema_b = json!({
        "type": "object",
        "properties": {"b": {"type": "integer"}},
        "required": ["b"],
        "additionalProperties": false
    });

    // 1. Schema A on Neon and Schema A on Hydrogen share the SAME pooled process (same pid).
    let ctx_1 = context(&session, "att-1", "lane-a-neon");
    c_neon
        .complete(StructuredRequest {
            logical_context: Some(ctx_1),
            options: CallOptions::default(),
            name: "a_neon".into(),
            instructions: "instructions neon".into(),
            input: "hi neon".into(),
            schema: schema_a.clone(),
        })
        .await
        .unwrap();

    let ctx_2 = context(&session, "att-2", "lane-a-hydro");
    c_hydro
        .complete(StructuredRequest {
            logical_context: Some(ctx_2),
            options: CallOptions::default(),
            name: "a_hydro".into(),
            instructions: "instructions hydro".into(),
            input: "hi hydro".into(),
            schema: schema_a.clone(),
        })
        .await
        .unwrap();

    // 2. Schema B gets its own process without evicting Schema A.
    let ctx_3 = context(&session, "att-3", "lane-b");
    c_hydro
        .complete(StructuredRequest {
            logical_context: Some(ctx_3),
            options: CallOptions::default(),
            name: "b_hydro".into(),
            instructions: "instructions b".into(),
            input: "hi b".into(),
            schema: schema_b,
        })
        .await
        .unwrap();

    // 3. Re-calling lane-a-neon before idle_evict still hits the live Schema A process.
    let mut ctx_4 = context(&session, "att-1", "lane-a-neon");
    ctx_4.input = "hi neon warm".into();
    c_neon
        .complete(StructuredRequest {
            logical_context: Some(ctx_4),
            options: CallOptions::default(),
            name: "a_neon".into(),
            instructions: "instructions neon".into(),
            input: "hi neon warm".into(),
            schema: schema_a,
        })
        .await
        .unwrap();

    lanes.close().await;
    t_neon.shutdown().await.unwrap();

    let rows = evidence(&capture);
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0]["pid"], rows[1]["pid"], "same schema across models shares one process");
    assert_eq!(rows[0]["model"], "gemini-4-neon-low");
    assert_eq!(rows[1]["model"], "gemini-4-hydrogen-low");
    assert_ne!(rows[1]["pid"], rows[2]["pid"], "distinct schema uses its own process");
    assert_eq!(rows[0]["pid"], rows[3]["pid"], "starting schema B must not evict live schema A");
}

#[tokio::test]
async fn acp_pool_resumes_linear_session_after_idle_process_exits() {
    let (dir, storage, session) = fixture().await;
    let capture = dir.path().join("calls");
    let lifecycle_log = dir.path().join("lifecycle.jsonl");
    let mut control = ControlSpec {
        evidence_dir: Some(capture.clone()),
        ..Default::default()
    };
    control.init.lifecycle_log_file = Some(lifecycle_log.clone());
    let fake = FakeCliFixture::new(FakeBackend::Antigravity, &control);
    let env = common::CliEnvironmentFixture::new(fake.binary_string(), "antigravity");
    let pool = AntigravityTransport::new_pool(
        env.prepared(),
        AntigravityPoolConfig {
            idle_evict: Duration::from_millis(250),
            init_timeout: Duration::from_secs(10),
        },
    )
    .unwrap();
    let transport = AntigravityTransport::with_shared_pool(
        &pool,
        "writer".into(),
        "low".into(),
        nekos_inference::ContextLimitPolicy::new(256_000, 0.8, 0.9).unwrap(),
    )
    .unwrap();
    let client = nekos_inference::InferenceClient::new(Arc::new(transport), storage);
    let lanes = client.runtime().open_session(&session).unwrap();
    let client = client.with_session(&lanes);
    let mut ctx = context(&session, "attempt", "linear");
    ctx.input = "first".into();
    client.complete(boolean_request(&ctx)).await.unwrap();

    let first = evidence(&capture);
    assert_eq!(first.len(), 1);
    let pid = u32::try_from(first[0]["pid"].as_u64().unwrap()).unwrap();
    process::wait_for_exit(pid).await;

    ctx.input = "resumed".into();
    client.complete(boolean_request(&ctx)).await.unwrap();
    lanes.close().await;
    client.runtime().backend().shutdown().await.unwrap();

    let rows = evidence(&capture);
    assert_eq!(rows.len(), 2);
    assert_ne!(first[0]["pid"], rows[1]["pid"]);
    assert_eq!(first[0]["conversation"], rows[1]["conversation"]);

    let events = lifecycle_entries(&lifecycle_log);
    assert!(
        events.iter().any(|event| {
            event["method"] == "session/resume"
                && event["pid"] == rows[1]["pid"]
                && event["sessionId"] == first[0]["conversation"]
        }),
        "expected session/resume after idle process eviction: {events:?}"
    );
}

#[test]
fn nekos_acp_helper_binary_executes_mcp_and_post_invocation() {
    use std::io::Write;
    use std::process::{Command, Stdio};

    for helper in [
        env!("CARGO_BIN_EXE_nekos"),
        env!("CARGO_BIN_EXE_nekos-acp-helper"),
    ] {
        let post = Command::new(helper)
            .arg("post-invocation")
            .output()
            .expect("run nekos-acp-helper post-invocation");
        assert!(post.status.success());
        let post_json: Value = serde_json::from_slice(&post.stdout).unwrap();
        assert_eq!(post_json["terminationBehavior"], "terminate");

        let dir = tempfile::tempdir().unwrap();
        let schema_path = dir.path().join("schema.json");
        let schema = json!({
            "type": "object",
            "properties": {"ok": {"type": "boolean"}},
            "required": ["ok"],
            "additionalProperties": false
        });
        std::fs::write(&schema_path, serde_json::to_vec(&schema).unwrap()).unwrap();

        let mut child = Command::new(helper)
            .arg("mcp")
            .arg(&schema_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn nekos-acp-helper mcp");
        {
            let stdin = child.stdin.as_mut().unwrap();
            writeln!(
            stdin,
            "{}",
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}})
        )
        .unwrap();
            writeln!(
                stdin,
                "{}",
                json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}})
            )
            .unwrap();
            writeln!(
            stdin,
            "{}",
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"emit_result","arguments":{"ok":true}}})
        )
        .unwrap();
        }
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let lines: Vec<Value> = String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1]["result"]["tools"][0]["name"], "emit_result");
        assert_eq!(lines[1]["result"]["tools"][0]["inputSchema"], schema);
        assert_eq!(lines[2]["result"]["isError"], false);
    }
}

#[tokio::test]
async fn dropped_waiter_after_lease_delivery_does_not_leak_idle_eviction() {
    use std::task::{Context, Poll, Waker};

    let (dir, storage, session) = fixture().await;
    let capture = dir.path().join("undelivered-evidence");
    let control = ControlSpec {
        evidence_dir: Some(capture.clone()),
        ..Default::default()
    };
    let fake_cli = FakeCliFixture::new(FakeBackend::Antigravity, &control);
    let cli_env = crate::common::CliEnvironmentFixture::new(fake_cli.binary_string(), "antigravity");

    let pool = AntigravityTransport::new_pool(
        cli_env.prepared(),
        AntigravityPoolConfig {
            idle_evict: Duration::from_millis(180),
            init_timeout: Duration::from_secs(10),
        },
    )
    .unwrap();
    let policy = nekos_inference::ContextLimitPolicy::new(256_000, 0.8, 0.9).unwrap();
    let transport = Arc::new(
        AntigravityTransport::with_shared_pool(
            &pool,
            "gemini-4-neon-low".into(),
            "low".into(),
            policy,
        )
        .unwrap(),
    );
    let client = nekos_inference::InferenceClient::new(transport.clone(), storage);
    let lanes = client.runtime().open_session(&session).unwrap();
    let client = client.with_session(&lanes);

    let schema_a = json!({
        "type": "object",
        "properties": {"a": {"type": "string"}},
        "required": ["a"],
        "additionalProperties": false
    });

    // 1. Warm up Schema A so its pool slot is Ready with in_flight == 0.
    client
        .complete(StructuredRequest {
            logical_context: Some(context(&session, "att-1", "lane-a1")),
            options: CallOptions::default(),
            name: "a1".into(),
            instructions: "SYS".into(),
            input: "first".into(),
            schema: schema_a.clone(),
        })
        .await
        .unwrap();

    // 2. Poll create_ephemeral_fork on Schema A once: it sends PoolCommand::Acquire and suspends
    //    on its oneshot reply. Sleeping lets the pool actor deliver Ok(PoolLease) into the unread
    //    oneshot; dropping the future without polling again must still fire PoolLease::drop and
    //    release in_flight back to 0 so idle_evict can reclaim the process.
    let inv_a = nekos_inference::types::Invocation::new(StructuredRequest {
        logical_context: None,
        options: CallOptions::default(),
        name: "a2".into(),
        instructions: "SYS".into(),
        input: "second".into(),
        schema: schema_a.clone(),
    })
    .check()
    .unwrap();
    let mut undelivered = nekos_inference::IncrementalForkTransport::create_ephemeral_fork(
        transport.as_ref(),
        &inv_a,
        "dummy-base",
    );
    let mut cx = Context::from_waker(Waker::noop());
    assert!(
        matches!(undelivered.as_mut().poll(&mut cx), Poll::Pending),
        "acquire must suspend on oneshot reply on first poll"
    );
    tokio::time::sleep(Duration::from_millis(40)).await;
    drop(undelivered);

    // 3. After idle_evict elapses, Schema A's slot must be evicted and respawned with a fresh pid.
    tokio::time::sleep(Duration::from_millis(280)).await;
    client
        .complete(StructuredRequest {
            logical_context: Some(context(&session, "att-3", "lane-a3")),
            options: CallOptions::default(),
            name: "a3".into(),
            instructions: "SYS".into(),
            input: "third".into(),
            schema: schema_a,
        })
        .await
        .unwrap();

    lanes.close().await;
    transport.shutdown().await.unwrap();

    let rows = evidence(&capture);
    assert_eq!(rows.len(), 2);
    assert_ne!(
        rows[0]["pid"], rows[1]["pid"],
        "dropped undelivered lease must release in_flight so idle_evict can reclaim the process"
    );
}
