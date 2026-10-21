mod common;
use std::io::{Read, Write};

use nekos::{
    components::review::client::WriterClient,
    inference::types::{ModelContent, StructuredClient, StructuredRequest},
};
use serde_json::{Value, json};

fn mock_http(response: Value) -> (String, std::thread::JoinHandle<(String, Value)>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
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
            if let Some(end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&bytes[..end]);
                let length = headers
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|value| value.trim().parse::<usize>().unwrap())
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
        let head = String::from_utf8_lossy(&bytes[..offset]).into_owned();
        let request = serde_json::from_slice(&bytes[offset..offset + length]).unwrap();
        let body = response.to_string();
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .unwrap();
        (head, request)
    });
    (url, handle)
}

fn response(content: &str) -> Value {
    json!({
        "choices": [{
            "finish_reason": "stop",
            "message": {"content": content}
        }],
        "usage": {
            "prompt_tokens": 100,
            "prompt_tokens_details": {"cached_tokens": 80, "cache_write_tokens": 15},
            "completion_tokens": 30,
            "completion_tokens_details": {"reasoning_tokens": 20},
            "total_tokens": 130
        }
    })
}

#[tokio::test]
async fn provider_assembly_preserves_explicit_claim_ledger() {
    use nekos::components::review::client::{AuditTask, CorrectorClient, ReviewAdapter};
    for openrouter in [false, true] {
        let content = if openrouter {
            r#"{"outcome":"pass","content":"ok","proposal_rejections":[],"claims":[]}"#
        } else {
            r#"{"requires_revision":false,"review":"ok","proposal_rejections":[],"claims":[]}"#
        };
        let mut contracts = Vec::new();
        for ledger_first in [false, true] {
            let (url, captured) = mock_http(response(content));
            let transport = nekos::inference::backends::http::OpenAiClient::new(
                "key".into(),
                &url,
                "model".into(),
                1,
                "none".into(),
            )
            .unwrap();
            let transport = if openrouter {
                transport
                    .with_openrouter_provider("provider".into())
                    .unwrap()
            } else {
                transport.with_deepseek().unwrap()
            };
            let format = if openrouter {
                nekos::components::review::client::AuditFormat::Outcome
            } else {
                nekos::components::review::client::AuditFormat::Review
            };
            let mut client = ReviewAdapter::new(
                nekos::inference::InferenceClient::new(std::sync::Arc::new(transport), None),
                format,
            );
            if ledger_first {
                client = client.with_claim_ledger();
            }
            if !ledger_first {
                client = client.with_claim_ledger();
            }
            let result = client
                .audit_task(
                    AuditTask::General,
                    "audit",
                    "review",
                    &common::history_context(&[], "input"),
                )
                .await
                .unwrap();
            assert!(!result.value.requires_revision);
            let (_, body) = captured.join().unwrap();
            let contract = body["messages"][0]["content"].as_str().unwrap().to_owned();
            assert!(contract.contains("\"claims\""), "{contract}");
            contracts.push(contract);
        }
        assert_eq!(contracts[0], contracts[1]);
    }
}

