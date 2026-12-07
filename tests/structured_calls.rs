use nekos_inference::Error as InferenceError;
mod common;
use nekos::Result;
use nekos_inference::types::{StructuredClient, StructuredRequest};
use serde_json::{Value, json};

fn test_context_limit() -> nekos_inference::ContextLimitPolicy {
    nekos_inference::ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap()
}

fn request() -> StructuredRequest {
    StructuredRequest {
        logical_context: None,
        options: nekos_inference::types::CallOptions::default(),
        name: "new_call".into(),
        instructions: "instructions".into(),
        input: "input".into(),
        schema: json!({"type":"object","properties":{"greeting":{"type":"string"}},"required":["greeting"],"additionalProperties":false}),
    }
}

#[tokio::test]
async fn independent_call_uses_isolated_process_backend_sessions() -> Result<()> {
    use nekos_test_fakes::{ControlSpec, FakeBackend, FakeCliFixture, TurnControl};
    let control = ControlSpec {
        default_turn: TurnControl {
            response_override: Some(json!({"greeting": "hello"})),
            ..Default::default()
        },
        ..Default::default()
    };
    let agy_fixture = FakeCliFixture::new(FakeBackend::Antigravity, &control);
    let codex_fixture = FakeCliFixture::new(FakeBackend::Codex, &control);
    let claude_fixture = FakeCliFixture::new(FakeBackend::Claude, &control);
    let cli_environment_1 =
        crate::common::CliEnvironmentFixture::new(agy_fixture.binary_string(), "antigravity");
    let cli_environment_0 = crate::common::CliEnvironmentFixture::new(
        codex_fixture.binary_string(),
        "codex-app-server",
    );
    let cli_environment_2 =
        crate::common::CliEnvironmentFixture::new(claude_fixture.binary_string(), "claude-code");
    let storage = nekos_storage::Storage::open_in_memory().await?;
    let codex = nekos_inference::InferenceClient::new(
        std::sync::Arc::new(
            nekos_inference::backends::codex_app_server::CodexTransport::new(
                cli_environment_0.prepared(),
                "model".into(),
                "medium".into(),
                test_context_limit(),
            )?,
        ),
        storage.clone(),
    );
    let agy = nekos_inference::InferenceClient::new(
        std::sync::Arc::new(
            nekos_inference::backends::antigravity::AntigravityTransport::new(
                cli_environment_1.prepared(),
                "model".into(),
                "medium".into(),
                test_context_limit(),
            )?,
        ),
        storage.clone(),
    );
    let claude = nekos_inference::InferenceClient::new(
        std::sync::Arc::new(
            nekos_inference::backends::claude_code::ClaudeTransport::new(
                cli_environment_2.prepared(),
                "model".into(),
                "medium".into(),
                test_context_limit(),
            )?,
        ),
        storage,
    );
    let r = request();
    for client in [
        &codex as &dyn StructuredClient,
        &agy as &dyn StructuredClient,
        &claude as &dyn StructuredClient,
    ] {
        for _ in 0..2 {
            let output = r.decode::<Value, _>(client.complete(r.clone()).await?)?;
            assert_eq!(output.value["greeting"], "hello");
        }
    }
    Ok(())
}

#[tokio::test]
async fn unsupported_or_invalid_options_fail_before_process_io() -> Result<()> {
    use nekos_inference::backends::{
        antigravity::AntigravityTransport, claude_code::ClaudeTransport,
        codex_app_server::CodexTransport,
    };
    let dir = tempfile::tempdir()?;
    let bin = dir.path().join("bin-a.exe");
    std::fs::write(&bin, "a")?;
    let bin = bin.to_string_lossy().into_owned();
    let cli_environment_3 = crate::common::CliEnvironmentFixture::new(bin.clone(), "antigravity");
    let cli_environment_2 =
        crate::common::CliEnvironmentFixture::new(bin.clone(), "codex-app-server");
    let cli_environment_1 = crate::common::CliEnvironmentFixture::new(bin, "claude-code");
    let storage = nekos_storage::Storage::open_in_memory().await?;
    let codex = nekos_inference::InferenceClient::new(
        std::sync::Arc::new(CodexTransport::new(
            cli_environment_2.prepared(),
            "model".into(),
            "medium".into(),
            test_context_limit(),
        )?),
        storage.clone(),
    );
    let agy = nekos_inference::InferenceClient::new(
        std::sync::Arc::new(AntigravityTransport::new(
            cli_environment_3.prepared(),
            "model".into(),
            "medium".into(),
            test_context_limit(),
        )?),
        storage.clone(),
    );
    let claude = nekos_inference::InferenceClient::new(
        std::sync::Arc::new(ClaudeTransport::new(
            cli_environment_1.prepared(),
            "model".into(),
            "medium".into(),
            test_context_limit(),
        )?),
        storage,
    );
    for client in [
        &codex as &dyn StructuredClient,
        &agy as &dyn StructuredClient,
        &claude as &dyn StructuredClient,
    ] {
        let mut r = request();
        r.options.reasoning_effort = Some("   ".into());
        assert!(matches!(
            client.complete(r).await,
            Err(InferenceError::InvalidCallOptions(_))
        ));
    }
    for client in [
        &agy as &dyn StructuredClient,
        &claude as &dyn StructuredClient,
    ] {
        let mut r = request();
        r.options.reasoning_effort = Some("invalid-effort".into());
        assert!(matches!(
            client.complete(r).await,
            Err(InferenceError::InvalidCallOptions(_))
        ));
    }
    let mut history_req = request();
    let mut ctx = nekos_inference::LogicalContext::snapshot(history_req.input.clone(), None);
    ctx.kind = nekos_inference::ContextKind::History;
    history_req.logical_context = Some(ctx);
    assert!(matches!(
        codex.complete(history_req).await,
        Err(InferenceError::UnsupportedCallOption { .. })
    ));
    Ok(())
}

