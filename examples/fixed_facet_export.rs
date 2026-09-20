//! Export a saved selection and its ancestor-only inputs from a disposable DB copy.
use nekos::{
    facets, model_input,
    prompt_config::PromptConfig,
    runtime_types::{DirectorDecision, TurnDraft},
    storage::Storage,
};
use std::collections::HashSet;
use tokio_rusqlite::rusqlite::Connection;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let path = std::fs::canonicalize(&args[1])?;
    assert!(!path.ends_with(".nekos/nekos.sqlite3"));
    let db = Connection::open(&path)?;
    let storage = Storage::open(path.to_str().unwrap()).await?;
    let session: String = db.query_row(
        "SELECT session_id FROM turns WHERE id=?1",
        [&args[2]],
        |r| r.get(0),
    )?;
    let mut context = storage.load_context(&session).await?;
    let entry = context
        .transcript
        .iter()
        .find(|e| e.turn.id == args[2])
        .unwrap()
        .clone();
    let stage = |name: &str| -> Result<String, _> {
        db.query_row("SELECT g.output FROM generation_stages g JOIN generation_attempts a ON a.id=g.attempt_id WHERE a.linked_turn_id=?1 AND g.stage=?2", [&args[2], name], |r| r.get::<_,String>(0))
    };
    let decision: DirectorDecision = serde_json::from_str(&stage("director_facet_roll_1")?)?;
    let draft: TurnDraft = serde_json::from_str(&stage("writer_draft")?)?;
    context
        .transcript
        .retain(|e| e.turn.turn_sequence < entry.turn.turn_sequence);
    let ids: HashSet<_> = context
        .transcript
        .iter()
        .map(|e| e.turn.id.clone())
        .collect();
    context.director_facts.retain(|f| ids.contains(&f.turn_id));
    context.current_time = context.transcript.last().unwrap().turn.end_time.clone();
    context.session.last_turn_id = entry.turn.parent_turn_id.clone();
    let config = PromptConfig::load(std::path::Path::new("prompts.toml"))?;
    let writer_input = format!(
        "{}\n{}\n{}",
        model_input::writer_cache_prefix(&context, context.transcript.len()),
        model_input::writer_tail(&context, 0, &entry.turn.user_input, false),
        model_input::director_repair_instructions(&decision)
    );
    let packet = facets::packet(&decision).unwrap();
    let director_input = format!(
        "{}\n{}\n## 当前时间\n{}\n## 本轮用户输入\n{}",
        model_input::context_cache_prefix(&context),
        model_input::anchored_transcript_input(&context, context.transcript.len()),
        context.current_time,
        entry.turn.user_input
    );
    let audit_prefix = format!(
        "## 当前时间\n{}\n## 本轮用户输入\n{}\n## Provisional 人物方向选择包\n{}",
        context.current_time, entry.turn.user_input, packet
    );
    println!(
        "{}",
        serde_json::json!({"facet_schema":schemars::schema_for!(facets::FacetPlanWire),"source_turn":entry.turn.id,"ancestor_ids":ids,"decision":decision,"packet":packet,"original_draft":draft,"director_input":director_input,"writer_input":writer_input,"audit_prefix":audit_prefix,"writer_system":config.writer.instructions,"audit_question":config.corrector.audits.iter().find(|a|a.name=="director_fulfillment").unwrap().question})
    );
    Ok(())
}
