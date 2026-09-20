//! Export isolated, ancestor-only inputs. Open only a disposable database copy.
use nekos::{
    model_input::{anchored_transcript_input, context_cache_prefix, corrector_candidate_input},
    runtime_types::TurnDraft,
    storage::Storage,
};
use std::{collections::HashSet, path::Path};
use tokio_rusqlite::rusqlite::Connection;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).expect("disposable backup path");
    assert!(
        !Path::new(&path)
            .canonicalize()?
            .ends_with(".nekos/nekos.sqlite3")
    );
    let storage = Storage::open(&path).await?;
    let db = Connection::open(&path)?;
    let original = storage
        .load_context("01a0b313-52aa-7be0-bb5a-8907e2addc07")
        .await?;
    let foci: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
        "prompts/archive/director/director-character-candidates-v6-foci.json",
    )?)?;
    for sequence in [36, 40, 42, 45] {
        let entry = original
            .transcript
            .iter()
            .find(|e| e.turn.turn_sequence == sequence)
            .unwrap();
        let raw: String = db.query_row("SELECT g.output FROM generation_stages g JOIN generation_attempts a ON a.id=g.attempt_id WHERE a.linked_turn_id=?1 AND g.stage='writer_draft' ORDER BY a.created_at DESC LIMIT 1", [&entry.turn.id], |r| r.get(0))?;
        let draft: TurnDraft = serde_json::from_str(&raw)?;
        let mut context = original.clone();
        context
            .transcript
            .retain(|e| e.turn.turn_sequence < sequence);
        let ids: HashSet<_> = context
            .transcript
            .iter()
            .map(|e| e.turn.id.clone())
            .collect();
        context.director_facts.retain(|f| ids.contains(&f.turn_id));
        context.current_time = context.transcript.last().unwrap().turn.end_time.clone();
        println!(
            "{}",
            serde_json::json!({"sequence":sequence,"source_turn":entry.turn.id,"ancestor_ids":ids,"focus":foci[sequence.to_string()],"input":format!("{}\n{}\n{}",context_cache_prefix(&context),anchored_transcript_input(&context,context.transcript.len()),corrector_candidate_input(&context,&entry.turn.user_input,&draft))})
        );
    }
    Ok(())
}
