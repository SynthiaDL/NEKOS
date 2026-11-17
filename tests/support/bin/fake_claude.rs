//! Deterministic Claude Code stdio peer; never contacts a model.
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};
fn emit(value: &Value) {
    println!("{value}");
    io::stdout().flush().unwrap();
}
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .map(String::as_str)
    };
    for (key, _) in std::env::vars() {
        assert!(!key.starts_with("ANTHROPIC_"));
        assert!(!key.starts_with("CLAUDE_CODE_USE_"));
        assert!(!key.starts_with("CLAUDE_CODE_OAUTH_"));
    }
    if args.iter().any(|a| a == "auth") {
        // A fixture can opt in to observing authentication across shared clients.
        let calls = std::path::Path::new(&args[0]).with_extension("auth-calls");
        if calls.exists() {
            let mut calls = std::fs::OpenOptions::new()
                .append(true)
                .open(calls)
                .unwrap();
            writeln!(calls, "auth").unwrap();
        }
        emit(&json!({"loggedIn":true,"authMethod":"claude.ai"}));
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
        assert!(args.iter().any(|a| a == flag));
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
    if arg("--resume").is_some() && (model == "restore-missing" || !marker.exists()) {
        eprintln!("No conversation found with session ID: {id}");
        return;
    }
    std::fs::write(marker, "session exists").unwrap();
    let mut calls = 0;
    for line in io::stdin().lock().lines() {
        let event: Value = serde_json::from_str(&line.unwrap()).unwrap();
        assert_eq!(event["type"], "user");
        assert_eq!(event["message"]["role"], "user");
        let body = event["message"]["content"].as_str().unwrap();
        calls += 1;
        if let Some(dir) = body
            .rsplit("EVIDENCE=")
            .next()
            .filter(|_| body.contains("EVIDENCE="))
            .and_then(|s| s.lines().next())
        {
            let dir = std::path::Path::new(dir);
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join(format!("{id}-{}.json", uuid::Uuid::now_v7())),
                json!({"input":body,"args":args,"agent":system,"schema":schema,"conversation":id,"pid":std::process::id()}).to_string()).unwrap();
        }
        let tools = if body.contains("PROBE_ENABLED_TOOL") {
            json!(["Read", "StructuredOutput"])
        } else {
            json!(["StructuredOutput"])
        };
        emit(
            &json!({"type":"system","subtype":"init","session_id":id,"model":model,"tools":tools}),
        );
        if body.contains("PROBE_TOOL") {
            emit(
                &json!({"type":"assistant","session_id":id,"message":{"content":[{"type":"tool_use","name":"Bash"}]}}),
            );
        }
        if body.contains("PROBE_BAD_LINE") {
            println!("bad line");
            return;
        }
        if body.contains("PROBE_NO_RESULT") {
            return;
        }
        if body.contains("PROBE_EXIT_FAILURE") {
            std::process::exit(1);
        }
        if let Some(path) = body.split("READY=").nth(1).and_then(|s| s.lines().next()) {
            let path = std::path::Path::new(path);
            let pending = path.with_extension("pending");
            std::fs::write(&pending, std::process::id().to_string()).unwrap();
            std::fs::rename(pending, path).unwrap();
        }
        if body.contains("PROBE_SLEEP") {
            std::thread::sleep(std::time::Duration::from_secs(180));
        }
        if body.contains("PROBE_DELAY") {
            std::thread::sleep(std::time::Duration::from_millis(350));
        }
        let props = &schema["properties"];
        let mut result = if props.get("narrative").is_some() {
            json!({"narrative":"fixture narrative"})
        } else if props.get("rules").is_some() {
            json!({"rules":[]})
        } else if props.get("passed").is_some() {
            json!({"passed":true,"review":"verified"})
        } else if props.get("requires_revision").is_some() {
            let mut value = json!({"requires_revision":false,"review":"audited"});
            for key in ["elapsed_minutes"] {
                if props.get(key).is_some() {
                    value[key] = Value::Null;
                }
            }
            value
        } else {
            json!({"greeting":"hello"})
        };
        if props.get("proposal_rejections").is_some() {
            result["proposal_rejections"] = json!([]);
        }
        if body.contains("PROBE_EXTRA_FIELD") {
            result["unexpected"] = json!(1);
        }
        if body.contains("PROBE_WRONG_SCHEMA") {
            result = json!({"wrong":true});
        }
        if body.contains("PROBE_MISSING_OUTPUT") {
            result = Value::Null;
        }
        let mut usage = json!({"input_tokens":100,"cache_read_input_tokens":40,"cache_creation_input_tokens":10,
            "output_tokens":20,"output_tokens_details":{"thinking_tokens":5},"iterations":[{"input_tokens":100,"cache_read_input_tokens":40,"cache_creation_input_tokens":10}]});
        if body.contains("PROBE_MULTI_STEP") {
            usage["input_tokens"] = json!(200);
            usage["cache_read_input_tokens"] = json!(80);
            usage["cache_creation_input_tokens"] = json!(20);
            usage["output_tokens"] = json!(40);
        }
        // Repeated assistant events must not duplicate billing; modelUsage is cumulative.
        for _ in 0..2 {
            emit(
                &json!({"type":"assistant","session_id":id,"message":{"content":[{"type":"tool_use","name":"StructuredOutput"}],"usage":usage}}),
            );
        }
        emit(
            &json!({"type":"result","session_id":if body.contains("PROBE_WRONG_SESSION") { "wrong" } else { id },
            "subtype":if body.contains("PROBE_ERROR") { "error_during_execution" } else { "success" },
            "is_error":body.contains("PROBE_ERROR"),"errors":["fixture failure"],"structured_output":result,
            "usage":usage,"modelUsage":{"fixture":{"inputTokens":calls*99999,"outputTokens":calls*10000}},
            "result":"plain text is never the payload"}),
        );
    }
}
