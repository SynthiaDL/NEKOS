//! Deterministic Claude Code stdio peer; never contacts a model.

use nekos_test_fakes::{
    FakeBackend, assert_isolated_environment, build_structured_payload, handle_version_flag,
    load_control, next_turn_control, run_auth_hooks, write_evidence, write_ready_marker,
};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Write},
    path::PathBuf,
    time::Duration,
};

fn emit(value: &Value) {
    println!("{value}");
    io::stdout().flush().unwrap();
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let invoked = PathBuf::from(&args[0]);
    let arg = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .map(String::as_str)
    };

    assert_isolated_environment();
    let initial_control = load_control(&invoked);
    if handle_version_flag(&args, &initial_control, FakeBackend::Claude) {
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "auth") {
        let sub = args.get(pos + 1).map_or("auth", String::as_str);
        let code = run_auth_hooks(&initial_control.auth, "auth");
        if initial_control.auth.stdout.is_none() && sub == "status" {
            let logged_in = initial_control.auth.logged_in.unwrap_or(true);
            let auth_method = initial_control
                .auth
                .auth_method
                .as_deref()
                .unwrap_or("claude.ai");
            emit(&json!({"loggedIn": logged_in, "authMethod": auth_method}));
        }
        if code != 0 {
            std::process::exit(code);
        }
        return;
    }

    for flag in [
        "-p",
        "--safe-mode",
        "--strict-mcp-config",
        "--no-chrome",
        "--disable-slash-commands",
        "--verbose",
    ] {
        assert!(args.iter().any(|a| a == flag), "missing flag {flag}");
    }
    assert_eq!(arg("--tools"), Some(""));
    assert_eq!(arg("--setting-sources"), Some(""));
    assert_eq!(arg("--permission-mode"), Some("dontAsk"));
    assert_eq!(arg("--input-format"), Some("stream-json"));
    assert_eq!(arg("--output-format"), Some("stream-json"));

    let schema: Value = serde_json::from_str(arg("--json-schema").unwrap()).unwrap();
    let system = std::fs::read_to_string(arg("--system-prompt-file").unwrap()).unwrap();
    let id = arg("--resume").or_else(|| arg("--session-id")).unwrap();
    let model = arg("--model").unwrap();
    let marker = std::env::current_dir()
        .unwrap()
        .join(format!("session-{id}"));
    if arg("--resume").is_some() && (initial_control.restore_missing || !marker.exists()) {
        eprintln!("No conversation found with session ID: {id}");
        return;
    }
    std::fs::write(marker, "session exists").unwrap();

    let mut calls = 0_u64;
    for line in io::stdin().lock().lines() {
        let event: Value = serde_json::from_str(&line.unwrap()).unwrap();
        assert_eq!(event["type"], "user");
        assert_eq!(event["message"]["role"], "user");
        let body = event["message"]["content"].as_str().unwrap();
        calls += 1;

        let (control, turn) = next_turn_control(&invoked);
        if let Some(dir) = turn
            .evidence_dir
            .as_deref()
            .or(control.evidence_dir.as_deref())
        {
            write_evidence(
                dir,
                &format!("{id}-{}.json", uuid::Uuid::now_v7()),
                &json!({
                    "input": body,
                    "args": args,
                    "agent": system,
                    "schema": schema,
                    "conversation": id,
                    "pid": std::process::id(),
                }),
            );
        }

        let tools = if turn.advertise_unexpected_tool {
            json!(["Read", "StructuredOutput"])
        } else {
            json!(["StructuredOutput"])
        };
        emit(&json!({
            "type": "system",
            "subtype": "init",
            "session_id": id,
            "model": model,
            "tools": tools,
        }));

        if turn.emit_forbidden_tool {
            emit(&json!({
                "type": "assistant",
                "session_id": id,
                "message": {"content": [{"type": "tool_use", "name": "Bash"}]},
            }));
        }
        if turn.bad_line {
            println!("bad line");
            return;
        }
        if turn.eof {
            return;
        }
        if let Some(code) = turn.exit_code {
            std::process::exit(code);
        }
        if let Some(path) = &turn.ready_file {
            write_ready_marker(path);
        }
        if let Some(delay_ms) = turn.delay_ms {
            std::thread::sleep(Duration::from_millis(delay_ms));
        }

        let result = build_structured_payload(&schema, &turn);
        let mut usage = json!({
            "input_tokens": 100,
            "cache_read_input_tokens": 40,
            "cache_creation_input_tokens": 10,
            "output_tokens": 20,
            "output_tokens_details": {"thinking_tokens": 5},
            "iterations": [{
                "input_tokens": 100,
                "cache_read_input_tokens": 40,
                "cache_creation_input_tokens": 10,
            }],
        });
        if turn.multi_step_usage {
            // A smaller final iteration must not hide the pre-compaction peak.
            usage["iterations"] = json!([
                {"input_tokens":120,"cache_read_input_tokens":50,"cache_creation_input_tokens":10},
                {"input_tokens":80,"cache_read_input_tokens":30,"cache_creation_input_tokens":10}
            ]);
            usage["input_tokens"] = json!(200);
            usage["cache_read_input_tokens"] = json!(80);
            usage["cache_creation_input_tokens"] = json!(20);
            usage["output_tokens"] = json!(40);
        }

        // Repeated assistant events must not duplicate billing; modelUsage is cumulative.
        for _ in 0..2 {
            emit(&json!({
                "type": "assistant",
                "session_id": id,
                "message": {
                    "content": [{"type": "tool_use", "name": "StructuredOutput"}],
                    "usage": usage,
                },
            }));
        }
        emit(&json!({
            "type": "result",
            "session_id": if turn.wrong_session { "wrong" } else { id },
            "subtype": if turn.result_error { "error_during_execution" } else { "success" },
            "is_error": turn.result_error,
            "errors": ["fixture failure"],
            "structured_output": result,
            "usage": usage,
            "modelUsage": {
                "fixture": {
                    "inputTokens": calls * 99_999,
                    "outputTokens": calls * 10_000,
                }
            },
            "result": "plain text is never the payload",
        }));
    }
}
