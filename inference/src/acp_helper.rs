//! Minimal stdio helper for Antigravity ACP structured output (`mcp`) and
//! single-call termination (`post-invocation`).
//!
//! Lives inside `nekos-inference` so all protocol logic stays business-neutral
//! and unit-tested, with the same entry point in the main executable and the standalone helper.

use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, BufRead, Write},
    path::Path,
    process::ExitCode,
};

const POST_INVOCATION_RESPONSE: &str = "{\"terminationBehavior\":\"terminate\"}\n";
const TOOL_NAME: &str = "emit_result";

pub fn main_exit_code() -> ExitCode {
    match run(env::args_os().skip(1)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            let _ = writeln!(io::stderr(), "nekos-acp-helper: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<(), String> {
    let Some(command) = args.next() else {
        return Err("missing subcommand (expected `mcp <schema-file>` or `post-invocation`)".into());
    };
    match command.to_str() {
        Some("post-invocation") => {
            if args.next().is_some() {
                return Err("`post-invocation` accepts no arguments".into());
            }
            let mut stdout = io::stdout().lock();
            stdout
                .write_all(POST_INVOCATION_RESPONSE.as_bytes())
                .and_then(|()| stdout.flush())
                .map_err(|error| format!("failed to write post-invocation response: {error}"))
        }
        Some("mcp") => {
            let Some(schema_path) = args.next() else {
                return Err("`mcp` requires a schema file path".into());
            };
            if args.next().is_some() {
                return Err("`mcp` accepts exactly one schema file path".into());
            }
            let schema = load_schema(Path::new(&schema_path))?;
            let stdin = io::stdin();
            let stdout = io::stdout();
            serve_mcp_stdio(stdin.lock(), stdout.lock(), &schema)
        }
        _ => Err("unknown subcommand (expected `mcp <schema-file>` or `post-invocation`)".into()),
    }
}

fn load_schema(path: &Path) -> Result<Value, String> {
    let raw = fs::read_to_string(path)
        .map_err(|error| format!("failed to read schema {}: {error}", path.display()))?;
    let schema: Value = serde_json::from_str(&raw)
        .map_err(|error| format!("invalid JSON schema {}: {error}", path.display()))?;
    if !schema.is_object() {
        return Err(format!("schema {} must be a JSON object", path.display()));
    }
    Ok(schema)
}

fn serve_mcp_stdio(
    reader: impl BufRead,
    mut writer: impl Write,
    schema: &Value,
) -> Result<(), String> {
    for line in reader.lines() {
        let line = line.map_err(|error| format!("failed to read stdin: {error}"))?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(trimmed) {
            Ok(value) => value,
            Err(error) => {
                let response = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": {
                        "code": -32700,
                        "message": format!("parse error: {error}"),
                    }
                });
                write_json_line(&mut writer, &response)?;
                continue;
            }
        };
        if let Some(response) = handle_mcp_message(&message, schema) {
            write_json_line(&mut writer, &response)?;
        }
    }
    Ok(())
}

fn write_json_line(writer: &mut impl Write, value: &Value) -> Result<(), String> {
    serde_json::to_writer(&mut *writer, value)
        .map_err(|error| format!("failed to encode response: {error}"))?;
    writer
        .write_all(b"\n")
        .and_then(|()| writer.flush())
        .map_err(|error| format!("failed to flush stdout: {error}"))
}

fn handle_mcp_message(message: &Value, schema: &Value) -> Option<Value> {
    let id = message.get("id")?.clone();
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").unwrap_or(&Value::Null);
    match method {
        "initialize" => {
            let protocol = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2025-03-26");
            Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": protocol,
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "nekos-acp-helper",
                        "version": env!("CARGO_PKG_VERSION"),
                    }
                }
            }))
        }
        "ping" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        })),
        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": [
                    {
                        "name": TOOL_NAME,
                        "description": "Emit the final structured JSON result matching the required schema.",
                        "inputSchema": schema,
                    }
                ]
            }
        })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            if name == TOOL_NAME {
                Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": "ACCEPTED" }],
                        "isError": false
                    }
                }))
            } else {
                Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": format!("unknown tool: {name}") }],
                        "isError": true
                    }
                }))
            }
        }
        _ => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": -32601,
                "message": format!("method not found: {method}")
            }
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_stdio_handles_initialize_list_call_and_notifications() {
        let schema = json!({
            "type": "object",
            "properties": { "narrative": { "type": "string" } },
            "required": ["narrative"],
            "additionalProperties": false
        });
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-03-26\"}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\",\"params\":{}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"emit_result\",\"arguments\":{\"narrative\":\"ok\"}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"tools/call\",\"params\":{\"name\":\"other\",\"arguments\":{}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"unknown/method\"}\n",
        );
        let mut out = Vec::new();
        serve_mcp_stdio(io::Cursor::new(input.as_bytes()), &mut out, &schema).unwrap();
        let responses: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(responses.len(), 5);
        assert_eq!(responses[0]["id"], 1);
        assert_eq!(responses[0]["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(responses[1]["id"], 2);
        assert_eq!(responses[1]["result"]["tools"][0]["name"], "emit_result");
        assert_eq!(responses[1]["result"]["tools"][0]["inputSchema"], schema);
        assert_eq!(responses[2]["id"], 3);
        assert_eq!(responses[2]["result"]["isError"], false);
        assert_eq!(responses[3]["id"], 4);
        assert_eq!(responses[3]["result"]["isError"], true);
        assert_eq!(responses[4]["id"], 5);
        assert_eq!(responses[4]["error"]["code"], -32601);
    }

    #[test]
    fn post_invocation_payload_is_valid_terminate_json() {
        let parsed: Value = serde_json::from_str(POST_INVOCATION_RESPONSE).unwrap();
        assert_eq!(parsed["terminationBehavior"], "terminate");
    }
}
