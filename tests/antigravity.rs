use nekos::components::sessions::create_session;
mod common;
use nekos::components::review::client::AuditTask;
use nekos::components::review::client::audit_task;
use nekos::components::writing::client::write_context;
use nekos::inference::types::ModelContent;
use nekos::storage::Storage;
use serde_json::Value;
fn client(
    storage: &Storage,
    model: &str,
) -> (
    nekos::inference::InferenceClient,
    crate::common::CliEnvironmentFixture,
) {
    let cli_environment_0 = crate::common::CliEnvironmentFixture::new(
        env!("CARGO_BIN_EXE_fake_agy").into(),
        "antigravity",
    );
    let client = nekos::inference::backends::antigravity::AntigravityTransport::new(
        cli_environment_0.prepared(),
        model.into(),
        "low".into(),
    )
    .map(|backend| {
        nekos::inference::InferenceClient::new(std::sync::Arc::new(backend), Some(storage.clone()))
    })
    .unwrap();
    (client, cli_environment_0)
}
fn context(session: &str, attempt: &str, lane: &str) -> nekos::inference::LogicalContext {
    use nekos::inference::{
        Authority, ContextKind, InputBinding, LogicalContext, types::ModelContent,
    };
    LogicalContext {
        input_binding: InputBinding::Whole,
        kind: ContextKind::Snapshot,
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
        history: vec![ModelContent::user_text("history")],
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
    let (c, _cli_environment) = client(&storage, "audit");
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
        logical.input = nekos::inference::types::CallInput::Parts(vec![
            nekos::inference::types::InputPart::cached(&shared),
            nekos::inference::types::InputPart::text(format!("EVIDENCE={}", capture.display())),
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
        let request = format!("{} {}", rows[0]["input"], rows[0]["agent"]);
        assert!(request.contains("recent-turn"));
        assert!(request.contains("independent per-rule speech window"));
        assert!(request.contains("do not expand any character audit's authority"));
        assert!(request.contains("旧发言"));
    }
}

#[tokio::test]
async fn long_writer_history_preserves_current_repair_without_truncation() {
    let (dir, storage, _) = fixture().await;
    let (c, _cli_environment) = client(&storage, "writer");
    // Exceed the observed CLI single-item truncation with multibyte text.
    let history_text = "已提交的中文历史。".repeat(12_000);
    let history = [ModelContent::model_text(&history_text)];
    let input = format!(
        "[LATEST_REPAIR] 撤回误移棋子，选择留给用户。\nEVIDENCE={}",
        dir.path().join("evidence").display()
    );
    let output = write_context(
        &c,
        "writer instructions",
        &common::history_context(&history, &input),
        nekos::components::writing::client::WriterOptions {
            thinking_enabled: true,
        },
    )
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
    let reference = agent.split("## NEKOS reference data").nth(1).unwrap();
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
    write_context(
        &c,
        "writer instructions",
        &common::history_context(
            &resumed_history,
            &format!("EVIDENCE={}\nsecond repair", capture.display()),
        ),
        nekos::components::writing::client::WriterOptions {
            thinking_enabled: true,
        },
    )
    .await
    .unwrap();
    let second = evidence(&capture).remove(0);
    assert_ne!(row["conversation"], second["conversation"]);
    assert!(second["input"].as_str().unwrap().len() < 1000);
}

#[tokio::test]
async fn oversized_current_writer_request_fails_before_cli_truncation() {
    let (_, storage, _) = fixture().await;
    let (c, _cli_environment) = client(&storage, "writer");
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
    let (_, storage, _) = fixture().await;
    let (c, _cli_environment) = client(&storage, "writer");
    for extra in [false, true] {
        let input = if extra {
            "PROBE_FINISH_METADATA PROBE_EXTRA_FIELD"
        } else {
            "PROBE_FINISH_METADATA"
        };
        let result = write_context(
            &c,
            "instructions",
            &common::history_context(&[], input),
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
    let (_, storage, _) = fixture().await;
    let (c, _cli_environment) = client(&storage, "writer");
    let error = write_context(
        &c,
        "instructions",
        &common::history_context(&[], "PROBE_NO_FINISH"),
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
    let (c, _cli_environment) = client(&storage, "writer");
    let history = [
        ModelContent::user_text("committed user"),
        ModelContent::model_text("committed final"),
    ];
    let input = format!(
        "revision candidate\nEVIDENCE={}",
        dir.path().join("evidence").display()
    );
    let a = write_context(
        &c,
        "writer instructions: 不得调用工具。",
        &common::history_context(&history, &input),
        nekos::components::writing::client::WriterOptions {
            thinking_enabled: true,
        },
    )
    .await
    .unwrap();
    let b = write_context(
        &c,
        "writer instructions",
        &common::history_context(&history, &input),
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
async fn configuration_is_explicit() {
    let cli_environment_2 = crate::common::CliEnvironmentFixture::new(
        env!("CARGO_BIN_EXE_fake_agy").into(),
        "antigravity",
    );
    let cli_environment_1 = crate::common::CliEnvironmentFixture::new(
        env!("CARGO_BIN_EXE_fake_agy").into(),
        "antigravity",
    );
    let (_, storage, _) = fixture().await;
    assert!(
        nekos::inference::backends::antigravity::AntigravityTransport::new(
            cli_environment_1.prepared(),
            String::new(),
            "low".into()
        )
        .map(|backend| nekos::inference::InferenceClient::new(
            std::sync::Arc::new(backend),
            Some(storage.clone())
        ))
        .is_err()
    );
    assert!(
        nekos::inference::backends::antigravity::AntigravityTransport::new(
            cli_environment_2.prepared(),
            "model".into(),
            "none".into()
        )
        .map(|backend| nekos::inference::InferenceClient::new(
            std::sync::Arc::new(backend),
            Some(storage)
        ))
        .is_err()
    );
}

#[tokio::test]
async fn long_snapshot_spills_history_to_agent_and_preserves_tail_input_without_truncation() {
    use nekos::inference::types::{StructuredClient, StructuredRequest};
    let (dir, storage, session) = fixture().await;
    let (c, _cli_environment) = client(&storage, "options");
    let mut logical = context(&session, "options-1", "options");
    logical.fixed = vec![ModelContent::user_text("世界设定：都市日常。")];
    logical.history = (1..=160)
        .map(|turn| {
            if turn <= 145 {
                ModelContent::user_text(format!(
                    "第{turn}轮：{}",
                    "休假安排与日常对话。".repeat(38)
                ))
            } else if turn < 160 {
                ModelContent::model_text(format!("第{turn}轮：客厅练琴与下午茶。"))
            } else {
                ModelContent::user_text("第160轮：客厅练琴。")
            }
        })
        .collect();
    assert!(logical.wire_input().len() > 160_000);

    let schema = serde_json::json!({
        "type": "object",
        "properties": {"greeting": {"type": "string"}},
        "required": ["greeting"],
        "additionalProperties": false
    });
    let capture_1 = dir.path().join("snapshot-1");
    let tail_1 = format!(
        "{{\"current_time\":\"16:00\",\"scene\":\"客厅练琴\"}}\nEVIDENCE={}",
        capture_1.display()
    );
    logical.input = tail_1.clone().into();
    c.complete(StructuredRequest {
        logical_context: Some(logical.clone()),
        options: nekos::inference::types::CallOptions::default(),
        name: "options".into(),
        instructions: "options instructions".into(),
        input: tail_1.into(),
        schema: schema.clone(),
    })
    .await
    .unwrap();

    let row_1 = evidence(&capture_1).remove(0);
    let sent_1 = row_1["input"].as_str().unwrap();
    assert!(sent_1.len() < 128_000);
    assert!(sent_1.contains("[NEKOS_AUTHORITY"));
    assert!(sent_1.contains("客厅练琴"));
    assert!(sent_1.contains("EVIDENCE="));
    assert!(!sent_1.contains("休假安排"));
    let agent_1 = row_1["agent"].as_str().unwrap();
    assert!(agent_1.contains("## NEKOS snapshot reference data"));
    assert!(agent_1.contains("世界设定：都市日常。"));
    assert!(agent_1.contains("第1轮：休假安排"));
    assert!(agent_1.contains("第160轮：客厅练琴。"));

    // Same-boundary re-roll with identical snapshot reference reuses the live worker.
    let capture_2 = dir.path().join("snapshot-2");
    let tail_2 = format!(
        "{{\"current_time\":\"16:00\",\"scene\":\"客厅练琴\"}}\nEVIDENCE={}",
        capture_2.display()
    );
    if let Some(authority) = logical.authority.as_mut() {
        authority.request_id = "options-2".into();
    }
    logical.input = tail_2.clone().into();
    c.complete(StructuredRequest {
        logical_context: Some(logical.clone()),
        options: nekos::inference::types::CallOptions::default(),
        name: "options".into(),
        instructions: "options instructions".into(),
        input: tail_2.into(),
        schema: schema.clone(),
    })
    .await
    .unwrap();

    let row_2 = evidence(&capture_2).remove(0);
    assert_eq!(row_1["conversation"], row_2["conversation"]);
    let sent_2 = row_2["input"].as_str().unwrap();
    assert!(sent_2.len() < 128_000);
    assert!(sent_2.contains("EVIDENCE="));
    assert!(sent_2.contains("客厅练琴"));

    // Subsequent turn where history grew by 1 turn must start a fresh conversation with updated agent data.
    let capture_3 = dir.path().join("snapshot-3");
    let tail_3 = format!(
        "{{\"current_time\":\"19:00\",\"scene\":\"晚饭后散步\"}}\nEVIDENCE={}",
        capture_3.display()
    );
    logical
        .history
        .push(ModelContent::user_text("第161轮：晚饭后散步。"));
    if let Some(authority) = logical.authority.as_mut() {
        authority.attempt_id = Some("options-3".into());
        authority.request_id = "options-3".into();
        authority.committed_turn_ids = vec!["turn-161".into()];
    }
    logical.input = tail_3.clone().into();
    c.complete(StructuredRequest {
        logical_context: Some(logical),
        options: nekos::inference::types::CallOptions::default(),
        name: "options".into(),
        instructions: "options instructions".into(),
        input: tail_3.into(),
        schema,
    })
    .await
    .unwrap();

    let row_3 = evidence(&capture_3).remove(0);
    assert_ne!(row_1["conversation"], row_3["conversation"]);
    let sent_3 = row_3["input"].as_str().unwrap();
    assert!(sent_3.len() < 128_000);
    assert!(!sent_3.contains("休假安排"));
    let agent_3 = row_3["agent"].as_str().unwrap();
    assert!(agent_3.contains("## NEKOS snapshot reference data"));
    assert!(agent_3.contains("第161轮：晚饭后散步。"));
}

#[tokio::test]
async fn oversized_snapshot_current_input_fails_before_cli_truncation() {
    use nekos::inference::types::{StructuredClient, StructuredRequest};
    let (_, storage, session) = fixture().await;
    let (c, _cli_environment) = client(&storage, "options");
    let mut logical = context(&session, "options-oversized", "options");
    logical.fixed.clear();
    logical.history.clear();
    let oversized_input = "字".repeat(50_000);
    logical.input = oversized_input.clone().into();
    let error = c
        .complete(StructuredRequest {
            logical_context: Some(logical),
            options: nekos::inference::types::CallOptions::default(),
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
