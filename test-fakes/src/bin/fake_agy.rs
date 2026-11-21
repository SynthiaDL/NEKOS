//! Headless CLI peer for Antigravity integration tests; never contacts a provider.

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

    assert!(args.iter().any(|v| v == "--disable-slash-commands"));
    assert_eq!(arg("--input-format"), Some("stream-json"));
    assert_eq!(arg("--output-format"), Some("stream-json"));
    let agent = arg("--agent").unwrap();
    let model = arg("--model").unwrap();
    let schema: Value = serde_json::from_str(arg("--json-schema").unwrap()).unwrap();
    let cwd = std::env::current_dir().unwrap();
    let config =
        std::fs::read_to_string(cwd.join(".agents/agents").join(format!("{agent}.md"))).unwrap();
    assert!(config.contains("tools: [finish]"));
    assert!(config.contains("inheritMcp: false"));
    assert!(config.contains("excludeDefaultComponents: true"));

    if initial_control.restore_missing && arg("--conversation").is_some() {
        eprintln!("conversation not found");
        std::process::exit(1);
    }

    let control = load_control(&invoked);
    if let Some(delay_ms) = control.init.delay_ms {
        std::thread::sleep(Duration::from_millis(delay_ms));
    }
    let id = arg("--conversation").map_or_else(|| uuid::Uuid::now_v7().to_string(), str::to_owned);
    emit(&json!({
        "event": "init",
        "conversation_id": id,
        "init": {
            "agent": agent,
            "model": model,
            "tools": ["run_command", "view_file", "finish"],
        },
    }));

    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let line = line.unwrap();
        let input: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(input["event"], "user");
        let body = input["message"]["content"].as_str().unwrap();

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
                    "args": args,
                    "input": body,
                    "agent": config,
                    "schema": schema,
                    "conversation": id,
                    "pid": std::process::id(),
                }),
            );
        }

        if turn.emit_forbidden_tool {
            emit(&json!({
                "event": "step_update",
                "step_update": {
                    "conversation_id": id,
                    "step_type": "tool",
                    "tool_name": "run_command",
                    "state": "ACTIVE",
                },
            }));
            std::thread::sleep(Duration::from_secs(20));
        }
        if turn.bad_line {
            println!("not json");
            return;
        }
        if turn.eof {
            return;
        }
        if let Some(path) = &turn.ready_file {
            write_ready_marker(path);
        }
        if let Some(delay_ms) = turn.delay_ms {
            std::thread::sleep(Duration::from_millis(delay_ms));
        }
        if let Some(code) = turn.exit_code {
            std::process::exit(code);
        }

        let result = build_structured_payload(&schema, &turn);
        let usage = json!({
            "input_tokens": 100,
            "cache_read_tokens": 50,
            "output_tokens": 20,
            "thinking_tokens": 5,
            "total_tokens": 120,
        });
        for _ in 0..2 {
            emit(&json!({
                "event": "step_update",
                "step_update": {
                    "conversation_id": id,
                    "step_index": 7,
                    "step_type": "agent_response",
                    "state": "DONE",
                    "usage": usage,
                },
            }));
        }
        // Real agy still reports the previous finish payload when a turn never calls finish.
        if !turn.omit_finish {
            emit(&json!({
                "event": "step_update",
                "step_update": {
                    "conversation_id": id,
                    "step_index": 8,
                    "step_type": "finish",
                    "state": "DONE",
                },
            }));
        }
        // Cumulative counters intentionally differ from this call's per-step usage.
        emit(&json!({
            "event": "result",
            "result": {
                "conversation_id": id,
                "status": if turn.result_error { "ERROR" } else { "SUCCESS" },
                "error": "fixture failure",
                "structured_output": result,
                "response": "protocol metadata must not be parsed",
                "usage": {"input_tokens": 99_999, "output_tokens": 10_000},
            },
        }));
    }
}
