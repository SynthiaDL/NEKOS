//! Test-only JSON-RPC peer used by the app-server integration tests.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use nekos_test_fakes::{
    FakeBackend, assert_isolated_environment, build_structured_payload, handle_version_flag,
    load_control, next_turn_control, run_auth_hooks, sidecar_path, write_evidence,
    write_ready_marker,
};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Write},
    path::PathBuf,
    time::Duration,
};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let invoked = PathBuf::from(&args[0]);

    assert_isolated_environment();
    let initial_control = load_control(&invoked);
    if handle_version_flag(&args, &initial_control, FakeBackend::Codex) {
        return;
    }

    // Handle `codex -c ... login|login status|logout` management commands.
    if !args.iter().any(|a| a == "app-server")
        && (args.iter().any(|a| a == "login") || args.iter().any(|a| a == "logout"))
    {
        let label = if args.iter().any(|a| a == "status") {
            "status"
        } else if args.iter().any(|a| a == "logout") {
            "logout"
        } else {
            "login"
        };
        let code = run_auth_hooks(&initial_control.auth, label);
        if code != 0 {
            std::process::exit(code);
        }
        return;
    }

    if let Some(pid_file) = &initial_control.init.pid_file {
        write_ready_marker(pid_file);
    }

    let image_fixture = sidecar_path(&invoked, "image.png");
    let mut initialized = false;
    let mut next_thread = 0_u64;
    let mut next_turn = 0_u64;
    let mut last_thread = Value::Null;
    let mut loaded_threads = std::collections::HashSet::<String>::new();
    let mut closing_rejects_remaining = initial_control.init.closing_resume_rejects;
    let log_lifecycle = |entry: &Value| {
        if let Some(path) = &initial_control.init.lifecycle_log_file {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .expect("open fake_codex lifecycle log");
            serde_json::to_writer(&mut file, entry).expect("write lifecycle entry");
            file.write_all(b"\n").expect("write lifecycle newline");
        }
    };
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
            emit(&json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": -32000, "message": "request before initialized"},
            }));
            continue;
        }
        let result = match method {
            "initialize" => {
                let control = load_control(&invoked);
                let first = (control.init.hang_first || control.init.fail_first)
                    && std::fs::OpenOptions::new()
                        .create_new(true)
                        .write(true)
                        .open(sidecar_path(&invoked, "initialized-once"))
                        .is_ok();
                if first {
                    if control.init.hang_first {
                        continue;
                    }
                    if control.init.fail_first {
                        emit(&json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": {"code": -32000, "message": "injected initialization failure"},
                        }));
                        continue;
                    }
                }
                if let Some(delay) = control.init.delay_ms {
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(delay));
                        emit(&json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {"serverInfo": {"name": "fake", "version": "1"}},
                        }));
                    });
                    continue;
                }
                json!({"serverInfo": {"name": "fake", "version": "1"}})
            }
            "initialized" => {
                initialized = true;
                continue;
            }
            "thread/start" if image_fixture.exists() => {
                assert!(args.iter().any(|s| s == "features.image_generation=true"));
                assert_eq!(params["config"]["features"]["image_generation"], true);
                assert_eq!(params["sandbox"], "read-only");
                assert_eq!(params["ephemeral"], true);
                let mut restricted = params.clone();
                restricted["config"]["features"]["image_generation"] = json!(false);
                restricted["sandbox"] = json!("danger-full-access");
                assert_zero_tool_thread(&restricted);
                last_thread = params.clone();
                json!({"thread":{"id":"image-thread"},"model":params["model"]})
            }
            "thread/start" => {
                assert_zero_tool_thread(&params);
                last_thread = params.clone();
                next_thread += 1;
                let tid = format!("thread-{next_thread}");
                loaded_threads.insert(tid.clone());
                log_lifecycle(&json!({"method": "thread/start", "threadId": tid}));
                json!({"thread": {"id": tid}})
            }
            "thread/fork" => {
                assert_zero_tool_config(&params);
                assert_eq!(params.get("excludeTurns"), Some(&json!(true)));
                let thread = params["threadId"].as_str().unwrap();
                let exists = thread
                    .strip_prefix("thread-")
                    .and_then(|n| n.parse::<u64>().ok())
                    .is_some_and(|n| (1..=next_thread).contains(&n));
                if !exists {
                    emit(
                        &json!({"id":id, "error":{"code":-32600,"message":format!("no rollout found for thread id {thread}")}}),
                    );
                    continue;
                }
                next_thread += 1;
                let child = format!("thread-{next_thread}");
                log_lifecycle(&json!({"method": "thread/fork", "threadId": thread, "childId": child}));
                json!({"thread":{"id": child}})
            }
            "thread/unsubscribe" => {
                let thread = params["threadId"].as_str().unwrap_or("");
                let status = if loaded_threads.remove(thread) {
                    "unsubscribed"
                } else {
                    "notLoaded"
                };
                log_lifecycle(&json!({"method": "thread/unsubscribe", "threadId": thread, "status": status}));
                if let Some(id) = id {
                    emit(&json!({"jsonrpc": "2.0", "id": id, "result": {"status": status}}));
                }
                if status == "unsubscribed" {
                    emit(&json!({
                        "jsonrpc": "2.0",
                        "method": "thread/closed",
                        "params": {"threadId": thread},
                    }));
                }
                continue;
            }
            "thread/resume" => {
                assert_zero_tool_config(&params);
                assert_eq!(params.get("excludeTurns"), Some(&json!(true)));
                assert!(params.get("model").and_then(Value::as_str).is_some());
                assert!(params.get("cwd").and_then(Value::as_str).is_some());
                let thread = params["threadId"].as_str().unwrap_or("");
                if closing_rejects_remaining > 0 && !loaded_threads.contains(thread) {
                    closing_rejects_remaining -= 1;
                    log_lifecycle(&json!({"method": "thread/resume", "threadId": thread, "outcome": "closing"}));
                    emit(&json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {
                            "code": -32600,
                            "message": format!("thread {thread} is closing; retry thread/resume after the thread is closed"),
                        },
                    }));
                    continue;
                }
                loaded_threads.insert(thread.to_owned());
                log_lifecycle(&json!({"method": "thread/resume", "threadId": thread, "outcome": "ok"}));
                json!({"thread": {"id": params.get("threadId").cloned().unwrap_or(Value::Null)}})
            }
            "thread/archive" => {
                if let Some(thread) = params.get("threadId").and_then(Value::as_str) {
                    loaded_threads.remove(thread);
                    log_lifecycle(&json!({"method": "thread/archive", "threadId": thread}));
                }
                json!({})
            }
            "turn/start" if image_fixture.exists() => {
                assert_eq!(params["threadId"], "image-thread");
                assert!(params.get("outputSchema").is_none());
                let input = params["input"].as_array().unwrap();
                assert_eq!(input[0]["type"], "text");
                assert!(input[0]["text"].is_string());
                assert!(matches!(input.len(), 1 | 2));
                let reference = input.get(1).map(|item| {
                    assert_eq!(item["type"], "image");
                    let data = item["url"]
                        .as_str()
                        .unwrap()
                        .strip_prefix("data:image/png;base64,")
                        .expect("expected inline PNG");
                    let bytes = STANDARD.decode(data).unwrap();
                    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
                    bytes
                });
                let (control, turn) = next_turn_control(&invoked);
                if let Some(dir) = control.evidence_dir {
                    write_evidence(
                        &dir,
                        "request.json",
                        &json!({"start":last_thread,"turn":params}),
                    );
                    if let Some(bytes) = reference {
                        std::fs::write(dir.join("reference.png"), bytes).unwrap();
                    }
                }
                if let Some(ready) = turn.ready_file {
                    write_ready_marker(&ready);
                }
                if let Some(gate) = turn.start_reply_gate {
                    while !gate.exists() {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
                if turn.eof {
                    return;
                }
                let folder = PathBuf::from(std::env::var_os("CODEX_HOME").unwrap())
                    .join("generated_images/test");
                std::fs::create_dir_all(&folder).unwrap();
                let path = folder.join(format!("{}.png", std::process::id()));
                std::fs::copy(&image_fixture, &path).unwrap();
                let notify = |method: &str, data: Value| {
                    let mut payload = json!({"threadId":"image-thread","turnId":"image-turn"});
                    payload
                        .as_object_mut()
                        .unwrap()
                        .extend(data.as_object().unwrap().clone());
                    emit(&json!({"method":method,"params":payload}));
                };
                if turn.emit_forbidden_tool {
                    notify("item/started", json!({"item":{"type":"commandExecution"}}));
                }
                notify(
                    "item/completed",
                    json!({"item":{"type":"imageGeneration","status":"completed","savedPath":path}}),
                );
                notify(
                    "thread/tokenUsage/updated",
                    json!({"tokenUsage":{"last":{"inputTokens":17,"outputTokens":3,"totalTokens":20}}}),
                );
                let completed = if turn.image_context_exceeded {
                    json!({"id":"image-turn","status":"failed","error":{"codexErrorInfo":"contextWindowExceeded","message":"context window exceeded"}})
                } else {
                    json!({"id":"image-turn","status":"completed"})
                };
                notify("turn/completed", json!({"turn":completed}));
                json!({"turn":{"id":"image-turn"}})
            }
            "turn/start" => {
                let schema = params
                    .get("outputSchema")
                    .expect("turn/start must include outputSchema");
                assert_strict_objects(schema);
                next_turn += 1;
                let turn_id = format!("turn-{next_turn}");
                let (control, turn) = next_turn_control(&invoked);
                let reply =
                    json!({"jsonrpc": "2.0", "id": id, "result": {"turn": {"id": turn_id}}});
                if turn.start_reply_gate.is_some() {
                    emit(
                        &json!({"jsonrpc":"2.0","id":id,"method":"item/permissions/requestApproval","params":{}}),
                    );
                } else {
                    emit(&reply);
                }
                if let Some(dir) = turn
                    .evidence_dir
                    .as_deref()
                    .or(control.evidence_dir.as_deref())
                {
                    write_evidence(
                        dir,
                        "request.json",
                        &json!({"start": last_thread, "turn": params}),
                    );
                }
                if let Some(path) = &turn.ready_file {
                    write_ready_marker(path);
                }
                if let Some(delay_ms) = turn.delay_ms {
                    std::thread::sleep(Duration::from_millis(delay_ms));
                }
                if turn.eof {
                    return;
                }
                if let Some(code) = turn.exit_code {
                    std::process::exit(code);
                }
                emit(&json!({
                    "jsonrpc": "2.0",
                    "method": "future/unknown",
                    "params": {"turnId": turn_id},
                }));
                if turn.emit_forbidden_tool {
                    emit(&json!({
                        "jsonrpc": "2.0",
                        "method": "item/completed",
                        "params": {"turnId": turn_id, "item": {"type": "commandExecution"}},
                    }));
                }
                let output = build_structured_payload(schema, &turn);
                emit(&json!({
                    "jsonrpc": "2.0",
                    "method": "item/completed",
                    "params": {
                        "turnId": turn_id,
                        "item": {"type": "agentMessage", "text": output.to_string()},
                    },
                }));
                emit(&json!({
                    "jsonrpc": "2.0",
                    "method": "thread/tokenUsage/updated",
                    "params": {
                        "turnId": turn_id,
                        "tokenUsage": {
                            "last": {
                                "inputTokens": 100,
                                "cachedInputTokens": if next_turn > 1 { 80 } else { 0 },
                                "cacheWriteInputTokens": 20,
                                "outputTokens": 12,
                                "reasoningOutputTokens": 2,
                                "totalTokens": 112,
                            }
                        }
                    },
                }));
                emit(&json!({
                    "jsonrpc": "2.0",
                    "method": "turn/completed",
                    "params": {"turn": {"id": turn_id, "status": "completed"}},
                }));
                if let Some(gate) = &turn.start_reply_gate {
                    let deadline = std::time::Instant::now() + Duration::from_secs(10);
                    while !gate.exists() {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "start reply gate timed out"
                        );
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    emit(&reply);
                }
                continue;
            }
            "turn/interrupt" => {
                if let Some(dir) = load_control(&invoked).evidence_dir {
                    write_evidence(&dir, "interrupt.json", &params);
                }
                json!({})
            }
            _ => json!({}),
        };
        if let Some(id) = id {
            emit(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
        }
    }
}

