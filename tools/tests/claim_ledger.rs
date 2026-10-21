//! Local HTTP fixtures exercise experimental schemas without API calls.
use nekos::{
    components::review::{
        client::{AuditFormat, AuditTask},
        requests::AuditRequest,
    },
    inference::{
        InferenceClient, LogicalContext,
        types::{CallOptions, ConfiguredClient},
    },
};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::sync::Arc;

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
async fn experimental_schema_keeps_task_contract_and_configured_options() {
    for outcome in [false, true] {
        for (task, valid_claims) in [
            (AuditTask::General, true),
            (AuditTask::Continuity, true),
            (AuditTask::Character, false),
        ] {
            let mut value = if outcome {
                json!({"outcome":"pass","content":"ok","proposal_rejections":[]})
            } else {
                json!({"requires_revision":false,"review":"ok","proposal_rejections":[]})
            };
            if task == AuditTask::Continuity {
                value["elapsed_minutes"] = 7.into();
            }
            value["claims"] = if valid_claims {
                json!([])
            } else {
                json!([{"quote":"claim", "basis":"evidence", "literal":"invalid"}])
            };
            let (url, captured) = mock_http(response(&value.to_string()));
            let transport = nekos::inference::backends::http::OpenAiClient::new(
                "key".into(),
                &url,
                "model".into(),
                1,
                "none".into(),
            )
            .unwrap();
            let transport = if outcome {
                transport
                    .with_openrouter_provider("provider".into())
                    .unwrap()
            } else {
                transport.with_deepseek().unwrap()
            };
            let client = ConfiguredClient::new(
                Arc::new(InferenceClient::new(Arc::new(transport), None)),
                CallOptions {
                    max_output_tokens: Some(321),
                    ..Default::default()
                },
            );
            let input = AuditRequest {
                task,
                instructions: "audit".into(),
                question: "review".into(),
                context: LogicalContext::snapshot("frozen input".into(), None),
            };
            let result = nekos_tools::claim_ledger::audit(
                &client,
                if outcome {
                    AuditFormat::Outcome
                } else {
                    AuditFormat::Review
                },
                &input,
            )
            .await;
            assert_eq!(result.is_ok(), valid_claims);
            if let Ok(output) = result {
                assert!(!output.value.requires_revision);
                assert_eq!(
                    output.value.elapsed_minutes,
                    (task == AuditTask::Continuity).then_some(7)
                );
                assert_eq!(output.usage.input_tokens, 100);
            }
            let (_, body) = captured.join().unwrap();
            let contract = body["messages"][0]["content"].as_str().unwrap();
            assert!(contract.contains("\"claims\""), "{contract}");
            assert_eq!(
                contract.contains("elapsed_minutes"),
                task == AuditTask::Continuity
            );
            assert!(body.to_string().contains("frozen input"));
            assert_eq!(body["max_tokens"], 321);
        }
    }
}
