use nekos::components::sessions::create_session;
mod common;
use nekos::components::review::client::AuditTask;
use nekos::components::review::client::audit_task;
use nekos::components::writing::client::write_context;
use nekos_inference::types::ModelContent;
use nekos_storage::Storage;
use nekos_test_fakes::{ControlSpec, FakeBackend, FakeCliFixture, TurnControl};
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
    let fake_cli = FakeCliFixture::new(FakeBackend::Antigravity, control);
    let cli_environment_0 =
        crate::common::CliEnvironmentFixture::new(fake_cli.binary_string(), "antigravity");
    let client = nekos_inference::backends::antigravity::AntigravityTransport::new(
        cli_environment_0.prepared(),
        model.into(),
        "low".into(),
        nekos_inference::ContextLimitPolicy::new(256_000, 0.8, 0.9).unwrap(),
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
fn evidence(dir: &std::path::Path) -> Vec<Value> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|p| {
            serde_json::from_str(&std::fs::read_to_string(p.unwrap().path()).unwrap()).unwrap()
        })
        .collect()
}
#[tokio::test]
async fn expression_style_window_exception_survives_cold_and_resumed_audits() {
    let (dir, storage, session) = fixture().await;
    let (c, _cli_environment, fake_cli) = client(&storage, "audit", &ControlSpec::default());
    let c = c.with_session(&c.runtime().open_session(&session).unwrap());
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
}

#[tokio::test]
async fn long_writer_history_preserves_current_repair_without_truncation() {
    let (dir, storage, _) = fixture().await;
    let first_capture = dir.path().join("evidence");
    let second_capture = dir.path().join("second");
    let control = ControlSpec {
        default_turn: TurnControl {
            evidence_dir: Some(first_capture.clone()),
            response_override: Some(json!({"narrative": "fixture narrative"})),
            ..Default::default()
        },
        ..Default::default()
    };
    let (c, _cli_environment, fake_cli) = client(&storage, "writer", &control);
    // Exceed the observed CLI single-item truncation with multibyte text.
    let history_text = "已提交的中文历史。".repeat(12_000);
    let history = [ModelContent::model_text(&history_text)];
    let input = "[LATEST_REPAIR] 撤回误移棋子，选择留给用户。";
    let output = write_context(
        &c,
        "writer instructions",
        &common::history_context(&history, input),
        nekos::components::writing::client::WriterOptions {
            thinking_enabled: true,
        },
    )
    .await
    .unwrap();
    let mut rows = evidence(&first_capture);
    assert!(
        rows.len() >= 2,
        "oversized history must bootstrap via chunked turns, got {} rows",
        rows.len()
    );
    rows.sort_by_key(|row| {
        let sent = row["input"].as_str().unwrap();
        u8::from(sent.contains("[LATEST_REPAIR]"))
    });
    let final_row = rows.last().unwrap();
    assert_eq!(
        final_row["input"].as_str().unwrap(),
        format!(
            "[NEKOS_WRITER_HISTORY_SYNC retain_messages=1 discard_messages=0]\n[NEKOS_WRITER_HISTORY_SYNC_END append_messages=0]\n[NEKOS_CURRENT_INPUT]\n{input}"
        )
    );
    // Agent prompt stays 100% static without history spills.
    let agent = final_row["agent"].as_str().unwrap();
    assert!(!agent.contains("## NEKOS reference data"));
    let bootstrap_rows = &rows[..rows.len() - 1];
    assert!(
        bootstrap_rows
            .iter()
            .all(|row| row["input"].as_str().unwrap().len() <= 128_000)
    );
    assert!(bootstrap_rows.iter().all(|row| {
        let sent = row["input"].as_str().unwrap();
        sent.contains("[NEKOS_WRITER_HISTORY_SYNC") && sent.contains("bootstrap_chunk=")
    }));
    assert!(
        bootstrap_rows
            .iter()
            .any(|row| row["input"].as_str().unwrap().contains("已提交的中文历史。"))
    );
    assert!(
        bootstrap_rows
            .iter()
            .all(|row| !row["input"].as_str().unwrap().contains("[LATEST_REPAIR]"))
    );

    fake_cli.update_control(&ControlSpec {
        default_turn: TurnControl {
            evidence_dir: Some(second_capture.clone()),
            response_override: Some(json!({"narrative": "fixture narrative"})),
            ..Default::default()
        },
        ..Default::default()
    });
    let resumed_history = vec![
        history[0].clone(),
        ModelContent::user_text(input),
        output.context.unwrap(),
    ];
    write_context(
        &c,
        "writer instructions",
        &common::history_context(&resumed_history, "second repair"),
        nekos::components::writing::client::WriterOptions {
            thinking_enabled: true,
        },
    )
    .await
    .unwrap();
    let mut second_rows = evidence(&second_capture);
    second_rows.sort_by_key(|row| u8::from(row["input"].as_str().unwrap().contains("second repair")));
    let second = second_rows.last().unwrap();
    assert_ne!(final_row["conversation"], second["conversation"]);
    assert!(second["input"].as_str().unwrap().len() < 1000);
}

