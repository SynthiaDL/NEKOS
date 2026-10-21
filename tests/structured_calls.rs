use nekos::inference::Error as InferenceError;
mod common;
use nekos::{
    Result,
    inference::{
        backends::http::{GeminiClient, OpenAiClient},
        types::{StructuredClient, StructuredRequest},
    },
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
fn request() -> StructuredRequest {
    StructuredRequest {
        logical_context: None,
        options: nekos::inference::types::CallOptions::default(),
        developer_instructions: String::new(),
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
    let client = OpenAiClient::new("fake".into(), &url, "model".into(), 1, "medium".into())?;
    let output = r.decode::<Value, _>(client.complete(r.clone()).await?)?;
    assert_eq!(output.value["greeting"], "hello");
    assert_eq!(
        captured.join().unwrap()["text"]["format"]["schema"]["properties"],
        r.schema["properties"]
    );
    let (url, captured) = mock_http(
        json!({"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[{"text":text}]}}],"usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":5,"totalTokenCount":15}}),
    );
    let client =
        GeminiClient::new_with_network("fake".into(), &url, "gemini-2.5-flash", 1, None, None)?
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
    let client = OpenAiClient::new("fake".into(), &url, "model".into(), 1, "none".into())?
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
    let codex = nekos::inference::InferenceClient::new(
        std::sync::Arc::new(
            nekos::inference::backends::codex_app_server::CodexTransport::new(
                env!("CARGO_BIN_EXE_fake_codex").into(),
                "model".into(),
                "medium".into(),
            )?,
        ),
        None,
    );
    let agy = nekos::inference::InferenceClient::new(
        std::sync::Arc::new(
            nekos::inference::backends::antigravity::AntigravityTransport::new(
                env!("CARGO_BIN_EXE_fake_agy").into(),
                "model".into(),
                "medium".into(),
            )?,
        ),
        None,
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
    use nekos::inference::types::{CallInput, CallOptions, InputPart};
    let (url, captured) = mock_http_many(vec![openai_response(), openai_response()]);
    let client = OpenAiClient::new("fake".into(), &url, "model".into(), 1, "medium".into())?;
    let mut r = request();
    r.developer_instructions = "independent call instruction".into();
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
    assert_eq!(
        calls[0]["input"][0]["content"][0]["text"],
        "independent call instruction"
    );
    assert_eq!(calls[0]["input"][1]["content"][0]["text"], "stable context");
    assert!(
        calls[0]["input"][1]["content"][0]
            .get("prompt_cache_breakpoint")
            .is_some()
    );
    assert_eq!(calls[1]["reasoning"]["effort"], "medium");
    assert!(calls[1].get("max_output_tokens").is_none());
    assert!(calls[1].get("prompt_cache_key").is_none());
    assert_eq!(calls[1]["input"][1]["content"].as_array().unwrap().len(), 1);
    assert_eq!(calls[1]["input"][1]["content"][0]["text"], "input");
    Ok(())
}
#[tokio::test]
async fn per_call_gemini_options_do_not_mutate_client_defaults() -> Result<()> {
    let response = json!({"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[{"text":"{\"greeting\":\"hello\"}","thoughtSignature":"opaque"}]}}]});
    let (url, captured) = mock_http_many(vec![response.clone(), response]);
    let client =
        GeminiClient::new_with_network("fake".into(), &url, "gemini-2.5-flash", 1, None, None)?
            .with_thinking(false);
    let mut r = request();
    r.options.thinking_enabled = Some(true);
    r.options.max_output_tokens = Some(512);
    r.developer_instructions = "call-specific constraints".into();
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
    let client = nekos::inference::backends::http::OpenRouterClient::new(
        "fake".into(),
        &url,
        "model".into(),
        "io-net".into(),
        "medium".into(),
        1,
    )?;
    let mut r = request();
    r.schema = json!({"type":"object","properties":{"answer":{"type":"string"}},"required":["answer"],"additionalProperties":false});
    r.options.max_output_tokens = Some(512);
    r.options.thinking_enabled = Some(false);
    r.developer_instructions = "developer context".into();
    let output = r.decode::<Value, _>(client.complete(r.clone()).await?)?;
    assert_eq!(output.value["answer"], "hello");
    let call = captured.join().unwrap();
    assert_eq!(call["max_tokens"], 512);
    assert_eq!(call["reasoning"]["enabled"], false);
    assert_eq!(call["messages"][1]["content"], "developer context");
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
    use nekos::inference::backends::{
        antigravity::AntigravityTransport, codex_app_server::CodexTransport,
    };
    let codex = nekos::inference::InferenceClient::new(
        std::sync::Arc::new(CodexTransport::new(
            "/nonexistent/codex".into(),
            "model".into(),
            "medium".into(),
        )?),
        None,
    );
    let agy = nekos::inference::InferenceClient::new(
        std::sync::Arc::new(AntigravityTransport::new(
            "/nonexistent/agy".into(),
            "model".into(),
            "medium".into(),
        )?),
        None,
    );
    let gemini = GeminiClient::new_with_network(
        "fake".into(),
        "http://127.0.0.1:1",
        "model",
        1,
        None,
        None,
    )?;
    let router = nekos::inference::backends::http::OpenRouterClient::new(
        "fake".into(),
        "http://127.0.0.1:1",
        "model".into(),
        "io-net".into(),
        "medium".into(),
        1,
    )?;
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
    let dir = tempfile::tempdir()?;
    let codex = nekos::inference::InferenceClient::new(
        std::sync::Arc::new(
            nekos::inference::backends::codex_app_server::CodexTransport::new(
                env!("CARGO_BIN_EXE_fake_codex").into(),
                "model".into(),
                "medium".into(),
            )?,
        ),
        None,
    );
    let agy = nekos::inference::InferenceClient::new(
        std::sync::Arc::new(
            nekos::inference::backends::antigravity::AntigravityTransport::new(
                env!("CARGO_BIN_EXE_fake_agy").into(),
                "model".into(),
                "medium".into(),
            )?,
        ),
        None,
    );
    for (index, client) in [
        &codex as &dyn StructuredClient,
        &agy as &dyn StructuredClient,
    ]
    .into_iter()
    .enumerate()
    {
        for (call_index, effort) in [Some("high"), None].into_iter().enumerate() {
            let evidence = dir.path().join(format!("{index}-{call_index}"));
            let mut r = request();
            r.input = format!("EVIDENCE={}\n", evidence.display()).into();
            r.developer_instructions = "unique developer instruction".into();
            r.options.reasoning_effort = effort.map(str::to_owned);
            client.complete(r.clone()).await?;
            let entry = std::fs::read_dir(evidence)?.next().unwrap()?;
            let captured: Value = serde_json::from_str(&std::fs::read_to_string(entry.path())?)?;
            let expected = effort.unwrap_or("medium");
            if index == 0 {
                assert_eq!(captured["turn"]["effort"], expected);
                assert!(
                    captured["start"]["developerInstructions"]
                        .as_str()
                        .unwrap()
                        .contains("unique developer instruction")
                );
            } else {
                let args = captured["args"].as_array().unwrap();
                let position = args.iter().position(|v| v == "--effort").unwrap();
                assert_eq!(args[position + 1], expected);
                assert!(
                    captured["agent"]
                        .as_str()
                        .unwrap()
                        .contains("unique developer instruction")
                );
                assert!(!args.iter().any(|v| v == "--conversation"));
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn gemini_writer_adapter_preserves_native_history_and_selects_business_schema() -> Result<()>
{
    use nekos::components::writing::client::WriterClient;
    let response = |text: &str| json!({"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[{"thought":true,"text":"private reasoning"},{"text":text,"thoughtSignature":"opaque-signature"}]}}]});
    let (url, captured) = mock_http_many(vec![
        response(r#"{"narrative":"draft"}"#),
        response(r#"{"narrative":"revision","options":[{"label":"Next","input":"continue"}]}"#),
    ]);
    let writer = nekos::inference::backends::http::GeminiClient::new_with_network(
        "fake".into(),
        &url,
        "gemini-2.5-flash",
        1,
        None,
        None,
    )
    .map(|backend| {
        nekos::components::writing::client::WriterAdapter::new(
            nekos::inference::InferenceClient::new(std::sync::Arc::new(backend), None),
        )
    })?;
    let first = writer
        .write_context(
            "writer instructions",
            &common::history_context(&[], "input"),
            nekos::components::writing::client::WriterOptions {
                suggested_options_enabled: false,
                thinking_enabled: true,
            },
        )
        .await?;
    let history = first.context.unwrap();
    assert_eq!(history.parts[1]["thoughtSignature"], "opaque-signature");
    assert_eq!(first.value.narrative, "draft");
    let second = writer
        .write_context(
            "writer instructions",
            &common::history_context(&[history], "revision request"),
            nekos::components::writing::client::WriterOptions {
                suggested_options_enabled: true,
                thinking_enabled: false,
            },
        )
        .await?;
    assert_eq!(second.value.narrative, "revision");
    assert_eq!(second.value.options.len(), 1);
    let calls = captured.join().unwrap();
    assert!(
        calls[0]["generationConfig"]["responseJsonSchema"]["properties"]
            .get("options")
            .is_none()
    );
    assert!(
        calls[1]["generationConfig"]["responseJsonSchema"]["properties"]
            .get("options")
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
    use nekos::inference::{
        backends::http::OpenRouterClient,
        types::{CallOptions, ConfiguredClient},
    };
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
                    None,
                    None,
                )?),
                "openrouter" => Arc::new(OpenRouterClient::new(
                    "fake".into(),
                    &url,
                    "model".into(),
                    "provider".into(),
                    "medium".into(),
                    1,
                )?),
                _ => Arc::new(OpenAiClient::new(
                    "fake".into(),
                    &url,
                    "model".into(),
                    1,
                    "medium".into(),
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
    let backend = GeminiClient::new_with_network("fake".into(), &url, "fixture", 1, None, None)?;
    let dir = tempfile::tempdir().unwrap();
    let client = nekos::inference::InferenceClient::new(
        Arc::new(backend),
        Some(nekos::storage::Storage::open(dir.path().join("db")).await?),
    );
    let mut r = request();
    r.input=json!({"scene":"FIXED SCENE","committed_turns":[{"turn":3,"narrative":"SELECTED ONLY"}],"question":"CURRENT INPUT"}).to_string().into();
    r.logical_context = Some(nekos::inference::LogicalContext::json_snapshot(
        &r.input,
        None,
        &["scene"],
        &["committed_turns"],
    )?);
    let output = client.complete(r.clone()).await?;
    assert!(
        r.decode::<Value, _>(output).is_err(),
        "component must still receive malformed-shape JSON to perform its existing repair"
    );
    let body = captured.join().unwrap().to_string();
    assert!(body.contains("FIXED SCENE"));
    assert!(body.contains("SELECTED ONLY"));
    assert!(body.contains("CURRENT INPUT"));
    Ok(())
}
