//! Headless ACP CLI peer for Antigravity integration tests; never contacts a provider.

use nekos_test_fakes::{
    FakeBackend, assert_isolated_environment, build_structured_payload, handle_version_flag,
    load_control, next_turn_control, run_auth_hooks, sidecar_path, write_evidence,
    write_ready_marker,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
    time::Duration,
};

fn emit(value: &Value) {
    println!("{value}");
    io::stdout().flush().unwrap();
}

fn log_lifecycle(path: Option<&Path>, entry: &Value) {
    let Some(path) = path else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .expect("open fake_agy lifecycle log");
    serde_json::to_writer(&mut file, entry).expect("write lifecycle entry");
    file.write_all(b"\n").expect("write lifecycle newline");
}

fn load_plugin_schema_and_tool(cwd: &Path, agent_md: &str) -> (Value, String) {
    let plugin_line = agent_md
        .lines()
        .skip_while(|line| line.trim() != "plugins:")
        .nth(1)
        .expect("agent frontmatter must list plugins entry");
    let raw_path = plugin_line
        .trim()
        .strip_prefix("- ")
        .expect("plugins entry must start with `- `");
    let plugin_dir_str: String =
        serde_json::from_str(raw_path).unwrap_or_else(|_| raw_path.trim_matches('"').to_owned());
    let plugin_dir = PathBuf::from(&plugin_dir_str);
    #[cfg(windows)]
    let plugin_dir = {
        assert!(
            plugin_dir.is_relative(),
            "ACP expects an agent-relative plugin path on Windows"
        );
        cwd.join(".agents/agents").join(plugin_dir)
    };
    let plugin_name = plugin_dir
        .file_name()
        .and_then(|s| s.to_str())
        .expect("plugin dir name")
        .to_owned();
    let plugin_manifest: Value = serde_json::from_str(
        &std::fs::read_to_string(plugin_dir.join("plugin.json")).expect("plugin.json"),
    )
    .expect("valid plugin.json");
    assert_eq!(plugin_manifest["name"], plugin_name);

    let mcp_config: Value = serde_json::from_str(
        &std::fs::read_to_string(plugin_dir.join("mcp_config.json")).expect("mcp_config.json"),
    )
    .expect("valid mcp_config.json");
    let out_server = &mcp_config["mcpServers"]["out"];
    assert_eq!(out_server["tools"]["emit_result"]["eager"], true);
    let schema_path = out_server["args"][1]
        .as_str()
        .expect("mcp_config args[1] schema path");
    let schema: Value = serde_json::from_str(
        &std::fs::read_to_string(schema_path).expect("read plugin schema.json"),
    )
    .expect("valid plugin schema.json");

    let hooks: Value = serde_json::from_str(
        &std::fs::read_to_string(cwd.join(".agents/hooks.json")).expect("read hooks.json"),
    )
    .expect("valid hooks.json");
    let post_cmd = hooks["nekos-single-call"]["PostInvocation"][0]["command"]
        .as_str()
        .expect("PostInvocation command");
    assert!(
        post_cmd.contains("post-invocation"),
        "unexpected PostInvocation command: {post_cmd}"
    );

    (schema, format!("mcp_{plugin_name}_out_emit_result"))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let invoked = PathBuf::from(&args[0]);
    let arg = |key: &str| {
        args.iter()
            .position(|v| v == key)
            .and_then(|i| args.get(i + 1))
            .map(String::as_str)
    };

    assert_isolated_environment();
    let initial_control = load_control(&invoked);
    if handle_version_flag(&args, &initial_control, FakeBackend::Antigravity) {
        return;
    }

    // `backend auth antigravity login` spawns the binary with no arguments.
    if args.len() == 1 {
        let code = run_auth_hooks(&initial_control.auth, "login");
        if code != 0 {
            std::process::exit(code);
        }
        return;
    }

    // `agy conversations clean --yes <id...>`
    if args.get(1).map(String::as_str) == Some("conversations")
        && args.get(2).map(String::as_str) == Some("clean")
    {
        assert!(args.iter().any(|v| v == "--yes"));
        let ids: Vec<String> = args
            .iter()
            .skip(3)
            .filter(|a| !a.starts_with('-'))
            .cloned()
            .collect();
        log_lifecycle(
            initial_control.init.lifecycle_log_file.as_deref(),
            &json!({
                "method": "conversations/clean",
                "ids": ids,
                "pid": std::process::id(),
            }),
        );
        if let Some(store) = initial_control.cleanup_store {
            for id in &ids {
                if !store.join(id).is_file() {
                    eprintln!("Error: conversation \"{id}\" not found");
                    std::process::exit(1);
                }
            }
            let mut failures = 0;
            for id in ids {
                if std::fs::File::open(store.join(format!("{id}.locked")))
                    .is_ok_and(|file| file.try_lock().is_err())
                {
                    println!("Warning: delete {id}: file in use");
                    failures += 1;
                } else {
                    std::fs::remove_file(store.join(id)).unwrap();
                }
            }
            if failures > 0 {
                eprintln!("Error: {failures} error(s) occurred during delete");
                std::process::exit(1);
            }
        }
        return;
    }

    assert_eq!(args.get(1).map(String::as_str), Some("acp"));
    assert!(args.iter().any(|v| v == "--stdio"));
    assert!(
        args.iter()
            .any(|v| v == "--include-default-customizations=false")
    );
    assert!(args.iter().any(|v| v == "--dangerously-skip-permissions"));
    // Model a database handle held for the entire ACP worker lifetime.
    let mut _held_locks = Vec::new();
    if let Some(store) = &initial_control.cleanup_store {
        for entry in std::fs::read_dir(store).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "locked") {
                let file = std::fs::File::open(path).unwrap();
                file.try_lock().unwrap();
                _held_locks.push(file);
            }
        }
    }
    let agent = arg("--agent").expect("missing --agent");
    let cwd = std::env::current_dir().unwrap();
    let agent_md =
        std::fs::read_to_string(cwd.join(".agents/agents").join(format!("{agent}.md"))).unwrap();
    assert!(agent_md.contains("inheritMcp: false"));
    assert!(agent_md.contains("excludeDefaultComponents: true"));
    assert!(agent_md.contains("commandExecutionPolicy: \"off\""));
    let (schema, tool_name) = load_plugin_schema_and_tool(&cwd, &agent_md);

    if let Some(pid_file) = &initial_control.init.pid_file {
        write_ready_marker(pid_file);
    }

    let lifecycle_path = initial_control.init.lifecycle_log_file.clone();
    let mut initialized = false;
    let mut local_sessions = std::collections::HashSet::<String>::new();
    let mut session_system: HashMap<String, String> = HashMap::new();
    let mut session_effort = HashMap::<String, Value>::new();
    let mut session_model: HashMap<String, String> = HashMap::new();
    let mut active_prompts: HashMap<String, std::sync::Arc<std::sync::atomic::AtomicBool>> =
        HashMap::new();

    for line in io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            continue;
        };
        let id = message.get("id").cloned();
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        if method != "initialize" && !initialized {
            if let Some(id) = id {
                emit(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": -32000, "message": "request before initialize"},
                }));
            }
            continue;
        }

        if matches!(method, "session/new" | "session/resume" | "session/fork") {
            let servers = params["mcpServers"]
                .as_array()
                .expect("ACP preload declarations");
            assert_eq!(servers.len(), 1);
            let server = &servers[0];
            assert_eq!(
                format!("mcp_{}_emit_result", server["name"].as_str().unwrap()),
                tool_name
            );
            assert_eq!(server["args"][0], "mcp");
            assert!(Path::new(server["command"].as_str().unwrap()).is_file());
            let declared: Value = serde_json::from_slice(
                &std::fs::read(server["args"][1].as_str().unwrap()).unwrap(),
            )
            .unwrap();
            assert_eq!(declared, schema);
        }
        match method {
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
                    std::thread::sleep(Duration::from_millis(delay));
                }
                initialized = true;
                let session_caps = if control.init.omit_fork_capability {
                    json!({ "resume": {}, "close": {} })
                } else {
                    json!({ "resume": {}, "close": {}, "fork": {} })
                };
                emit(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": 1,
                        "agentCapabilities": {
                            "sessionCapabilities": session_caps,
                            "_meta": {
                                "antigravity": {
                                    "systemPrompt": { "append": true }
                                }
                            }
                        }
                    }
                }));
            }
            "session/new" => {
                let sid = uuid::Uuid::now_v7().to_string();
                local_sessions.insert(sid.clone());
                let append = params
                    .pointer("/_meta/antigravity/systemPrompt/append")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                session_system.insert(sid.clone(), append.clone());
                log_lifecycle(
                    lifecycle_path.as_deref(),
                    &json!({
                        "method": "session/new",
                        "sessionId": sid,
                        "systemPromptAppend": append,
                        "pid": std::process::id(),
                    }),
                );
                emit(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "sessionId": sid }
                }));
            }
            "session/resume" => {
                let control = load_control(&invoked);
                let sid = params["sessionId"].as_str().unwrap_or("").to_owned();
                if control.restore_missing && !local_sessions.contains(&sid) {
                    emit(&json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {"code": -32000, "message": format!("session not found: {sid}")},
                    }));
                    continue;
                }
                local_sessions.insert(sid.clone());
                let append = params
                    .pointer("/_meta/antigravity/systemPrompt/append")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                session_system.insert(sid.clone(), append.clone());
                log_lifecycle(
                    lifecycle_path.as_deref(),
                    &json!({
                        "method": "session/resume",
                        "sessionId": sid,
                        "systemPromptAppend": append,
                        "pid": std::process::id(),
                    }),
                );
                emit(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "sessionId": sid }
                }));
            }
            "session/fork" => {
                let control = load_control(&invoked);
                let parent_id = params["sessionId"].as_str().unwrap_or("").to_owned();
                if control.restore_missing && !local_sessions.contains(&parent_id) {
                    emit(&json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {"code": -32000, "message": format!("session not found: {parent_id}")},
                    }));
                    continue;
                }
                let fork_id = uuid::Uuid::now_v7().to_string();
                local_sessions.insert(fork_id.clone());
                let append = params
                    .pointer("/_meta/antigravity/systemPrompt/append")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                session_system.insert(fork_id.clone(), append.clone());
                log_lifecycle(
                    lifecycle_path.as_deref(),
                    &json!({
                        "method": "session/fork",
                        "parentSessionId": parent_id,
                        "sessionId": fork_id,
                        "systemPromptAppend": append,
                        "pid": std::process::id(),
                    }),
                );
                emit(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "sessionId": fork_id }
                }));
            }
            "session/set_config_option" => {
                assert_eq!(params["configId"], "thought_level");
                let sid = params["sessionId"].as_str().unwrap();
                session_effort.insert(sid.to_owned(), params["value"].clone());
                emit(&json!({"jsonrpc":"2.0","id":id,"result":{"configOptions":[
                    {"id":"thought_level","currentValue":params["value"]}
                ]}}));
            }
            "session/set_model" => {
                let sid = params["sessionId"].as_str().unwrap_or("").to_owned();
                let model = params["modelId"].as_str().unwrap_or("").to_owned();
                session_model.insert(sid.clone(), model.clone());
                log_lifecycle(
                    lifecycle_path.as_deref(),
                    &json!({
                        "method": "session/set_model",
                        "sessionId": sid,
                        "modelId": model,
                        "pid": std::process::id(),
                    }),
                );
                emit(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {}
                }));
            }
            "session/close" => {
                let sid = params["sessionId"].as_str().unwrap_or("").to_owned();
                log_lifecycle(
                    lifecycle_path.as_deref(),
                    &json!({
                        "method": "session/close",
                        "sessionId": sid,
                        "pid": std::process::id(),
                    }),
                );
                emit(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {}
                }));
            }
            "session/cancel" => {
                let sid = params["sessionId"].as_str().unwrap_or("").to_owned();
                if let Some(flag) = active_prompts.remove(&sid) {
                    flag.store(true, std::sync::atomic::Ordering::SeqCst);
                }
                log_lifecycle(
                    lifecycle_path.as_deref(),
                    &json!({
                        "method": "session/cancel",
                        "sessionId": sid,
                        "pid": std::process::id(),
                    }),
                );
            }
            "session/prompt" => {
                let sid = params["sessionId"].as_str().unwrap_or("").to_owned();
                let prompt_text = params["prompt"]
                    .as_array()
                    .and_then(|arr| arr.first())
                    .and_then(|part| part.get("text"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let (control, turn) = next_turn_control(&invoked);
                let sys_append = session_system.get(&sid).cloned().unwrap_or_default();
                let model = session_model.get(&sid).cloned().unwrap_or_default();
                if let Some(dir) = turn
                    .evidence_dir
                    .as_deref()
                    .or(control.evidence_dir.as_deref())
                {
                    write_evidence(
                        dir,
                        &format!("{}-{sid}.json", uuid::Uuid::now_v7()),
                        &json!({
                            "effort": session_effort.get(&sid),
                            "args": args,
                            "input": prompt_text,
                            "agent": format!("{agent_md}\n{sys_append}"),
                            "system_prompt_append": sys_append,
                            "schema": schema,
                            "conversation": sid,
                            "model": model,
                            "pid": std::process::id(),
                        }),
                    );
                }

                if let Some(path) = &turn.ready_file {
                    write_ready_marker(path);
                }
                if let Some(delay_ms) = turn.delay_ms {
                    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                    active_prompts.insert(sid.clone(), cancelled.clone());
                    let schema_clone = schema.clone();
                    let tool_clone = tool_name.clone();
                    let sid_clone = sid.clone();
                    let id_clone = id.clone();
                    std::thread::spawn(move || {
                        let deadline = std::time::Instant::now() + Duration::from_millis(delay_ms);
                        while std::time::Instant::now() < deadline {
                            if cancelled.load(std::sync::atomic::Ordering::SeqCst) {
                                emit(&json!({
                                    "jsonrpc": "2.0",
                                    "id": id_clone,
                                    "result": { "stopReason": "cancelled" }
                                }));
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        if cancelled.load(std::sync::atomic::Ordering::SeqCst) {
                            emit(&json!({
                                "jsonrpc": "2.0",
                                "id": id_clone,
                                "result": { "stopReason": "cancelled" }
                            }));
                            return;
                        }
                        if !turn.omit_finish && !turn.missing_output {
                            let payload = build_structured_payload(&schema_clone, &turn);
                            emit(&json!({
                                "jsonrpc": "2.0",
                                "method": "session/update",
                                "params": {
                                    "sessionId": sid_clone,
                                    "update": {
                                        "sessionUpdate": "tool_call",
                                        "toolCallId": format!("call_{}", uuid::Uuid::now_v7()),
                                        "name": tool_clone,
                                        "rawInput": payload,
                                    }
                                }
                            }));
                        }
                        emit(&json!({
                            "jsonrpc": "2.0",
                            "id": id_clone,
                            "result": {
                                "stopReason": "end_turn",
                                "usage": {
                                    "inputTokens": 100,
                                    "cachedReadTokens": 50,
                                    "cachedWriteTokens": 0,
                                    "outputTokens": 20,
                                    "thoughtTokens": 5,
                                    "totalTokens": 120
                                }
                            }
                        }));
                    });
                    continue;
                }
                if turn.bad_line {
                    println!("not json");
                    io::stdout().flush().unwrap();
                    return;
                }
                if turn.eof {
                    return;
                }
                if let Some(code) = turn.exit_code {
                    std::process::exit(code);
                }
                if turn.result_error {
                    emit(&json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {"code": -32000, "message": "fixture failure"},
                    }));
                    continue;
                }

                for _ in 0..turn.sibling_tool_calls {
                    emit(&json!({
                        "jsonrpc": "2.0", "method": "session/update",
                        "params": {"sessionId": "sibling", "update": {
                            "sessionUpdate": "tool_call", "name": tool_name, "rawInput": {}
                        }}
                    }));
                }
                if turn.emit_forbidden_tool {
                    emit(&json!({
                        "jsonrpc": "2.0",
                        "method": "session/update",
                        "params": {
                            "sessionId": sid,
                            "update": {
                                "sessionUpdate": "tool_call",
                                "toolCallId": "call_forbidden",
                                "name": "run_command",
                                "rawInput": { "CommandLine": "id" }
                            }
                        }
                    }));
                }

                if !turn.omit_finish && !turn.missing_output {
                    let payload = build_structured_payload(&schema, &turn);
                    emit(&json!({
                        "jsonrpc": "2.0",
                        "method": "session/update",
                        "params": {
                            "sessionId": sid,
                            "update": {
                                "sessionUpdate": "tool_call",
                                "toolCallId": format!("call_{}", uuid::Uuid::now_v7()),
                                "name": tool_name,
                                "rawInput": payload,
                            }
                        }
                    }));
                }

                emit(&json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "stopReason": "end_turn",
                        "usage": {
                            "inputTokens": 100,
                            "cachedReadTokens": 50,
                            "cachedWriteTokens": 0,
                            "outputTokens": 20,
                            "thoughtTokens": 5,
                            "totalTokens": 120
                        }
                    }
                }));
            }
            other => {
                if let Some(id) = id {
                    emit(&json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {"code": -32601, "message": format!("method not found: {other}")},
                    }));
                }
            }
        }
    }
}
