//! Replay a frozen first draft through a Writer revision with alternative repair instructions.
//! Approximation: the drama plan (`plan.writer_input`) is not stored, so it is omitted from both
//! the draft and revision inputs. No gameplay writes.
use futures::{StreamExt, stream::FuturesUnordered};
use nekos::{
    components::review::{
        client::{AntigravityClient, WriterClient},
        inputs::*,
    },
    contracts::persistence::{ArchivedTurn, Session},
    domain::{
        narrative::TurnDraft,
        turns::{ContextDraft, TranscriptTurn},
    },
    inference::{Authority, ContextKind, InputBinding, LogicalContext, types::ModelContent},
    prompt_config::{PromptConfig, render_player_character},
};
use serde::Deserialize;
use std::{collections::BTreeMap, path::PathBuf};
#[derive(Deserialize)]
struct Turn {
    turn: ArchivedTurn,
    narrative: String,
}
#[derive(Deserialize)]
struct Fixture {
    session: Session,
    transcript: Vec<Turn>,
    current_time: String,
    scene_context: String,
    character_canon: String,
    current_input: String,
    draft: TurnDraft,
}
#[tokio::main]
async fn main() -> nekos::Result<()> {
    dotenvy::dotenv().ok();
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect("artifact directory"));
    let repeat: usize = args.next().map_or(1, |r| r.parse().unwrap());
    let names: Vec<String> = args.collect();
    let prompts = PromptConfig::load(std::path::Path::new("prompts.toml"))?;
    let store = nekos::storage::Storage::open(dir.join("probe.sqlite3")).await?;
    let writer = AntigravityClient::new(
        store,
        std::env::var("NEKOS_ANTIGRAVITY_BIN").unwrap_or_else(|_| "agy".into()),
        std::env::var("NEKOS_WRITER_MODEL").unwrap_or_else(|_| "gemini-3.8-flash-low".into()),
        std::env::var("NEKOS_WRITER_REASONING_EFFORT").unwrap_or_else(|_| "low".into()),
    )?;
    let fixture: Fixture =
        serde_json::from_str(&std::fs::read_to_string(dir.join("fixture-draft.json"))?)?;
    let responses: BTreeMap<String, ModelContent> =
        serde_json::from_str(&std::fs::read_to_string(dir.join("writer-history.json"))?)?;
    let repairs: BTreeMap<String, String> =
        serde_json::from_str(&std::fs::read_to_string(dir.join("repairs.json"))?)?;
    let context = ContextDraft {
        session: fixture.session,
        transcript: fixture
            .transcript
            .into_iter()
            .map(|t| TranscriptTurn {
                turn: t.turn,
                narrative: t.narrative,
            })
            .collect(),
        current_time: fixture.current_time,
        scene_context: fixture.scene_context,
        character_canon: fixture.character_canon,
    };
    let options = prompts.writer.options_enabled;
    let instructions = render_player_character(
        &prompts.writer.instructions,
        &context.session.player_character,
    );
    let mut history = Vec::new();
    for entry in &context.transcript {
        history.push(ModelContent::user_text(format!(
            "## 已提交回合\n\n### 用户输入\n\n{}\n\n### 回合结束时间\n\n{}",
            entry.turn.user_input, entry.turn.end_time
        )));
        history.push(
            responses
                .get(&entry.turn.id)
                .cloned()
                .unwrap_or_else(|| ModelContent::model_text(entry.narrative.clone()))
                .without_thought_signatures(),
        );
    }
    let boundary = context.transcript.len();
    history.push(ModelContent::user_text(writer_tail(
        &context,
        boundary,
        &fixture.current_input,
        options,
    )));
    history.push(ModelContent::model_text(serde_json::to_string(
        &fixture.draft,
    )?));
    let mut pending = FuturesUnordered::new();
    for name in &names {
        for run in 1..=repeat {
            let out = dir.join(format!("rev-{name}-{run}.json"));
            if out.exists() {
                continue;
            }
            let input = writer_revision_input(
                &context,
                boundary,
                &fixture.current_input,
                &fixture.draft,
                &repairs[name],
                options,
            );
            let attempt = format!("revision-{name}-{run}");
            let logical = LogicalContext {
                input_binding: InputBinding::Whole,
                kind: ContextKind::History,
                authority: Some(Authority {
                    session_id: context.session.id.clone(),
                    lane: format!("writer:{name}{run}"),
                    context_revision: context.session.context_revision,
                    parent_turn_id: context.session.last_turn_id.clone(),
                    attempt_id: Some(attempt.clone()),
                    request_id: attempt,
                    committed_turn_ids: context
                        .transcript
                        .iter()
                        .map(|t| t.turn.id.clone())
                        .collect(),
                }),
                fixed: vec![ModelContent::user_text(writer_context_cache_prefix(
                    &context,
                ))],
                history: history.clone(),
                input: input.into(),
            };
            let (writer, instructions) = (&writer, &instructions);
            let thinking = prompts.writer.thinking_enabled;
            pending.push(async move {
                let result = tokio::time::timeout(
                    std::time::Duration::from_secs(300),
                    writer.write_context(instructions, &logical, options, thinking),
                )
                .await;
                let record = match result {
                    Ok(Ok(o)) => serde_json::json!({"ok":true,"value":o.value}),
                    Ok(Err(e)) => serde_json::json!({"ok":false,"error":e.to_string()}),
                    Err(e) => serde_json::json!({"ok":false,"error":e.to_string()}),
                };
                (out, record)
            });
        }
    }
    while let Some((out, record)) = pending.next().await {
        println!("{} ok={}", out.display(), record["ok"]);
        std::fs::write(&out, serde_json::to_string_pretty(&record)?)?;
    }
    Ok(())
}
