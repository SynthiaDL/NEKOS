use nekos_inference::Error as InferenceError;
mod common;
use nekos::Result;
use nekos_inference::{
    backends::http::{GeminiClient, OpenAiClient},
    types::{StructuredClient, StructuredRequest},
};
use serde_json::{Value, json};
fn mock_http_many(responses: Vec<Value>) -> (String, std::thread::JoinHandle<Vec<Value>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        let mut requests = Vec::new();
        for response in responses {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(std::time::Duration::from_secs(10)))
                .unwrap();
            let mut bytes = Vec::new();
            let mut chunk = [0; 4096];
            let (offset, length) = loop {
                let n = socket.read(&mut chunk).unwrap();
                assert!(n > 0);
                bytes.extend_from_slice(&chunk[..n]);
                if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                    let header = String::from_utf8_lossy(&bytes[..end]);
                    let length = header
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|s| s.trim().parse::<usize>().unwrap())
                        })
                        .unwrap();
                    break (end + 4, length);
                }
            };
            while bytes.len() < offset + length {
                let n = socket.read(&mut chunk).unwrap();
                assert!(n > 0);
                bytes.extend_from_slice(&chunk[..n]);
            }
            let request = serde_json::from_slice(&bytes[offset..offset + length]).unwrap();
            let body = response.to_string();
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
            requests.push(request);
        }
        requests
    });
    (url, handle)
}
fn mock_http(response: Value) -> (String, std::thread::JoinHandle<Value>) {
    let (url, requests) = mock_http_many(vec![response]);
    (
        url,
        std::thread::spawn(move || requests.join().unwrap().pop().unwrap()),
    )
}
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
async fn independent_call_contract_reaches_each_http_backend() -> Result<()> {
    let r = request();
    let text = r#"{"greeting":"hello"}"#;
    let (url, captured) = mock_http(
        json!({"status":"completed","output":[{"content":[{"type":"output_text","text":text}]}],"usage":{"input_tokens":10,"output_tokens":5,"total_tokens":15}}),
    );
    let client = OpenAiClient::new(
        "fake".into(),
        &url,
        "model".into(),
        1,
        "medium".into(),
        nekos_inference::backends::http::NetworkSettings::new(None).unwrap(),
        test_context_limit(),
    )?;
    let output = r.decode::<Value, _>(client.complete(r.clone()).await?)?;
    assert_eq!(output.value["greeting"], "hello");
    assert_eq!(
        captured.join().unwrap()["text"]["format"]["schema"]["properties"],
        r.schema["properties"]
    );
    let (url, captured) = mock_http(
        json!({"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[{"text":text}]}}],"usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":5,"totalTokenCount":15}}),
    );
    let client = GeminiClient::new_with_network(
        "fake".into(),
        &url,
        "gemini-2.5-flash",
        1,
        nekos_inference::backends::http::NetworkSettings::new(None).unwrap(),
        None,
        test_context_limit(),
    )?
    .with_thinking(false);
    assert_eq!(
        r.decode::<Value, _>(client.complete(r.clone()).await?)?
            .value["greeting"],
        "hello"
    );
    assert_eq!(
        captured.join().unwrap()["generationConfig"]["responseJsonSchema"]["properties"],
        r.schema["properties"]
    );
    let (url, captured) = mock_http(
        json!({"choices":[{"finish_reason":"stop","message":{"content":text}}],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}),
    );
    let client = OpenAiClient::new(
        "fake".into(),
        &url,
        "model".into(),
        1,
        "none".into(),
        nekos_inference::backends::http::NetworkSettings::new(None).unwrap(),
        test_context_limit(),
    )?
    .with_openrouter_provider("io-net".into())?;
    assert_eq!(
        r.decode::<Value, _>(client.complete(r.clone()).await?)?
            .value["greeting"],
        "hello"
    );
    let captured = captured.join().unwrap();
    assert_eq!(captured["provider"]["only"], json!(["io-net"]));
    assert!(
        captured["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("greeting")
    );
    Ok(())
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
    let cli_environment_1 =
        crate::common::CliEnvironmentFixture::new(agy_fixture.binary_string(), "antigravity");
    let cli_environment_0 = crate::common::CliEnvironmentFixture::new(
        codex_fixture.binary_string(),
        "codex-app-server",
    );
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
        storage,
    );
    let r = request();
    for client in [
        &codex as &dyn StructuredClient,
        &agy as &dyn StructuredClient,
    ] {
        for _ in 0..2 {
            let output = r.decode::<Value, _>(client.complete(r.clone()).await?)?;
            assert_eq!(output.value["greeting"], "hello");
        }
    }
    Ok(())
}

fn openai_response() -> Value {
    json!({"status":"completed","output":[{"content":[{"type":"output_text","text":"{\"greeting\":\"hello\"}"}]}]})
}
#[tokio::test]
async fn per_call_openai_options_do_not_mutate_client_defaults() -> Result<()> {
    use nekos_inference::types::{CallInput, CallOptions, InputPart};
    let (url, captured) = mock_http_many(vec![openai_response(), openai_response()]);
    let client = OpenAiClient::new(
        "fake".into(),
        &url,
        "model".into(),
        1,
        "medium".into(),
        nekos_inference::backends::http::NetworkSettings::new(None).unwrap(),
        test_context_limit(),
    )?;
    let mut r = request();
    r.instructions = "independent call instruction".into();
    r.input = CallInput::Parts(vec![
        InputPart::cached("stable context"),
        InputPart::text("question"),
    ]);
    r.options = CallOptions {
        reasoning_effort: Some("high".into()),
        max_output_tokens: Some(1024),
        cache_key: Some("separate-cache-key".into()),
        ..Default::default()
    };
    client.complete(r.clone()).await?;
    client.complete(request()).await?;
    let calls = captured.join().unwrap();
    assert_eq!(calls[0]["reasoning"]["effort"], "high");
    assert_eq!(calls[0]["max_output_tokens"], 1024);
    assert_eq!(calls[0]["prompt_cache_key"], "separate-cache-key");
    assert_eq!(calls[0]["instructions"], "independent call instruction");
    assert_eq!(calls[0]["input"].as_array().unwrap().len(), 1);
    assert_eq!(calls[0]["input"][0]["content"][0]["text"], "stable context");
    assert!(
        calls[0]["input"][0]["content"][0]
            .get("prompt_cache_breakpoint")
            .is_some()
    );
    assert_eq!(calls[1]["reasoning"]["effort"], "medium");
    assert!(calls[1].get("max_output_tokens").is_none());
    assert!(calls[1].get("prompt_cache_key").is_none());
    assert_eq!(calls[1]["input"][0]["content"].as_array().unwrap().len(), 1);
    assert_eq!(calls[1]["input"][0]["content"][0]["text"], "input");
    Ok(())
}
#[tokio::test]
async fn per_call_gemini_options_do_not_mutate_client_defaults() -> Result<()> {
    let response = json!({"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[{"text":"{\"greeting\":\"hello\"}","thoughtSignature":"opaque"}]}}]});
    let (url, captured) = mock_http_many(vec![response.clone(), response]);
    let client = GeminiClient::new_with_network(
        "fake".into(),
        &url,
        "gemini-2.5-flash",
        1,
        nekos_inference::backends::http::NetworkSettings::new(None).unwrap(),
        None,
        test_context_limit(),
    )?
    .with_thinking(false);
    let mut r = request();
    r.options.thinking_enabled = Some(true);
    r.options.max_output_tokens = Some(512);
    r.instructions = "call-specific constraints".into();
    client.complete(r.clone()).await?;
    client.complete(request()).await?;
    let calls = captured.join().unwrap();
    assert_eq!(calls[0]["generationConfig"]["maxOutputTokens"], 512);
    assert!(
        calls[0]["generationConfig"]["thinkingConfig"]
            .get("thinkingBudget")
            .is_none()
    );
    assert!(
        calls[0]["systemInstruction"]["parts"][0]["text"]
            .as_str()
            .unwrap()
            .contains("call-specific constraints")
    );
    assert_eq!(
        calls[1]["generationConfig"]["thinkingConfig"]["thinkingBudget"],
        0
    );
    assert!(
        calls[1]["generationConfig"]
            .get("maxOutputTokens")
            .is_none()
    );
    Ok(())
}
#[tokio::test]
async fn openrouter_call_options_and_arbitrary_output_contract_reach_transport() -> Result<()> {
    let (url, captured) = mock_http(
        json!({"choices":[{"finish_reason":"stop","message":{"content":"{\"answer\":\"hello\"}"}}]}),
    );
    let client = nekos_inference::backends::http::OpenAiClient::new(
        "fake".into(),
        &url,
        "model".into(),
        1,
        "medium".into(),
        nekos_inference::backends::http::NetworkSettings::new(None).unwrap(),
        test_context_limit(),
    )
    .and_then(|client| client.with_openrouter_provider("io-net".into()))?;
    let mut r = request();
    r.schema = json!({"type":"object","properties":{"answer":{"type":"string"}},"required":["answer"],"additionalProperties":false});
    r.options.max_output_tokens = Some(512);
    r.options.thinking_enabled = Some(false);
    r.instructions = "call-specific context".into();
    let output = r.decode::<Value, _>(client.complete(r.clone()).await?)?;
    assert_eq!(output.value["answer"], "hello");
    let call = captured.join().unwrap();
    assert_eq!(call["max_tokens"], 512);
    assert_eq!(call["reasoning"]["enabled"], false);
    assert_eq!(call["messages"].as_array().unwrap().len(), 2);
    assert!(
        call["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("call-specific context")
    );
    assert!(
        !call["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("Do not use `answer`")
    );
    Ok(())
}
#[tokio::test]
async fn unsupported_or_invalid_options_fail_before_network_or_process_io() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let bin = dir.path().join("bin-a.exe");
    std::fs::write(&bin, "a")?;
    let bin = bin.to_string_lossy().into_owned();
    let cli_environment_3 = crate::common::CliEnvironmentFixture::new(bin.clone(), "antigravity");
    let cli_environment_2 = crate::common::CliEnvironmentFixture::new(bin, "codex-app-server");
    use nekos_inference::backends::{
        antigravity::AntigravityTransport, codex_app_server::CodexTransport,
    };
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
        storage,
    );
    let gemini = GeminiClient::new_with_network(
        "fake".into(),
        "http://127.0.0.1:1",
        "model",
        1,
        nekos_inference::backends::http::NetworkSettings::new(None).unwrap(),
        None,
        test_context_limit(),
    )?;
    let router = nekos_inference::backends::http::OpenAiClient::new(
        "fake".into(),
        "http://127.0.0.1:1",
        "model".into(),
        1,
        "medium".into(),
        nekos_inference::backends::http::NetworkSettings::new(None).unwrap(),
        test_context_limit(),
    )
    .and_then(|client| client.with_openrouter_provider("io-net".into()))?;
    for client in [
        &codex as &dyn StructuredClient,
        &agy as &dyn StructuredClient,
    ] {
        let mut r = request();
        r.options.max_output_tokens = Some(1024);
        assert!(matches!(
            client.complete(r.clone()).await,
            Err(InferenceError::UnsupportedCallOption { .. })
        ));
        r.options.max_output_tokens = None;
        r.options.thinking_enabled = Some(false);
        assert!(matches!(
            client.complete(r.clone()).await,
            Err(InferenceError::UnsupportedCallOption { .. })
        ));
    }
    let mut r = request();
    r.options.reasoning_effort = Some("high".into());
    assert!(matches!(
        gemini.complete(r.clone()).await,
        Err(InferenceError::UnsupportedCallOption { .. })
    ));
    r.options.reasoning_effort = None;
    r.options.cache_key = Some("explicit-key".into());
    assert!(matches!(
        router.complete(r.clone()).await,
        Err(InferenceError::UnsupportedCallOption { .. })
    ));
    r.options.max_output_tokens = Some(0);
    assert!(matches!(
        gemini.complete(r.clone()).await,
        Err(InferenceError::InvalidCallOptions(_))
    ));
    r.options.max_output_tokens = None;
    r.options.thinking_enabled = Some(false);
    r.options.reasoning_effort = Some("high".into());
    assert!(matches!(
        codex.complete(r.clone()).await,
        Err(InferenceError::InvalidCallOptions(_))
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
                let position = args.iter().position(|v| v == "--effort").unwrap();
                assert_eq!(args[position + 1], expected);
                assert!(
                    captured["agent"]
                        .as_str()
                        .unwrap()
                        .contains("unique call instruction")
                );
                assert!(!args.iter().any(|v| v == "--conversation"));
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn gemini_writing_preserves_native_history_and_uses_writer_schema() -> Result<()> {
    let response = |text: &str| json!({"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[{"thought":true,"text":"private reasoning"},{"text":text,"thoughtSignature":"opaque-signature"}]}}]});
    let (url, captured) = mock_http_many(vec![
        response(r#"{"narrative":"draft"}"#),
        response(r#"{"narrative":"revision"}"#),
    ]);
    let storage = nekos_storage::Storage::open_in_memory().await?;
    let writer = nekos_inference::backends::http::GeminiClient::new_with_network(
        "fake".into(),
        &url,
        "gemini-2.5-flash",
        1,
        nekos_inference::backends::http::NetworkSettings::new(None).unwrap(),
        None,
        test_context_limit(),
    )
    .map(|backend| nekos_inference::InferenceClient::new(std::sync::Arc::new(backend), storage))?;
    let first = nekos::components::writing::client::write_context(
        &writer,
        "writer instructions",
        &common::history_context(&[], "input"),
        nekos::components::writing::client::WriterOptions {
            thinking_enabled: true,
        },
    )
    .await?;
    let history = first.context.unwrap();
    assert_eq!(history.parts[1]["thoughtSignature"], "opaque-signature");
    assert_eq!(first.value.narrative, "draft");
    let second = nekos::components::writing::client::write_context(
        &writer,
        "writer instructions",
        &common::history_context(&[history], "revision request"),
        nekos::components::writing::client::WriterOptions {
            thinking_enabled: false,
        },
    )
    .await?;
    assert_eq!(second.value.narrative, "revision");
    let calls = captured.join().unwrap();
    assert!(
        calls[0]["generationConfig"]["responseJsonSchema"]["properties"]
            .get("options")
            .is_none()
    );
    assert!(
        calls[1]["generationConfig"]["responseJsonSchema"]["properties"]
            .get("options")
            .is_none()
    );
    assert!(
        calls[1]["generationConfig"]["responseJsonSchema"]["properties"]
            .get("narrative")
            .is_some()
    );
    assert_eq!(
        calls[1]["contents"][0]["parts"][1]["thoughtSignature"],
        "opaque-signature"
    );
    assert!(calls[1].get("cachedContent").is_none());
    assert!(calls[1].get("systemInstruction").is_some());
    Ok(())
}

#[tokio::test]
async fn configured_thinking_defaults_reach_every_http_backend() -> Result<()> {
    use nekos_inference::types::{CallOptions, ConfiguredClient};
    use std::sync::Arc;
    for backend in ["openai", "gemini", "openrouter"] {
        for thinking in [None, Some(false), Some(true)] {
            let response = match backend {
                "gemini" => {
                    json!({"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[{"text":"{\"greeting\":\"hello\"}"}]}}]})
                }
                "openrouter" => {
                    json!({"choices":[{"finish_reason":"stop","message":{"content":"{\"greeting\":\"hello\"}"}}]})
                }
                _ => openai_response(),
            };
            let (url, captured) = mock_http(response);
            let inner: Arc<dyn StructuredClient> = match backend {
                "gemini" => Arc::new(GeminiClient::new_with_network(
                    "fake".into(),
                    &url,
                    "gemini-2.5-flash",
                    1,
                    nekos_inference::backends::http::NetworkSettings::new(None).unwrap(),
                    None,
                    test_context_limit(),
                )?),
                "openrouter" => Arc::new(
                    OpenAiClient::new(
                        "fake".into(),
                        &url,
                        "model".into(),
                        1,
                        "medium".into(),
                        nekos_inference::backends::http::NetworkSettings::new(None).unwrap(),
                        test_context_limit(),
                    )
                    .and_then(|client| client.with_openrouter_provider("provider".into()))?,
                ),
                _ => Arc::new(OpenAiClient::new(
                    "fake".into(),
                    &url,
                    "model".into(),
                    1,
                    "medium".into(),
                    nekos_inference::backends::http::NetworkSettings::new(None).unwrap(),
                    test_context_limit(),
                )?),
            };
            let client = ConfiguredClient::new(
                common::TestPlanningClient(inner),
                CallOptions {
                    thinking_enabled: thinking,
                    ..Default::default()
                },
            );
            client.complete(request()).await?;
            let wire = captured.join().unwrap();
            match backend {
                "gemini" if thinking == Some(true) => assert!(
                    wire["generationConfig"]["thinkingConfig"]
                        .get("thinkingBudget")
                        .is_none()
                ),
                "gemini" => assert_eq!(
                    wire["generationConfig"]["thinkingConfig"]["thinkingBudget"],
                    0
                ),
                "openrouter" if thinking == Some(false) => {
                    assert_eq!(wire["reasoning"]["enabled"], false);
                }
                "openrouter" => assert_eq!(wire["reasoning"]["effort"], "medium"),
                _ => assert_eq!(
                    wire["reasoning"]["effort"],
                    if thinking == Some(false) {
                        "none"
                    } else {
                        "medium"
                    }
                ),
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn logical_http_execution_preserves_fields_and_leaves_schema_repair_to_component()
-> Result<()> {
    use std::sync::Arc;
    let (url, captured) = mock_http(
        json!({"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[{"text":"{\"wrong\":1}"}]}}]}),
    );
    let backend = GeminiClient::new_with_network(
        "fake".into(),
        &url,
        "fixture",
        1,
        nekos_inference::backends::http::NetworkSettings::new(None).unwrap(),
        None,
        test_context_limit(),
    )?;
    let dir = tempfile::tempdir().unwrap();
    let client = nekos_inference::InferenceClient::new(
        Arc::new(backend),
        nekos_storage::Storage::open(dir.path().join("db")).await?,
    );
    let mut r = request();
    r.input = json!({"question":"CURRENT INPUT"}).to_string().into();
    let mut logical = nekos_inference::LogicalContext::snapshot(r.input.clone(), None);
    logical.fixed = vec![nekos_inference::types::ModelContent::user_text(
        "## scene\n\nFIXED SCENE",
    )];
    logical.history = vec![nekos_inference::HistoryEntry::user_text(
        "turn-3",
        "### Turn 3 | 时间：2026-09-03T12:00:00Z\n\n用户：\n\n场景：\nSELECTED ONLY",
    )];
    r.logical_context = Some(logical);
    let output = client.complete(r.clone()).await?;
    assert!(
        r.decode::<Value, _>(output).is_err(),
        "component must still receive malformed-shape JSON to perform its existing repair"
    );
    let body = captured.join().unwrap().to_string();
    assert!(body.contains("## scene"));
    assert!(body.contains("FIXED SCENE"));
    assert!(body.contains("### Turn 3"));
    assert!(body.contains("SELECTED ONLY"));
    assert!(body.contains("CURRENT INPUT"));
    assert!(!body.contains("FIXED REQUEST FIELDS"));
    assert!(!body.contains("SELECTED COMMITTED HISTORY"));
    Ok(())
}

#[tokio::test]
async fn openai_responses_uses_task_owned_review_contracts() -> Result<()> {
    use nekos::components::review::client::{AuditTask, audit_task, verify_context};
    use nekos_inference::InferenceClient;
    use std::sync::Arc;
    for conclusion in [false, true] {
        for task in [
            AuditTask::General,
            AuditTask::Character,
            AuditTask::Continuity,
        ] {
            let mut payload =
                json!({"requires_revision":conclusion,"review":"checked","proposal_rejections":[]});
            if task == AuditTask::Continuity {
                payload["elapsed_minutes"] = json!(0);
            }
            let (url, captured) = mock_http(
                json!({"status":"completed","output":[{"content":[{"type":"output_text","text":payload.to_string()}]}],"usage":{"input_tokens":10,"output_tokens":5,"total_tokens":15}}),
            );
            let storage = nekos_storage::Storage::open_in_memory().await?;
            let client = InferenceClient::new(
                Arc::new(OpenAiClient::new(
                    "fake".into(),
                    &url,
                    "model".into(),
                    1,
                    "none".into(),
                    nekos_inference::backends::http::NetworkSettings::new(None).unwrap(),
                    test_context_limit(),
                )?),
                storage,
            );
            let output = audit_task(
                &client,
                task,
                "audit\n\ncheck",
                &common::history_context(&[], "candidate"),
            )
            .await?;
            assert_eq!(output.value.requires_revision, conclusion);
            assert_eq!(
                output.value.elapsed_minutes,
                (task == AuditTask::Continuity).then_some(0)
            );
            assert_eq!(output.usage.input_tokens, 10);
            let request = captured.join().unwrap();
            assert_eq!(request["text"]["format"]["strict"], true);
            let schema = &request["text"]["format"]["schema"];
            jsonschema::validate(schema, &payload).unwrap();
            assert!(schema["properties"].get("outcome").is_none());
            assert_eq!(
                schema["properties"].get("elapsed_minutes").is_some(),
                task == AuditTask::Continuity
            );
            if task == AuditTask::Continuity {
                assert!(
                    schema["required"]
                        .as_array()
                        .unwrap()
                        .contains(&json!("elapsed_minutes"))
                );
                payload.as_object_mut().unwrap().remove("elapsed_minutes");
                assert!(jsonschema::validate(schema, &payload).is_err());
                payload["elapsed_minutes"] = Value::Null;
                assert!(jsonschema::validate(schema, &payload).is_err());
            }
        }
        let payload =
            json!({"requires_revision":!conclusion,"review":"verified","proposal_rejections":[]});
        let (url, captured) = mock_http(
            json!({"status":"completed","output":[{"content":[{"type":"output_text","text":payload.to_string()}]}]}),
        );
        let storage = nekos_storage::Storage::open_in_memory().await?;
        let client = InferenceClient::new(
            Arc::new(OpenAiClient::new(
                "fake".into(),
                &url,
                "model".into(),
                1,
                "none".into(),
                nekos_inference::backends::http::NetworkSettings::new(None).unwrap(),
                test_context_limit(),
            )?),
            storage,
        );
        let output = verify_context(
            &client,
            "verify\n\ncheck",
            &common::history_context(&[], "revision"),
        )
        .await?;
        assert_eq!(output.value.passed, conclusion);
        let request = captured.join().unwrap();
        let schema = &request["text"]["format"]["schema"];
        jsonschema::validate(schema, &payload).unwrap();
        assert_eq!(schema["properties"]["requires_revision"]["type"], "boolean");
        assert!(schema["properties"].get("passed").is_none());
        assert!(schema["properties"].get("elapsed_minutes").is_none());
        assert!(schema["properties"].get("outcome").is_none());
    }
    Ok(())
}

#[tokio::test]
async fn http_context_limit_error_is_typed_and_never_retried() -> Result<()> {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let attempts = Arc::new(AtomicUsize::new(0));
    let server_attempts = Arc::clone(&attempts);
    let server = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            server_attempts.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 4096];
            let _ = socket.read(&mut buf).await;
            let body = r#"{"error":{"code":"context_length_exceeded","message":"Your input exceeds the context window"}}"#;
            let response = format!(
                "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });

    let storage = nekos_storage::Storage::open_in_memory().await?;
    let client = nekos_inference::InferenceClient::new(
        Arc::new(OpenAiClient::new(
            "fake".into(),
            &url,
            "model".into(),
            3,
            "none".into(),
            nekos_inference::backends::http::NetworkSettings::new(None).unwrap(),
            test_context_limit(),
        )?),
        storage,
    );
    let err = client.complete(request()).await.unwrap_err();
    server.abort();
    match err {
        InferenceError::ContextLimit(ctx) => {
            assert_eq!(
                ctx.source,
                nekos_inference::ContextLimitSource::ProviderReported
            );
            assert_eq!(ctx.backend, "openai");
            assert_eq!(ctx.model, "model");
            assert_eq!(ctx.context_window, Some(128_000));
        }
        other => panic!("expected ContextLimit error, got {other:?}"),
    }
    assert_eq!(attempts.load(Ordering::SeqCst), 1);
    Ok(())
}

#[tokio::test]
async fn ordinary_and_native_http_calls_share_measured_context_limits() -> Result<()> {
    for gemini in [false, true] {
        let reply = |tokens| {
            if gemini {
                json!({"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[{"text":"{}"}]}}],"usageMetadata":{"promptTokenCount":tokens}})
            } else {
                json!({"status":"completed","output":[{"content":[{"type":"output_text","text":"{}"}]}],"usage":{"input_tokens":tokens}})
            }
        };
        let (url, server) = mock_http_many(vec![reply(82), reply(92), reply(82), reply(92)]);
        let policy = nekos_inference::ContextLimitPolicy::new(100, 0.8, 0.9)?;
        let network = nekos_inference::backends::http::NetworkSettings::new(None)?;
        let client: Box<dyn StructuredClient> = if gemini {
            Box::new(GeminiClient::new_with_network(
                "fake".into(),
                &url,
                "gemini",
                1,
                network,
                None,
                policy,
            )?)
        } else {
            Box::new(OpenAiClient::new(
                "fake".into(),
                &url,
                "model".into(),
                1,
                "none".into(),
                network,
                policy,
            )?)
        };
        for native in [false, true] {
            for tokens in [82, 92] {
                let result = if native {
                    client
                        .complete_native(request())
                        .await
                        .map(nekos_inference::types::ModelOutput::into_completion)
                } else {
                    client.complete(request()).await
                };
                if tokens == 82 {
                    assert_eq!(
                        result?
                            .metrics
                            .context_warning
                            .unwrap()
                            .physical_input_tokens,
                        tokens
                    );
                } else {
                    let InferenceError::ContextLimit(ctx) = result.unwrap_err() else {
                        panic!("expected context rejection")
                    };
                    assert_eq!(ctx.lane.as_deref(), Some("new_call"));
                    let receipt = ctx.stage_record.unwrap();
                    assert_eq!(receipt.input.as_deref(), Some("input"));
                    assert_eq!(receipt.usage.input_tokens, tokens);
                }
            }
        }
        assert_eq!(server.join().unwrap().len(), 4);
    }
    Ok(())
}