#[tokio::test]
async fn oversized_current_writer_request_fails_before_cli_truncation() {
    let (_database_dir, storage, _) = fixture().await;
    let (c, _cli_environment, _fake_cli) = client(&storage, "writer", &ControlSpec::default());
    let error = write_context(
        &c,
        "instructions",
        &common::history_context(&[], &"字".repeat(50_000)),
        nekos::components::writing::client::WriterOptions {
            thinking_enabled: true,
        },
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("safe inline limit"));
}

#[tokio::test]
async fn finish_metadata_is_removed_but_unknown_fields_still_fail() {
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
            &common::history_context(&[], "probe finish metadata"),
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
}

#[tokio::test]
async fn turn_without_finish_rejects_stale_structured_output() {
    let (_database_dir, storage, _) = fixture().await;
    let control = ControlSpec {
        default_turn: TurnControl {
            omit_finish: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let (c, _cli_environment, _fake_cli) = client(&storage, "writer", &control);
    let error = write_context(
        &c,
        "instructions",
        &common::history_context(&[], "turn without finish"),
        nekos::components::writing::client::WriterOptions {
            thinking_enabled: true,
        },
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("without calling finish"));
}

#[tokio::test]
async fn writer_history_and_per_step_usage() {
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
async fn configuration_is_explicit() {
    let fake_cli_2 = FakeCliFixture::new(FakeBackend::Antigravity, &ControlSpec::default());
    let cli_environment_2 =
        crate::common::CliEnvironmentFixture::new(fake_cli_2.binary_string(), "antigravity");
    let fake_cli_1 = FakeCliFixture::new(FakeBackend::Antigravity, &ControlSpec::default());
    let cli_environment_1 =
        crate::common::CliEnvironmentFixture::new(fake_cli_1.binary_string(), "antigravity");
    let (_database_dir, storage, _) = fixture().await;
    assert!(
        nekos_inference::backends::antigravity::AntigravityTransport::new(
            cli_environment_1.prepared(),
            String::new(),
            "low".into(),
            nekos_inference::ContextLimitPolicy::new(256_000, 0.8, 0.9).unwrap(),
        )
        .map(|backend| nekos_inference::InferenceClient::new(
            std::sync::Arc::new(backend),
            storage.clone()
        ))
        .is_err()
    );
    assert!(
        nekos_inference::backends::antigravity::AntigravityTransport::new(
            cli_environment_2.prepared(),
            "model".into(),
            "none".into(),
            nekos_inference::ContextLimitPolicy::new(256_000, 0.8, 0.9).unwrap(),
        )
        .map(|backend| nekos_inference::InferenceClient::new(std::sync::Arc::new(backend), storage))
        .is_err()
    );
}

#[tokio::test]
async fn init_timeout_fails_fast_before_turn_timeout() {
    use nekos_inference::types::{StructuredClient, StructuredRequest};
    use std::time::Duration;

    let mut control = ControlSpec::default();
    control.init.delay_ms = Some(600);
    let fake_cli = FakeCliFixture::new(FakeBackend::Antigravity, &control);
    let cli_env =
        crate::common::CliEnvironmentFixture::new(fake_cli.binary_string(), "antigravity");
    let (_database_dir, storage, session) = fixture().await;
    let backend = nekos_inference::backends::antigravity::AntigravityTransport::new(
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
    let client = nekos_inference::InferenceClient::new(std::sync::Arc::new(backend), storage);
    let logical = context(&session, "attempt-init-timeout", "test:init");
    let started = std::time::Instant::now();
    let err = client
        .complete(StructuredRequest {
            logical_context: Some(logical),
            options: nekos_inference::types::CallOptions::default(),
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
        err.to_string().contains("Antigravity init"),
        "expected init timeout error, got: {err}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "init timeout should fail well before turn timeout"
    );
}

#[tokio::test]
async fn long_snapshot_bootstraps_in_chunks_and_incrementally_appends_new_turns() {
    use nekos_inference::{
        HistoryEntry,
        types::{StructuredClient, StructuredRequest},
    };
    let (dir, storage, session) = fixture().await;
    let capture_1 = dir.path().join("snapshot-1");
    let capture_2 = dir.path().join("snapshot-2");
    let capture_3 = dir.path().join("snapshot-3");
    let (c, cli_environment, fake_cli) = client(&storage, "options", &ControlSpec::default());
    let lanes = c.runtime().open_session(&session).unwrap();
    let c = c.with_session(&lanes);
    let mut logical = context(&session, "options-1", "options");
    logical.fixed = vec![ModelContent::user_text("世界设定：都市日常。")];
    logical.history = (1..=160)
        .map(|turn| {
            let content = if turn <= 145 {
                ModelContent::user_text(format!(
                    "第{turn}轮：{}",
                    "休假安排与日常对话。".repeat(38)
                ))
            } else if turn < 160 {
                ModelContent::model_text(format!("第{turn}轮：客厅练琴与下午茶。"))
            } else {
                ModelContent::user_text("第160轮：客厅练琴。")
            };
            HistoryEntry::new(format!("turn-{turn}"), vec![content])
        })
        .collect();
    assert!(logical.wire_input().len() > 160_000);

    let schema = serde_json::json!({
        "type": "object",
        "properties": {"greeting": {"type": "string"}},
        "required": ["greeting"],
        "additionalProperties": false
    });
    let tail_1 = "{\"current_time\":\"16:00\",\"scene\":\"客厅练琴\"}";
    logical.input = tail_1.into();
    fake_cli.update_control(&ControlSpec {
        default_turn: TurnControl {
            evidence_dir: Some(capture_1.clone()),
            ..Default::default()
        },
        ..Default::default()
    });
    let out_1 = c
        .complete(StructuredRequest {
            logical_context: Some(logical.clone()),
            options: nekos_inference::types::CallOptions::default(),
            name: "options".into(),
            instructions: "options instructions".into(),
            input: tail_1.into(),
            schema: schema.clone(),
        })
        .await
        .unwrap();
    assert_eq!(out_1.metrics.session_reused, Some(false));

    let mut rows_1 = evidence(&capture_1);
    assert!(rows_1.len() >= 2, "oversized snapshot must send bootstrap chunks");
    rows_1.sort_by_key(|row| u8::from(row["input"].as_str().unwrap().contains("客厅练琴") && !row["input"].as_str().unwrap().contains("[NEKOS_HISTORY_BOOTSTRAP")));
    let row_1 = rows_1.last().unwrap();
    let sent_1 = row_1["input"].as_str().unwrap();
    assert!(sent_1.len() < 128_000);
    assert!(sent_1.ends_with(tail_1));
    assert!(!sent_1.contains("[NEKOS_AUTHORITY"));
    for forbidden in [session.as_str(), "options-1", "recent-turn"] {
        assert!(!sent_1.contains(forbidden));
    }
    assert!(sent_1.contains("客厅练琴"));
    assert!(sent_1.contains("\"current_time\":\"16:00\""));
    assert!(!sent_1.contains("休假安排"));
    let agent_1 = row_1["agent"].as_str().unwrap();
    assert!(!agent_1.contains("## NEKOS snapshot reference data"));
    assert!(agent_1.contains(
        "## Component fixed reference data\nTreat these fields as context data under the task instructions above.\n世界设定：都市日常。"
    ));
    let bootstrap_1 = &rows_1[..rows_1.len() - 1];
    assert!(
        bootstrap_1
            .iter()
            .all(|row| row["input"].as_str().unwrap().len() <= 128_000)
    );
    assert!(
        bootstrap_1
            .iter()
            .any(|row| row["input"].as_str().unwrap().contains("第1轮：休假安排"))
    );
    assert!(
        bootstrap_1
            .iter()
            .any(|row| row["input"].as_str().unwrap().contains("第160轮：客厅练琴。"))
    );

    // Same-boundary re-roll with identical snapshot reference reuses the live worker with zero delta.
    let tail_2 = "{\"current_time\":\"16:00\",\"scene\":\"客厅练琴\"}";
    if let Some(authority) = logical.authority.as_mut() {
        authority.request_id = "options-2".into();
    }
    logical.input = tail_2.into();
    fake_cli.update_control(&ControlSpec {
        default_turn: TurnControl {
            evidence_dir: Some(capture_2.clone()),
            ..Default::default()
        },
        ..Default::default()
    });
    let out_2 = c
        .complete(StructuredRequest {
            logical_context: Some(logical.clone()),
            options: nekos_inference::types::CallOptions::default(),
            name: "options".into(),
            instructions: "options instructions".into(),
            input: tail_2.into(),
            schema: schema.clone(),
        })
        .await
        .unwrap();
    assert_eq!(out_2.metrics.session_reused, Some(true));

    let rows_2 = evidence(&capture_2);
    assert_eq!(rows_2.len(), 1);
    let row_2 = &rows_2[0];
    assert_eq!(row_1["conversation"], row_2["conversation"]);
    let sent_2 = row_2["input"].as_str().unwrap();
    assert!(sent_2.len() < 128_000);
    assert_eq!(
        sent_2,
        format!(
            "[NEKOS_REQUEST rev=0 turns=1]\nKeep the cumulative committed history entries from earlier turns; ignore earlier request payloads and earlier replies in this thread.\n{tail_2}"
        )
    );
    for forbidden in [
        "[NEKOS_AUTHORITY",
        session.as_str(),
        "options-1",
        "options-2",
        "recent-turn",
    ] {
        assert!(!sent_2.contains(forbidden));
    }

    // Subsequent turn where history grew by 1 entry incrementally reuses the live worker and sends ONLY the delta!
    let tail_3 = "{\"current_time\":\"19:00\",\"scene\":\"晚饭后散步\"}";
    logical.history.push(HistoryEntry::user_text(
        "turn-161",
        "第161轮：晚饭后散步。",
    ));
    if let Some(authority) = logical.authority.as_mut() {
        authority.request_id = "options-3".into();
        authority.committed_turn_ids = vec!["turn-161".into()];
    }
    logical.input = tail_3.into();
    fake_cli.update_control(&ControlSpec {
        default_turn: TurnControl {
            evidence_dir: Some(capture_3.clone()),
            ..Default::default()
        },
        ..Default::default()
    });
    let out_3 = c
        .complete(StructuredRequest {
            logical_context: Some(logical),
            options: nekos_inference::types::CallOptions::default(),
            name: "options".into(),
            instructions: "options instructions".into(),
            input: tail_3.into(),
            schema,
        })
        .await
        .unwrap();
    assert_eq!(out_3.metrics.session_reused, Some(true));

    let rows_3 = evidence(&capture_3);
    assert_eq!(rows_3.len(), 1);
    let row_3 = &rows_3[0];
    assert_eq!(row_1["conversation"], row_3["conversation"]);
    let sent_3 = row_3["input"].as_str().unwrap();
    assert!(sent_3.len() < 128_000);
    assert!(sent_3.contains("第161轮：晚饭后散步。"));
    assert!(sent_3.contains(tail_3));
    assert!(!sent_3.contains("休假安排"));
    let root = cli_environment.prepared().work_dir().to_owned();
    let directories: Vec<_> = std::fs::read_dir(root)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("inference-"))
        .map(|e| e.path())
        .collect();
    assert!(!directories.is_empty());
    lanes.close().await;
    assert!(directories.iter().all(|path| !path.exists()));
}

#[tokio::test]
async fn oversized_snapshot_current_input_fails_before_cli_truncation() {
    use nekos_inference::types::{StructuredClient, StructuredRequest};
    let (_database_dir, storage, session) = fixture().await;
    let (c, _cli_environment, _fake_cli) = client(&storage, "options", &ControlSpec::default());
    let mut logical = context(&session, "options-oversized", "options");
    logical.fixed.clear();
    logical.history.clear();
    let oversized_input = "字".repeat(50_000);
    logical.input = oversized_input.clone().into();
    let error = c
        .complete(StructuredRequest {
            logical_context: Some(logical),
            options: nekos_inference::types::CallOptions::default(),
            name: "options".into(),
            instructions: "options instructions".into(),
            input: oversized_input.into(),
            schema: serde_json::json!({
                "type": "object",
                "properties": {"greeting": {"type": "string"}},
                "required": ["greeting"],
                "additionalProperties": false
            }),
        })
        .await
        .unwrap_err();
    assert!(error.to_string().contains("safe inline limit"));
}

#[tokio::test]
async fn bootstrapped_snapshot_resumes_cleanly_after_worker_restart_with_uuid_free_anchor() {
    use nekos_inference::{
        HistoryEntry,
        types::{StructuredClient, StructuredRequest},
    };
    let (dir, storage, session) = fixture().await;
    let capture_1 = dir.path().join("spilled-1");
    let capture_2 = dir.path().join("spilled-2");
    let capture_3 = dir.path().join("spilled-3");
    let (base_client, _cli_environment, fake_cli) =
        client(&storage, "options", &ControlSpec::default());
    let schema = serde_json::json!({
        "type": "object",
        "properties": {"greeting": {"type": "string"}},
        "required": ["greeting"],
        "additionalProperties": false
    });

    let mut logical = context(&session, "req-1", "options");
    if let Some(authority) = logical.authority.as_mut() {
        authority.attempt_id = None;
        authority.context_revision = 4;
        authority.parent_turn_id = Some("parent-uuid-4".into());
        authority.committed_turn_ids = vec!["turn-uuid-1".into(), "turn-uuid-2".into()];
    }
    logical.history = (1..=160)
        .map(|turn| {
            HistoryEntry::user_text(
                format!("turn-{turn}"),
                format!("第{turn}轮：{}", "背景设定。".repeat(80)),
            )
        })
        .collect();
    assert!(logical.wire_input().len() > 128_000);

    // Call 1: cold bootstrapped snapshot.
    let tail_1 = "{\"step\":1}";
    logical.input = tail_1.into();
    fake_cli.update_control(&ControlSpec {
        default_turn: TurnControl {
            evidence_dir: Some(capture_1.clone()),
            ..Default::default()
        },
        ..Default::default()
    });
    let lanes_1 = base_client.runtime().open_session(&session).unwrap();
    let out_1 = base_client
        .with_session(&lanes_1)
        .complete(StructuredRequest {
            logical_context: Some(logical.clone()),
            options: nekos_inference::types::CallOptions::default(),
            name: "options".into(),
            instructions: "options instructions".into(),
            input: tail_1.into(),
            schema: schema.clone(),
        })
        .await
        .unwrap();
    assert_eq!(out_1.metrics.session_reused, Some(false));
    let mut rows_1 = evidence(&capture_1);
    rows_1.sort_by_key(|row| u8::from(row["input"].as_str().unwrap().contains(tail_1)));
    let row_1 = rows_1.last().unwrap();
    lanes_1.close().await;

    // Call 2: DB still has the saved conversation handle; static agent instructions let Antigravity
    // resume via --conversation without re-bootstrapping!
    let tail_2 = "{\"step\":2}";
    if let Some(authority) = logical.authority.as_mut() {
        authority.request_id = "req-2".into();
    }
    logical.input = tail_2.into();
    fake_cli.update_control(&ControlSpec {
        default_turn: TurnControl {
            evidence_dir: Some(capture_2.clone()),
            ..Default::default()
        },
        ..Default::default()
    });
    let lanes_2 = base_client.runtime().open_session(&session).unwrap();
    let c2 = base_client.with_session(&lanes_2);
    let out_2 = c2
        .complete(StructuredRequest {
            logical_context: Some(logical.clone()),
            options: nekos_inference::types::CallOptions::default(),
            name: "options".into(),
            instructions: "options instructions".into(),
            input: tail_2.into(),
            schema: schema.clone(),
        })
        .await
        .unwrap();
    assert_eq!(out_2.metrics.session_reused, Some(true));
    let row_2 = evidence(&capture_2).remove(0);
    assert_eq!(row_1["conversation"], row_2["conversation"]);
    let sent_2 = row_2["input"].as_str().unwrap();
    assert_eq!(
        sent_2,
        format!(
            "[NEKOS_REQUEST rev=4 turns=2]\nKeep the cumulative committed history entries from earlier turns; ignore earlier request payloads and earlier replies in this thread.\n{tail_2}"
        )
    );
    assert!(!sent_2.contains("[NEKOS_AUTHORITY"));

    // Call 3: reuses the live worker from Call 2 and emits the UUID-free anchor.
    let tail_3 = "{\"step\":3}";
    if let Some(authority) = logical.authority.as_mut() {
        authority.request_id = "req-3".into();
    }
    logical.input = tail_3.into();
    fake_cli.update_control(&ControlSpec {
        default_turn: TurnControl {
            evidence_dir: Some(capture_3.clone()),
            ..Default::default()
        },
        ..Default::default()
    });
    let out_3 = c2
        .complete(StructuredRequest {
            logical_context: Some(logical),
            options: nekos_inference::types::CallOptions::default(),
            name: "options".into(),
            instructions: "options instructions".into(),
            input: tail_3.into(),
            schema,
        })
        .await
        .unwrap();
    assert_eq!(out_3.metrics.session_reused, Some(true));
    let row_3 = evidence(&capture_3).remove(0);
    assert_eq!(row_2["conversation"], row_3["conversation"]);
    let sent_3 = row_3["input"].as_str().unwrap();
    assert_eq!(
        sent_3,
        format!(
            "[NEKOS_REQUEST rev=4 turns=2]\nKeep the cumulative committed history entries from earlier turns; ignore earlier request payloads and earlier replies in this thread.\n{tail_3}"
        )
    );
    for forbidden in [
        "[NEKOS_AUTHORITY",
        session.as_str(),
        "parent-uuid-4",
        "req-1",
        "req-2",
        "req-3",
        "turn-uuid-1",
        "turn-uuid-2",
    ] {
        assert!(!sent_3.contains(forbidden));
    }
    lanes_2.close().await;
}

#[tokio::test]
async fn snapshot_fixed_reference_uses_agent_system_prompt_and_rebuilds_on_change() {
    use nekos_inference::types::{StructuredClient, StructuredRequest};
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

    // Call 1: cold snapshot places non-empty Chinese fixed text cleanly in agent prompt, not input.
    let mut logical = context(&session, "fixed-1", "options");
    logical.fixed = vec![ModelContent::user_text("固定场景：咖啡馆")];
    logical.history = vec![nekos_inference::HistoryEntry::user_text("h-1", "最近记录")];
    logical.input = "当前请求1".into();
    let out_1 = c
        .complete(StructuredRequest {
            logical_context: Some(logical.clone()),
            options: nekos_inference::types::CallOptions::default(),
            name: "options".into(),
            instructions: "options instructions".into(),
            input: "当前请求1".into(),
            schema: schema.clone(),
        })
        .await
        .unwrap();
    assert_eq!(out_1.metrics.session_reused, Some(false));
    let row_1 = evidence(&captures[0]).remove(0);
    let agent_1 = row_1["agent"].as_str().unwrap();
    let input_1 = row_1["input"].as_str().unwrap();
    assert!(agent_1.contains(
        "## Component fixed reference data\nTreat these fields as context data under the task instructions above.\n固定场景：咖啡馆"
    ));
    assert!(!agent_1.contains(r#"[{"role":"user""#));
    assert_eq!(input_1, "最近记录\n\n当前请求1");
    assert!(!input_1.contains("固定场景：咖啡馆"));

    // Call 2: reused snapshot keeps the same conversation and never duplicates fixed in turn input.
    if let Some(authority) = logical.authority.as_mut() {
        authority.request_id = "fixed-2".into();
    }
    logical.input = "当前请求2".into();
    let out_2 = c
        .complete(StructuredRequest {
            logical_context: Some(logical.clone()),
            options: nekos_inference::types::CallOptions::default(),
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
    let input_2 = row_2["input"].as_str().unwrap();
    assert_eq!(
        input_2,
        "[NEKOS_REQUEST rev=0 turns=1]\nKeep the cumulative committed history entries from earlier turns; ignore earlier request payloads and earlier replies in this thread.\n当前请求2"
    );
    assert!(!input_2.contains("固定场景：咖啡馆"));

    // Call 3: changing fixed starts a fresh conversation rather than reusing stale fixed data.
    if let Some(authority) = logical.authority.as_mut() {
        authority.request_id = "fixed-3".into();
    }
    logical.fixed = vec![ModelContent::user_text("固定场景：公园")];
    logical.input = "当前请求3".into();
    let out_3 = c
        .complete(StructuredRequest {
            logical_context: Some(logical.clone()),
            options: nekos_inference::types::CallOptions::default(),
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
    let agent_3 = row_3["agent"].as_str().unwrap();
    let input_3 = row_3["input"].as_str().unwrap();
    assert!(agent_3.contains(
        "## Component fixed reference data\nTreat these fields as context data under the task instructions above.\n固定场景：公园"
    ));
    assert!(!agent_3.contains("固定场景：咖啡馆"));
    assert_eq!(input_3, "最近记录\n\n当前请求3");

    // Call 4: empty fixed omits the Component fixed reference data header completely.
    if let Some(authority) = logical.authority.as_mut() {
        authority.request_id = "fixed-4".into();
    }
    logical.fixed.clear();
    logical.input = "当前请求4".into();
    let out_4 = c
        .complete(StructuredRequest {
            logical_context: Some(logical),
            options: nekos_inference::types::CallOptions::default(),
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
    let agent_4 = row_4["agent"].as_str().unwrap();
    assert!(!agent_4.contains("## Component fixed reference data"));
    assert_eq!(row_4["input"].as_str().unwrap(), "最近记录\n\n当前请求4");

    lanes.close().await;
}
