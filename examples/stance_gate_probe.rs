//! Judge whether an existing Writer draft can land a runtime stance sign (the hybrid's gate):
//! a production-shaped sliding-window audit whose question is read from a file. Drafts come from
//! `writer_draft_probe` runs (`run-<draft_variant>-<fixture>-<n>.json`). No gameplay writes.
//!
//! Usage: stance_gate_probe <dir> <question-file> <draft_variant> <repeat> <fixture-name>...
use futures::{StreamExt, stream::FuturesUnordered};
use nekos::{
    components::review::{
        client::{CodexAppServerClient, CorrectorClient},
        inputs::*,
    },
    contracts::persistence::{ArchivedTurn, Session},
    domain::{
        narrative::TurnDraft,
        turns::{ContextDraft, TranscriptTurn},
    },
    inference::{
        Authority, ContextKind, InputBinding, LogicalContext,
        types::{CallInput, InputPart, ModelContent},
    },
    prompt_config::{PromptConfig, render_player_character},
};
use serde::Deserialize;
use std::path::PathBuf;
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
    world: serde_json::Value,
}
#[tokio::main]
async fn main() -> nekos::Result<()> {
    dotenvy::dotenv().ok();
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect("artifact directory"));
    let question_file = args.next().expect("question file");
    let draft_variant = args.next().expect("draft variant");
    let repeat: usize = args.next().expect("repeat").parse().unwrap();
    let names: Vec<String> = args.collect();
    let prompts = PromptConfig::load(std::path::Path::new("prompts.toml"))?;
    let store = nekos::storage::Storage::open(dir.join("probe-gate.sqlite3")).await?;
    let client = CodexAppServerClient::new(
        store,
        std::env::var("NEKOS_CODEX_BIN").unwrap_or_else(|_| "codex".into()),
        std::env::var("NEKOS_CORRECTOR_MODEL").unwrap_or_else(|_| "gpt-6.1-sol".into()),
        std::env::var("NEKOS_CORRECTOR_REASONING_EFFORT").unwrap_or_else(|_| "medium".into()),
    )?;
    let base_question = std::fs::read_to_string(&question_file)?;
    let window = prompts.corrector.sliding_window_turns;
    let mut pending = FuturesUnordered::new();
    for name in &names {
        let fixture: Fixture = serde_json::from_str(&std::fs::read_to_string(
            dir.join(format!("fixture-{name}.json")),
        )?)?;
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
        let player = context.session.player_character.clone();
        let instructions = render_player_character(&prompts.corrector.instructions, &player);
        let question = render_player_character(&base_question, &player);
        let world = format!(
            "\n\n## 世界状态（background 是已结算事实；drama 中方向、opening、proposed 伏笔及未来回收方向不是事实或玩家承诺；仅 actual events/终稿证据已成立。离屏事实不得因此让玩家或角色全知）\n{}",
            serde_json::to_string(&fixture.world)?
        );
        let history = recent_transcript_input(&context, window);
        let start = context.transcript.len().saturating_sub(window);
        for run in 1..=repeat {
            let out = dir.join(format!("gate-{draft_variant}-{name}-{run}.json"));
            if out.exists() {
                continue;
            }
            let record: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
                dir.join(format!("run-{draft_variant}-{name}-{run}.json")),
            )?)?;
            if record["ok"] != true {
                continue;
            }
            let draft: TurnDraft = serde_json::from_value(record["value"].clone())?;
            let shared =
                corrector_candidate_input(&context, &fixture.current_input, &draft) + &world;
            let attempt = format!("gate-{draft_variant}-{name}-{run}");
            let logical = LogicalContext {
                input_binding: InputBinding::Whole,
                kind: ContextKind::Snapshot,
                authority: Some(Authority {
                    session_id: context.session.id.clone(),
                    lane: format!("audit:stance_gate:{draft_variant}{name}{run}"),
                    context_revision: context.session.context_revision,
                    parent_turn_id: context.session.last_turn_id.clone(),
                    attempt_id: Some(attempt.clone()),
                    request_id: attempt,
                    committed_turn_ids: context.transcript[start..]
                        .iter()
                        .map(|t| t.turn.id.clone())
                        .collect(),
                }),
                fixed: vec![ModelContent::user_text(context_cache_prefix(&context))],
                history: vec![ModelContent::user_text(history.clone())],
                input: CallInput::Parts(vec![
                    InputPart::cached(shared),
                    InputPart::text(audit_input()),
                ]),
            };
            let (client, instructions, question) =
                (&client, instructions.clone(), question.clone());
            pending.push(async move {
                let result = tokio::time::timeout(
                    std::time::Duration::from_secs(300),
                    client.audit_task(
                        nekos::components::review::client::AuditTask::General,
                        &instructions,
                        &question,
                        &logical,
                    ),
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