#[tokio::test]
async fn process_call_effort_and_developer_context_are_per_invocation() -> Result<()> {
    use nekos_test_fakes::{ControlSpec, FakeBackend, FakeCliFixture};
    let agy_fixture = FakeCliFixture::new(FakeBackend::Antigravity, &ControlSpec::default());
    let codex_fixture = FakeCliFixture::new(FakeBackend::Codex, &ControlSpec::default());
    let cli_environment_5 =
        crate::common::CliEnvironmentFixture::new(agy_fixture.binary_string(), "antigravity");
    let cli_environment_4 = crate::common::CliEnvironmentFixture::new(
        codex_fixture.binary_string(),
        "codex-app-server",
    );
    let dir = tempfile::tempdir()?;
    let storage = nekos_storage::Storage::open_in_memory().await?;
    let codex = nekos_inference::InferenceClient::new(
        std::sync::Arc::new(
            nekos_inference::backends::codex_app_server::CodexTransport::new(
                cli_environment_4.prepared(),
                "model".into(),
                "medium".into(),
                test_context_limit(),
            )?,
        ),
        storage.clone(),
    );
    let agy = nekos_inference::InferenceClient::new(
        std::sync::Arc::new(
            nekos_inference::backends::antigravity::AntigravityTransport::new(
                cli_environment_5.prepared(),
                "model".into(),
                "medium".into(),
                test_context_limit(),
            )?,
        ),
        storage,
    );
    for (index, (client, fixture)) in [
        (&codex as &dyn StructuredClient, &codex_fixture),
        (&agy as &dyn StructuredClient, &agy_fixture),
    ]
    .into_iter()
    .enumerate()
    {
        for (call_index, effort) in [Some("high"), None].into_iter().enumerate() {
            let evidence = dir.path().join(format!("{index}-{call_index}"));
            fixture.update_control(&ControlSpec {
                evidence_dir: Some(evidence.clone()),
                ..Default::default()
            });
            let mut r = request();
            r.instructions = "unique call instruction".into();
            r.options.reasoning_effort = effort.map(str::to_owned);
            client.complete(r.clone()).await?;
            let entry = std::fs::read_dir(evidence)?.next().unwrap()?;
            let captured: Value = serde_json::from_str(&std::fs::read_to_string(entry.path())?)?;
            let expected = effort.unwrap_or("medium");
            if index == 0 {
                assert_eq!(captured["turn"]["effort"], expected);
                assert_eq!(
                    captured["start"]["baseInstructions"],
                    "unique call instruction"
                );
                assert_eq!(
                    captured["start"]["developerInstructions"],
                    "Return only the structured result. No tools.\n\nEarlier messages in this thread contain already-synced committed history entries; keep them as cumulative background history. Each new [NEKOS_REQUEST] message appends any newly committed history entries plus the current request payload. Earlier [NEKOS_REQUEST] payloads and earlier assistant replies in this thread are obsolete—only the fixed reference data, cumulative committed history entries, and the latest [NEKOS_REQUEST] payload are authoritative for this response."
                );
            } else {
                let args = captured["args"].as_array().unwrap();
                assert_eq!(args[1], "acp");
                assert!(args.iter().any(|v| v == "--stdio"));
                assert!(
                    captured["system_prompt_append"]
                        .as_str()
                        .unwrap()
                        .contains("unique call instruction")
                );
                assert_eq!(captured["model"], "model");
                assert_eq!(captured["effort"], expected);
            }
        }
    }
    Ok(())
}
