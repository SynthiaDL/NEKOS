//! Latency of an on-demand "suggest options" request made after a turn commits. The just-committed
//! turn is a Writer draft from an earlier `writer_draft_probe` run (`run-<draft>-<fixture>-1.json`).
//! No gameplay writes.
//!
//! Usage: options_request_probe <dir> <variant> <draft-variant> <repeat> <fixture-name>...
//! Variant `W`: production Writer instructions and full committed history (cache-friendly).
//! Variant `L`: `<dir>/options-lite.md` as instructions, last 5 turns inlined as text.
//! Both append `<dir>/options-request.txt` as the request. Any variant other than `W` is lite.
//! `NEKOS_OPTIONS_BACKEND=codex` sends lite variants statelessly to Codex app-server with
//! `NEKOS_OPTIONS_MODEL` / `NEKOS_OPTIONS_EFFORT` (defaults: gpt-6.1-sol / low).
use futures::{StreamExt, stream::FuturesUnordered};
use nekos::{
    components::review::{
        client::{AntigravityClient, WriterClient},
        inputs::*,
    },
    contracts::persistence::{ArchivedTurn, Session},
    domain::{
        narrative::SuggestedOption,
        turns::{ContextDraft, TranscriptTurn},
    },
    inference::{
        Authority, ContextKind, InputBinding, LogicalContext,
        types::{CallOptions, ModelContent, StructuredClient, StructuredRequest},
    },
    prompt_config::{PromptConfig, render_player_character},
};
use schemars::{JsonSchema, schema_for};
use serde::Deserialize;
use std::{collections::BTreeMap, fmt::Write, path::PathBuf};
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
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct OptionsResult {
    options: Vec<SuggestedOption>,
}
#[tokio::main]
async fn main() -> nekos::Result<()> {
    dotenvy::dotenv().ok();
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect("artifact directory"));
    let variant = args.next().expect("variant name");
    let draft_variant = args.next().expect("draft variant");
    let repeat: usize = args.next().expect("repeat").parse().unwrap();
    let fixtures: Vec<String> = args.collect();
    let prompts = PromptConfig::load(std::path::Path::new("prompts.toml"))?;
    let request_text = std::fs::read_to_string(dir.join("options-request.txt"))?;
    let store = nekos::storage::Storage::open(dir.join(format!("probe-{variant}.sqlite3"))).await?;
    let writer = AntigravityClient::new(
        store,
        std::env::var("NEKOS_ANTIGRAVITY_BIN").unwrap_or_else(|_| "agy".into()),
        std::env::var("NEKOS_WRITER_MODEL").unwrap_or_else(|_| "gemini-3.8-flash-low".into()),
        std::env::var("NEKOS_WRITER_REASONING_EFFORT").unwrap_or_else(|_| "low".into()),
    )?;
    let runtime = writer.runtime().expect("antigravity runtime");
    let codex = (std::env::var("NEKOS_OPTIONS_BACKEND").as_deref() == Ok("codex"))
        .then(|| {
            assert_ne!(variant, "W", "codex backend only replays lite variants");
            nekos::inference::backends::codex_app_server::CodexTransport::new(
                std::env::var("NEKOS_CODEX_BIN").unwrap_or_else(|_| "codex".into()),
                std::env::var("NEKOS_OPTIONS_MODEL").unwrap_or_else(|_| "gpt-6.1-sol".into()),
                std::env::var("NEKOS_OPTIONS_EFFORT").unwrap_or_else(|_| "low".into()),
            )
        })
        .transpose()?;
    let responses: BTreeMap<String, ModelContent> =
        serde_json::from_str(&std::fs::read_to_string(dir.join("writer-history.json"))?)?;
    let schema = serde_json::to_value(schema_for!(OptionsResult))?;
    let mut pending = FuturesUnordered::new();
    for name in &fixtures {
        let fixture: Fixture = serde_json::from_str(&std::fs::read_to_string(
            dir.join(format!("fixture-{name}.json")),
        )?)?;
        let draft: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
            dir.join(format!("run-{draft_variant}-{name}-1.json")),
        )?)?;
        let committed = draft["value"]["narrative"].as_str().unwrap().to_owned();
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
        // Committed (user input, narrative) pairs including the turn that just finished.
        let mut turns: Vec<(String, String, ModelContent)> = context
            .transcript
            .iter()
            .map(|entry| {
                let response = responses
                    .get(&entry.turn.id)
                    .cloned()
                    .unwrap_or_else(|| ModelContent::model_text(entry.narrative.clone()))
                    .without_thought_signatures();
                (
                    entry.turn.user_input.clone(),
                    entry.narrative.clone(),
                    response,
                )
            })
            .collect();
        turns.push((
            fixture.current_input.clone(),
            committed.clone(),
            ModelContent::model_text(serde_json::to_string(&draft["value"])?),
        ));
        let (instructions, fixed, history, input) = if variant == "W" {
            let instructions = render_player_character(&prompts.writer.instructions, &player);
            let mut history = Vec::new();
            for (user_input, _, response) in &turns {
                history.push(ModelContent::user_text(format!(
                    "## 已提交回合\n\n### 用户输入\n\n{user_input}\n\n### 回合结束时间\n\n{}",
                    context.current_time
                )));
                history.push(response.clone());
            }
            let fixed = vec![ModelContent::user_text(writer_context_cache_prefix(
                &context,
            ))];
            (instructions, fixed, history, request_text.clone())
        } else {
            let lite = std::fs::read_to_string(dir.join("options-lite.md"))?;
            let instructions = render_player_character(&lite, &player);
            let mut input = format!("## 玩家角色\n\n{player}\n\n## 最近对话\n");
            for (user_input, narrative, _) in turns.iter().rev().take(5).rev() {
                let _ = write!(input, "\n用户：\n{user_input}\n\n场景：\n{narrative}\n");
            }
            input.push_str("\n\n");
            input.push_str(&request_text);
            (instructions, Vec::new(), Vec::new(), input)
        };
        for run in 1..=repeat {
            let out = dir.join(format!("opt-{variant}-{name}-{run}.json"));
            if out.exists() {
                continue;
            }
            let attempt = format!("options-{variant}-{name}-{run}");
            let logical = LogicalContext {
                input_binding: InputBinding::Whole,
                kind: ContextKind::History,
                authority: Some(Authority {
                    session_id: context.session.id.clone(),
                    lane: format!("options:{variant}{name}{run}"),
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
                fixed: fixed.clone(),
                history: history.clone(),
                input: input.clone().into(),
            };
            let request = StructuredRequest {
                logical_context: None,
                name: "options_result".into(),
                instructions: instructions.clone(),
                developer_instructions: String::new(),
                input: input.clone().into(),
                schema: schema.clone(),
                options: CallOptions {
                    thinking_enabled: Some(prompts.writer.thinking_enabled),
                    ..Default::default()
                },
            };
            let codex = codex.as_ref();
            pending.push(async move {
                let started = std::time::Instant::now();
                let result = tokio::time::timeout(std::time::Duration::from_secs(300), async {
                    match codex {
                        Some(codex) => codex.complete(&request).await,
                        None => runtime.execute(&request, &logical).await.map(|r| r.output),
                    }
                })
                .await;
                let wall_ms = started.elapsed().as_millis();
                let record = match result {
                    Ok(Ok(o)) => serde_json::json!({
                        "ok":true,"value":o.value,"usage":o.usage,
                        "duration_ms":o.metrics.duration_ms,"wall_ms":wall_ms,
                    }),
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
