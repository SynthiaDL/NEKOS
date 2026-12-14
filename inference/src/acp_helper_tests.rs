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
    assert_eq!(
        responses[1]["result"]["tools"][0]["_meta"]["antigravity/alwaysLoad"],
        true
    );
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
