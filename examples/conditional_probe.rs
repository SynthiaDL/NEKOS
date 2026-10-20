//! Storage-free conditional-performance replay; does not modify gameplay or configuration.
use nekos::{
    inference::types::{StructuredClient, StructuredRequest},
    prompt_config::PromptConfig,
};
use serde_json::{Value, json};
use std::{path::Path, process::Command};

fn query(sql: &str) -> Value {
    let out = Command::new("sqlite3")
        .args(["-readonly", "-json", ".nekos/nekos_v2", sql])
        .output()
        .unwrap();
    assert!(out.status.success());
    serde_json::from_slice(&out.stdout).unwrap()
}

#[tokio::main]
async fn main() -> nekos::Result<()> {
    let turn: usize = std::env::args()
        .nth(1)
        .unwrap_or("6".into())
        .parse()
        .unwrap();
    let session = "01a105ed-781c-7b20-a6cc-82368b7f6ace";
    let p = PromptConfig::load(Path::new("prompts.toml"))?;
    let audit = p
        .corrector
        .audits
        .iter()
        .find(|a| a.name == "conditional_performance")
        .unwrap();
    let history = query(&format!(
        "SELECT t.turn_sequence,t.user_input,t.end_time,json_extract(n.payload_json,'$.narrative') FROM turns t JOIN commit_documents n ON n.turn_id=t.id AND n.kind='nekos.narrative' WHERE t.session_id='{session}' AND t.turn_sequence<{turn} AND t.turn_sequence>={} ORDER BY t.turn_sequence",
        turn.saturating_sub(p.corrector.sliding_window_turns)
    ));
    let rows = query(&format!(
        "SELECT t.user_input,g.output FROM turns t JOIN generation_attempts a ON a.linked_turn_id=t.id JOIN generation_stages g ON g.attempt_id=a.id WHERE t.session_id='{session}' AND t.turn_sequence={turn} AND g.stage='writer_draft'"
    ));
    let candidate: Value = serde_json::from_str(rows[0]["output"].as_str().unwrap())?;
    let schema = json!({"type":"object","properties":{"requires_revision":{"type":"boolean"},"review":{"type":"string"}},"required":["requires_revision","review"],"additionalProperties":false});
    let request = StructuredRequest { logical_context: None,
        name: "conditional_performance_probe".into(),
        instructions: p.corrector.instructions.replace("{{PLAYER_CHARACTER}}", "嘉祥"),
        developer_instructions: audit.question.replace("{{PLAYER_CHARACTER}}", "嘉祥"),
        input: serde_json::to_string(&json!({"player_character":"嘉祥","recent_committed_history":history,"current_user_input":rows[0]["user_input"],"writer_candidate":candidate}))?.into(),
        schema,
        options: nekos::inference::types::CallOptions::default(),
    };
    let dir = format!("analysis/conditional-gemini-01a105ed-turn{turn}");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        format!("{dir}/instructions.txt"),
        format!(
            "{}\n\n{}",
            request.instructions, request.developer_instructions
        ),
    )?;
    std::fs::write(format!("{dir}/input.json"), request.input.text())?;
    std::fs::write(
        format!("{dir}/schema.json"),
        serde_json::to_string_pretty(&request.schema)?,
    )?;
    let client = nekos::inference::backends::antigravity::AntigravityTransport::new(
        "agy".into(),
        "gemini-3.8-flash-medium".into(),
        "medium".into(),
    )?;
    let result = request.decode::<Value>(client.complete(&request).await?)?;
    let artifact = json!({"session":session,"turn":turn,"model":"gemini-3.8-flash-medium","effort":"medium","scope":"Original draft, current shared guide and unchanged conditional audit; recent committed window; no planner authority snapshot; no gameplay commit","value":result.value,"usage":result.usage,"duration_ms":result.metrics.duration_ms});
    std::fs::write(
        format!("{dir}/result.json"),
        serde_json::to_string_pretty(&artifact)?,
    )?;
    println!("{}", serde_json::to_string_pretty(&artifact)?);
    Ok(())
}
