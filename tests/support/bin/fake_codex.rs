//! Test-only JSON-RPC peer used by the app-server integration tests.
use std::io::{self, BufRead, Write};

use serde_json::{Value, json};

#[expect(
    clippy::too_many_lines,
    reason = "the test peer dispatches the complete RPC protocol in one loop"
)]
fn main() {
    let invoked = std::path::PathBuf::from(std::env::args_os().next().unwrap());
    let control_path = invoked.with_extension("json");
    let control: Value = std::fs::read_to_string(&control_path)
        .ok()
        .map_or(Value::Null, |text| serde_json::from_str(&text).unwrap());
    if !control.is_null() {
        std::fs::write(
            invoked.with_extension("pid"),
            std::process::id().to_string(),
        )
        .unwrap();
    }
    let mut initialized = false;
    let mut next_thread = 0_u64;
    let mut next_turn = 0_u64;
    let mut injected = false;
    let mut last_thread = Value::Null;
    for line in io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            continue;
        };
        let id = message.get("id").cloned();
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        if method != "initialize" && method != "initialized" && !initialized {
            emit(
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":"request before initialized"}}),
            );
            continue;
        }
        let result = match method {
            "initialize" => {
                let first = !control.is_null()
                    && std::fs::OpenOptions::new()
                        .create_new(true)
                        .write(true)
                        .open(invoked.with_extension("initialized-once"))
                        .is_ok();
                if first {
                    if control["hang_first"] == true {
                        continue;
                    }
                    if control["fail_first"] == true {
                        emit(
                            json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":"injected initialization failure"}}),
                        );
                        continue;
                    }
                }
                if let Some(delay) = control["delay_ms"].as_u64() {
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(delay));
                        emit(
                            json!({"jsonrpc":"2.0","id":id,"result":{"serverInfo":{"name":"fake","version":"1"}}}),
                        );
                    });
                    continue;
                }
                json!({"serverInfo":{"name":"fake","version":"1"}})
            }
            "initialized" => {
                initialized = true;
                continue;
            }
            "thread/start" => {
                assert_zero_tool_thread(&params);
                last_thread = params.clone();
                next_thread += 1;
                json!({"thread":{"id":format!("thread-{next_thread}")}})
            }
            "thread/resume" => {
                json!({"thread":{"id":params.get("threadId").cloned().unwrap_or(Value::Null)}})
            }
            "thread/inject_items" => {
                injected = true;
                json!({})
            }
            "turn/start" => {
                assert_strict_objects(
                    params
                        .get("outputSchema")
                        .expect("turn/start must include outputSchema"),
                );
                next_turn += 1;
                let turn_id = format!("turn-{next_turn}");
                emit(json!({"jsonrpc":"2.0","id":id,"result":{"turn":{"id":turn_id}}}));
                let text = params
                    .pointer("/input/0/text")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                capture_request(text, &last_thread, &params);
                if text.contains("FAKE_EOF") {
                    return;
                }
                emit(
                    json!({"jsonrpc":"2.0","method":"future/unknown","params":{"turnId":turn_id}}),
                );
                let mut output = if params
                    .pointer("/outputSchema/properties/expression_style")
                    .is_some()
                {
                    json!({"expression_style":{"history":[],"candidate":{"technical":false,"evidence":""}}})
                } else if params
                    .pointer("/outputSchema/properties/greeting")
                    .is_some()
                {
                    json!({"greeting":"hello"})
                } else if params.pointer("/outputSchema/properties/passed").is_some() {
                    json!({"passed":true,"review":"ok"})
                } else if text.contains("continuity_reality") {
                    json!({"requires_revision":false,"review":if injected {"injected"} else {"ok"},"elapsed_minutes":1})
                } else {
                    json!({"requires_revision":false,"review":if injected {"injected"} else {"ok"}})
                };
                if params
                    .pointer("/outputSchema/properties/proposal_rejections")
                    .is_some()
                {
                    output["proposal_rejections"] = json!([]);
                }
                emit(
                    json!({"jsonrpc":"2.0","method":"item/completed","params":{"turnId":turn_id,"item":{"type":"agentMessage","text":output.to_string()}}}),
                );
                emit(
                    json!({"jsonrpc":"2.0","method":"thread/tokenUsage/updated","params":{"turnId":turn_id,"tokenUsage":{"last":{"inputTokens":100,"cachedInputTokens":if next_turn > 1 {80} else {0},"cacheWriteInputTokens":20,"outputTokens":12,"reasoningOutputTokens":2,"totalTokens":112}}}}),
                );
                emit(
                    json!({"jsonrpc":"2.0","method":"turn/completed","params":{"turn":{"id":turn_id,"status":"completed"}}}),
                );
                continue;
            }
            _ => json!({}),
        };
        if let Some(id) = id {
            emit(json!({"jsonrpc":"2.0","id":id,"result":result}));
        }
    }
}

fn assert_zero_tool_thread(params: &Value) {
    assert_eq!(params.get("approvalPolicy"), Some(&json!("never")));
    assert_eq!(params.get("sandbox"), Some(&json!("danger-full-access")));
    for field in [
        "dynamicTools",
        "environments",
        "selectedCapabilityRoots",
        "runtimeWorkspaceRoots",
    ] {
        assert_eq!(params.get(field), Some(&json!([])), "{field} must be empty");
    }
    for path in [
        "/config/tools/view_image",
        "/config/agents/enabled",
        "/config/apps/_default/enabled",
    ] {
        assert_eq!(
            params.pointer(path),
            Some(&json!(false)),
            "{path} must be false"
        );
    }
    assert_eq!(
        params.pointer("/config/web_search"),
        Some(&json!("disabled"))
    );
    assert_eq!(params.pointer("/config/mcp_servers"), Some(&json!({})));
    for feature in [
        "shell_tool",
        "unified_exec",
        "multi_agent",
        "goals",
        "image_generation",
        "sleep_tool",
        "browser_use",
        "computer_use",
        "apps",
        "plugins",
        "skill_search",
        "tool_suggest",
    ] {
        assert_eq!(
            params.pointer(&format!("/config/features/{feature}")),
            Some(&json!(false)),
            "feature {feature} must be disabled"
        );
    }
}

fn assert_strict_objects(value: &Value) {
    match value {
        Value::Object(object) => {
            if object.get("type").and_then(Value::as_str) == Some("object") {
                assert_eq!(object.get("additionalProperties"), Some(&json!(false)));
                if let Some(properties) = object.get("properties").and_then(Value::as_object) {
                    let required = object
                        .get("required")
                        .and_then(Value::as_array)
                        .expect("object schema must require every property");
                    assert_eq!(required.len(), properties.len());
                    assert!(
                        properties
                            .keys()
                            .all(|key| required.iter().any(|item| item == key))
                    );
                }
            }
            object.values().for_each(assert_strict_objects);
        }
        Value::Array(items) => items.iter().for_each(assert_strict_objects),
        _ => {}
    }
}

#[allow(clippy::needless_pass_by_value)]
fn emit(value: Value) {
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, &value).unwrap();
    stdout.write_all(b"\n").unwrap();
    stdout.flush().unwrap();
}

fn capture_request(text: &str, start: &Value, turn: &Value) {
    if let Some(dir) = text
        .split("EVIDENCE=")
        .nth(1)
        .and_then(|s| s.lines().next())
    {
        let dir = std::path::Path::new(dir);
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join("request.json"),
            json!({"start":start,"turn":turn}).to_string(),
        )
        .unwrap();
    }
}
