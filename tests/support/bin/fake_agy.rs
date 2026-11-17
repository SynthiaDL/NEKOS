//! Headless CLI peer for Antigravity integration tests; never contacts a provider.
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Write},
    path::Path,
};
fn emit(value: &Value) {
    println!("{value}");
    io::stdout().flush().unwrap();
}
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |key: &str| {
        args.iter()
            .position(|v| v == key)
            .and_then(|i| args.get(i + 1))
            .map(String::as_str)
    };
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
    assert!(std::env::var_os("GEMINI_API_KEY").is_none());
    if model == "restore-missing" && arg("--conversation").is_some() {
        eprintln!("conversation not found");
        std::process::exit(1);
    }
    let id = arg("--conversation").map_or_else(|| uuid::Uuid::now_v7().to_string(), str::to_owned);
    emit(
        &json!({"event":"init","conversation_id":id,"init":{"agent":agent,"model":model,"tools":["run_command","view_file","finish"]}}),
    );
    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let line = line.unwrap();
        let input: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(input["event"], "user");
        let body = input["message"]["content"].as_str().unwrap();
        if let Some(dir) = body
            .split("EVIDENCE=")
            .nth(1)
            .and_then(|s| s.lines().next())
        {
            let dir = Path::new(dir);
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(
            dir.join(format!("{id}-{}.json", uuid::Uuid::now_v7())),
            json!({"args":args,"input":body,"agent":config,"schema":schema,"conversation":id,"pid":std::process::id()})
                .to_string(),
        )
        .unwrap();
        }
        if body.contains("PROBE_TOOL") {
            emit(
                &json!({"event":"step_update","step_update":{"conversation_id":id,"step_type":"tool","tool_name":"run_command","state":"ACTIVE"}}),
            );
            std::thread::sleep(std::time::Duration::from_secs(20));
        }
        if body.contains("PROBE_BAD_LINE") {
            println!("not json");
            return;
        }
        if body.contains("PROBE_NO_RESULT") {
            return;
        }
        if let Some(path) = body.split("READY=").nth(1).and_then(|s| s.lines().next()) {
            let path = std::path::Path::new(path);
            let pending = path.with_extension("pending");
            std::fs::write(&pending, std::process::id().to_string()).unwrap();
            std::fs::rename(pending, path).unwrap();
        }
        if body.contains("PROBE_SLEEP") {
            std::thread::sleep(std::time::Duration::from_secs(20));
        }
        if body.contains("PROBE_EXIT_FAILURE") {
            std::process::exit(1);
        }
        let properties = &schema["properties"];
        let mut result = if properties.get("narrative").is_some() {
            json!({"narrative":"fixture narrative"})
        } else if properties.get("rules").is_some() {
            json!({"rules":[]})
        } else if properties.get("passed").is_some() {
            json!({"passed":true,"review":"verified"})
        } else if properties.get("requires_revision").is_some() {
            let mut v = json!({"requires_revision":false,"review":"audited"});
            if properties.get("elapsed_minutes").is_some() {
                v["elapsed_minutes"] = Value::Null;
            }
            v
        } else {
            json!({"greeting":"hello"})
        };
        if properties.get("proposal_rejections").is_some() {
            result["proposal_rejections"] = json!([]);
        }
        if body.contains("PROBE_FINISH_METADATA") {
            result["toolAction"] = json!("Returning result");
            result["toolSummary"] = json!("Structured result");
        }
        let result = if body.contains("PROBE_EXTRA_FIELD") {
            let mut v = result;
            v["unexpected"] = json!(1);
            v
        } else {
            result
        };
        let usage = json!({"input_tokens":100,"cache_read_tokens":50,"output_tokens":20,"thinking_tokens":5,"total_tokens":120});
        for _ in 0..2 {
            emit(
                &json!({"event":"step_update","step_update":{"conversation_id":id,"step_index":7,"step_type":"agent_response","state":"DONE","usage":usage}}),
            );
        }
        // Real agy still reports the previous finish payload when a turn never calls finish.
        if !body.contains("PROBE_NO_FINISH") {
            emit(
                &json!({"event":"step_update","step_update":{"conversation_id":id,"step_index":8,"step_type":"finish","state":"DONE"}}),
            );
        }
        // Cumulative counters intentionally differ from this call's per-step usage.
        emit(
            &json!({"event":"result","result":{"conversation_id":id,"status":if body.contains("PROBE_ERROR") {"ERROR"} else {"SUCCESS"},"error":"fixture failure","structured_output":result,"response":"protocol metadata must not be parsed","usage":{"input_tokens":99999,"output_tokens":10000}}}),
        );
    }
}
