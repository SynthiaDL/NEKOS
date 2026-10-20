//! Replay frozen drafts through the production stable_character audit (sliding window, no
//! voice monitor window). No gameplay writes.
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
    state: serde_json::Value,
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
    let client = CodexAppServerClient::new(
        store,
        std::env::var("NEKOS_CODEX_BIN").unwrap_or_else(|_| "codex".into()),
        std::env::var("NEKOS_CORRECTOR_MODEL").unwrap_or_else(|_| "gpt-6.1-sol".into()),
        std::env::var("NEKOS_CORRECTOR_REASONING_EFFORT").unwrap_or_else(|_| "medium".into()),
    )?;
    // PROBE_AUDIT picks another sliding-window audit; PROBE_REPAIR_RULE inserts a file's text
    // after the last repair principle of the loaded corrector instructions.
    let audit_name = std::env::var("PROBE_AUDIT").unwrap_or_else(|_| "stable_character".into());
    let mut base_instructions = prompts.corrector.instructions.clone();
    if let Ok(path) = std::env::var("PROBE_REPAIR_RULE") {
        const ANCHOR: &str = "修复当前候选，不回溯改写历史。";
        assert!(
            base_instructions.contains(ANCHOR),
            "repair principle anchor"
        );
        let rule = std::fs::read_to_string(path)?;
        base_instructions =
            base_instructions.replacen(ANCHOR, &format!("{ANCHOR}\n{}", rule.trim_end()), 1);
    }
    let audit = prompts
        .corrector
        .audits
        .iter()
        .find(|a| a.name == audit_name)
        .expect("production audit");
    let window = prompts.corrector.sliding_window_turns;
    // Variant B: PROBE_APPEND names a file appended to the production question.
    let variant = std::env::var("PROBE_VARIANT").unwrap_or_else(|_| "A".into());
    let append = std::env::var("PROBE_APPEND")
        .map(std::fs::read_to_string)
        .unwrap_or_else(|_| Ok(String::new()))?;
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
        let instructions = render_player_character(&base_instructions, &player);
        let mut question = render_player_character(&format!("{}{append}", audit.question), &player);
        if audit.task == nekos::components::review::client::AuditTask::Character {
            question.push_str("\n没有 runtime 声线识别任务时 voice_style 返回 null。");
        }
        let world = format!(
            "\n\n## 世界状态（background 是已结算事实；drama 中方向、opening、proposed 伏笔及未来回收方向不是事实或玩家承诺；仅 actual events/终稿证据已成立。离屏事实不得因此让玩家或角色全知）\n{}",
            serde_json::to_string(&fixture.state)?
        );
        let shared =
            corrector_candidate_input(&context, &fixture.current_input, &fixture.draft) + &world;
        let history = recent_transcript_input(&context, window);
        let start = context.transcript.len().saturating_sub(window);
        for run in 1..=repeat {
            let out = dir.join(format!("run-{variant}-{name}-{run}.json"));
            if out.exists() {
                continue;
            }
            let attempt = format!("stable-{variant}-{name}-{run}");
            let logical = LogicalContext {
                input_binding: InputBinding::Whole,
                kind: ContextKind::Snapshot,
                authority: Some(Authority {
                    session_id: context.session.id.clone(),
                    lane: format!("audit:{}:{variant}{name}{run}", audit.name),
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
                    InputPart::cached(shared.clone()),
                    InputPart::text(audit_input()),
                ]),
            };
            let (client, instructions, question) =
                (&client, instructions.clone(), question.clone());
            pending.push(async move {
                let result = tokio::time::timeout(
                    std::time::Duration::from_secs(300),
                    client.audit_task(audit.task, &instructions, &question, &logical),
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