fn assert_zero_tool_config(params: &Value) {
    assert_eq!(params.get("approvalPolicy"), Some(&json!("never")));
    assert_eq!(params.get("sandbox"), Some(&json!("danger-full-access")));
    for path in [
        "/config/include_collaboration_mode_instructions",
        "/config/include_permissions_instructions",
        "/config/include_environment_context",
        "/config/include_apps_instructions",
        "/config/agents/enabled",
        "/config/apps/_default/enabled",
        "/config/skills/bundled/enabled",
        "/config/skills/include_instructions",
    ] {
        assert_eq!(
            params.pointer(path),
            Some(&json!(false)),
            "{path} must be false"
        );
    }
    assert_eq!(
        params.pointer("/config/project_doc_max_bytes"),
        Some(&json!(0))
    );
    assert_eq!(
        params.pointer("/config/project_root_markers"),
        Some(&json!([]))
    );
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

fn assert_zero_tool_thread(params: &Value) {
    assert_zero_tool_config(params);
    for field in [
        "dynamicTools",
        "environments",
        "selectedCapabilityRoots",
        "runtimeWorkspaceRoots",
    ] {
        assert_eq!(params.get(field), Some(&json!([])), "{field} must be empty");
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

fn emit(value: &Value) {
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, value).unwrap();
    stdout.write_all(b"\n").unwrap();
    stdout.flush().unwrap();
}