#[tokio::test]
async fn writer_pins_io_net_and_converts_history() {
    let (url, request) = mock_http(response(r#"{"narrative":"巧克力：欢迎回来！"}"#));
    let writer = nekos::inference::backends::http::OpenRouterClient::new(
        "secret-key".into(),
        &url,
        "deepseek/deepseek-v4.1-flash".into(),
        "io-net".into(),
        "none".into(),
        1,
    )
    .map(|backend| {
        nekos::components::review::client::WriterAdapter::new(
            nekos::inference::InferenceClient::new(std::sync::Arc::new(backend), None),
        )
    })
    .unwrap();
    let output = writer
        .write_context(
            "writer instructions",
            &common::history_context(
                &[
                    ModelContent::user_text("old input"),
                    ModelContent::model_text(r#"{"narrative":"old output"}"#),
                ],
                "new input",
            ),
            nekos::components::review::client::WriterOptions {
                suggested_options_enabled: false,
                thinking_enabled: true,
            },
        )
        .await
        .unwrap();

    assert_eq!(output.value.narrative, "巧克力：欢迎回来！");
    assert_eq!(output.usage.cached_input_tokens, 80);
    assert_eq!(output.usage.cache_write_input_tokens, 15);
    assert_eq!(output.usage.reasoning_tokens, 20);
    assert_eq!(output.usage.visible_output_tokens, 10);
    assert_eq!(
        output.context.unwrap().parts[0]["text"],
        r#"{"narrative":"巧克力：欢迎回来！"}"#
    );
    let (head, request) = request.join().unwrap();
    assert!(head.starts_with("POST /chat/completions HTTP/1.1"));
    assert!(
        head.to_ascii_lowercase()
            .contains("authorization: bearer secret-key")
    );
    assert_eq!(request["model"], "deepseek/deepseek-v4.1-flash");
    assert_eq!(request["provider"]["only"], json!(["io-net"]));
    assert_eq!(request["provider"]["allow_fallbacks"], false);
    assert_eq!(request["provider"]["require_parameters"], true);
    assert_eq!(request["reasoning"]["enabled"], false);
    assert_eq!(request["reasoning"]["exclude"], true);
    assert!(request.get("cache_control").is_none());
    assert_eq!(request["messages"][0]["role"], "system");
    assert_eq!(request["messages"][1]["role"], "user");
    assert_eq!(request["messages"][2]["role"], "assistant");
    assert_eq!(request["messages"][3]["content"], "new input");
    assert_eq!(request["response_format"]["type"], "json_schema");
    assert_eq!(request["response_format"]["json_schema"]["strict"], true);
    assert_eq!(
        request["response_format"]["json_schema"]["name"],
        "writer_result"
    );
    assert!(
        request
            .pointer("/response_format/json_schema/schema/properties/narrative")
            .is_some()
    );
    assert!(
        request["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("Schema:")
    );
    assert!(request.get("max_tokens").is_none());
}

#[tokio::test]
async fn anthropic_writer_enables_automatic_prompt_caching() {
    let (url, request) = mock_http(response(r#"{"narrative":"时雨：嗯。"}"#));
    let writer = nekos::inference::backends::http::OpenRouterClient::new(
        "key".into(),
        &url,
        "anthropic/claude-opus-4.6".into(),
        "anthropic".into(),
        "none".into(),
        1,
    )
    .map(|backend| {
        nekos::components::review::client::WriterAdapter::new(
            nekos::inference::InferenceClient::new(std::sync::Arc::new(backend), None),
        )
    })
    .unwrap();

    let output = writer
        .write_context(
            "instructions",
            &common::history_context(&[], "input"),
            nekos::components::review::client::WriterOptions {
                suggested_options_enabled: false,
                thinking_enabled: false,
            },
        )
        .await
        .unwrap();
    let (_, request) = request.join().unwrap();

    assert_eq!(request["cache_control"]["type"], "ephemeral");
    assert_eq!(output.usage.cached_input_tokens, 80);
    assert_eq!(output.usage.cache_write_input_tokens, 15);
}

#[tokio::test]
async fn writer_can_disable_reasoning() {
    let (url, request) = mock_http(response(r#"{"narrative":"香草：完成。"}"#));
    let writer = nekos::inference::backends::http::OpenRouterClient::new(
        "key".into(),
        &url,
        "deepseek/deepseek-v4.1-flash".into(),
        "io-net".into(),
        "none".into(),
        1,
    )
    .map(|backend| {
        nekos::components::review::client::WriterAdapter::new(
            nekos::inference::InferenceClient::new(std::sync::Arc::new(backend), None),
        )
    })
    .unwrap();
    writer
        .write_context(
            "instructions",
            &common::history_context(&[], "input"),
            nekos::components::review::client::WriterOptions {
                suggested_options_enabled: false,
                thinking_enabled: false,
            },
        )
        .await
        .unwrap();
    let (_, request) = request.join().unwrap();
    assert_eq!(request["reasoning"]["enabled"], false);
    assert!(request["reasoning"].get("effort").is_none());
}

#[tokio::test]
#[ignore = "uses paid OpenRouter API"]
async fn live_deepseek_writer_and_structured_call_conform_to_schemas() {
    dotenvy::dotenv().ok();
    let api_key = std::env::var("OPENROUTER_API_KEY")
        .expect("OPENROUTER_API_KEY must be set for the live smoke test");
    let api_base = std::env::var("NEKOS_OPENROUTER_API_BASE")
        .unwrap_or_else(|_| "https://openrouter.ai/api/v1".into());
    let provider = std::env::var("NEKOS_OPENROUTER_PROVIDER").unwrap_or_else(|_| "io-net".into());
    let model = "deepseek/deepseek-v4.1-flash";
    let writer = nekos::inference::backends::http::OpenRouterClient::new(
        api_key.clone(),
        &api_base,
        model.into(),
        provider.clone(),
        "none".into(),
        1,
    )
    .map(|backend| {
        nekos::components::review::client::WriterAdapter::new(
            nekos::inference::InferenceClient::new(std::sync::Arc::new(backend), None),
        )
    })
    .unwrap();
    let draft = writer
        .write_context(
            "只写一句简短的中文角色对白。输出必须符合给定 schema。",
            &common::history_context(&[], "角色巧克力向客人问好。"),
            nekos::components::review::client::WriterOptions {
                suggested_options_enabled: false,
                thinking_enabled: true,
            },
        )
        .await
        .unwrap();
    assert!(!draft.value.narrative.trim().is_empty());

    let director = nekos::inference::backends::http::OpenAiClient::new(
        api_key,
        &api_base,
        model.into(),
        1,
        "none".into(),
    )
    .unwrap()
    .with_openrouter_provider(provider)
    .unwrap();
    let request = StructuredRequest {
        logical_context: None,
        options: nekos::inference::types::CallOptions::default(),
        developer_instructions: String::new(),
        name: "smoke".into(),
        instructions: "Return the required JSON object".into(),
        input: "Say hello".into(),
        schema: serde_json::json!({"type":"object","properties":{"greeting":{"type":"string"}},"required":["greeting"],"additionalProperties":false}),
    };
    let result = director.complete(&request).await.unwrap();
    assert!(result.value["greeting"].is_string());
}

#[tokio::test]
async fn deepseek_corrector_uses_system_roles_and_shared_audit_wire() {
    let (url, request) = mock_http(response(
        r#"{"requires_revision":true,"review":"桂不知道这件事。"}"#,
    ));
    let transport = nekos::inference::backends::http::OpenAiClient::new(
        "key".into(),
        &url,
        "deepseek-flash".into(),
        1,
        "high".into(),
    )
    .unwrap()
    .with_deepseek()
    .unwrap();
    let client = nekos::components::review::client::ReviewAdapter::new(
        nekos::inference::InferenceClient::new(std::sync::Arc::new(transport), None),
        nekos::components::review::client::AuditFormat::Review,
    );
    assert_eq!(
        nekos::components::review::client::CorrectorClient::backend_name(&client),
        "deepseek"
    );
    let output = nekos::components::review::client::CorrectorClient::audit_task(
        &client,
        nekos::components::review::client::AuditTask::General,
        "审校。",
        "只检查来源。",
        &nekos::inference::LogicalContext {
            kind: nekos::inference::ContextKind::Snapshot,
            fixed: vec![nekos::inference::types::ModelContent::user_text("前缀")],
            history: vec![nekos::inference::types::ModelContent::user_text("历史")],
            ..nekos::inference::LogicalContext::snapshot(
                nekos::inference::types::CallInput::Parts(vec![
                    nekos::inference::types::InputPart::cached("候选"),
                    nekos::inference::types::InputPart::text("输出审校。"),
                ]),
                Some(nekos::inference::Authority {
                    session_id: "s".into(),
                    attempt_id: Some("a".into()),
                    request_id: "r".into(),
                    lane: "audit:provenance_authority".into(),
                    parent_turn_id: None,
                    context_revision: 0,
                    committed_turn_ids: vec![],
                }),
            )
        },
    )
    .await
    .unwrap();
    assert!(output.value.requires_revision);
    assert_eq!(output.value.review, "桂不知道这件事。");
    let (head, body) = request.join().unwrap();
    assert!(head.starts_with("POST /chat/completions"));
    assert_eq!(body["reasoning_effort"], "high");
    let roles: Vec<_> = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["system", "system", "user"]);
    let contract = body["messages"][0]["content"].as_str().unwrap();
    assert!(contract.contains("requires_revision") && !contract.contains("\"outcome\""));
}
