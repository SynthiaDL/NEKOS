//! Replay a production Writer first draft from a committed turn's world snapshot, optionally with
//! a variant shared guide and literal patches to the drama brief. The writer input is rebuilt the
//! same way as `BackgroundPlanner::writer_input` (expression styles are disabled in production).
//! No gameplay writes.
//!
//! Usage: writer_draft_probe <dir> <variant> <repeat> <fixture-name>...
//! `<dir>/variant-<variant>.guide.md` replaces the production shared guide when present;
//! `<dir>/variant-<variant>.patches.json` ([[old, new], ...]) is applied to the drama brief;
//! `<dir>/variant-<variant>.history.json` replaces the committed writer history when present;
//! `<dir>/variant-<variant>[-<fixture>].append.txt` is appended to the writer input after the drama brief;
//! `<dir>/variant-<variant>.revise.json` ({draft_variant, repair}) revises that variant's drafts.
//! `<dir>/variant-<variant>.options` switches the Writer to the schema with suggested options.
use futures::{StreamExt, stream::FuturesUnordered};
use nekos::{
    components::review::{
        client::{AntigravityClient, WriterClient},
        inputs::*,
    },
    contracts::persistence::{ArchivedTurn, Session},
    domain::{
        background::BackgroundUpdate,
        turns::{ContextDraft, TranscriptTurn},
        world::WorldState,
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
    world: serde_json::Value,
    background: BackgroundUpdate,
}
#[tokio::main]
async fn main() -> nekos::Result<()> {
    dotenvy::dotenv().ok();
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect("artifact directory"));
    let variant = args.next().expect("variant name");
    let repeat: usize = args.next().expect("repeat").parse().unwrap();
    let fixtures: Vec<String> = args.collect();
    let prompts = PromptConfig::load(std::path::Path::new("prompts.toml"))?;
    let production_guide = std::fs::read_to_string("prompts/nekopara-shared-sequence-guide.md")?;
    let mut base_instructions = prompts.writer.instructions.clone();
    if let Ok(guide) = std::fs::read_to_string(dir.join(format!("variant-{variant}.guide.md"))) {
        assert!(base_instructions.contains(production_guide.trim_end()));
        base_instructions =
            base_instructions.replace(production_guide.trim_end(), guide.trim_end());
    }
    // `<dir>/variant-<variant>.writer.md` replaces the production Writer instructions file.
    if let Ok(writer_text) =
        std::fs::read_to_string(dir.join(format!("variant-{variant}.writer.md")))
    {
        let production_writer = std::fs::read_to_string("prompts/nekopara-background-writer.md")?;
        assert!(base_instructions.contains(production_writer.trim()));
        base_instructions = base_instructions.replace(production_writer.trim(), writer_text.trim());
    }
    let patches: Vec<(String, String)> =
        std::fs::read_to_string(dir.join(format!("variant-{variant}.patches.json")))
            .map(|s| serde_json::from_str(&s).unwrap())
            .unwrap_or_default();
    let store = nekos::storage::Storage::open(dir.join("probe.sqlite3")).await?;
    let writer = AntigravityClient::new(
        store,
        std::env::var("NEKOS_ANTIGRAVITY_BIN").unwrap_or_else(|_| "agy".into()),
        std::env::var("NEKOS_WRITER_MODEL").unwrap_or_else(|_| "gemini-4-argon-low".into()),
        std::env::var("NEKOS_WRITER_REASONING_EFFORT").unwrap_or_else(|_| "low".into()),
    )?;
    let history_file = dir.join(format!("variant-{variant}.history.json"));
    let history_file = if history_file.exists() {
        history_file
    } else {
        dir.join("writer-history.json")
    };
    let responses: BTreeMap<String, ModelContent> =
        serde_json::from_str(&std::fs::read_to_string(history_file)?)?;
    let revise: Option<serde_json::Value> =
        std::fs::read_to_string(dir.join(format!("variant-{variant}.revise.json")))
            .ok()
            .map(|s| serde_json::from_str(&s).unwrap());
    // `<dir>/variant-<variant>.no-reminder` disables the production turn reminder for controls.
    let turn_reminder = if dir.join(format!("variant-{variant}.no-reminder")).exists() {
        None
    } else {
        prompts.writer.turn_reminder.clone()
    };
    let options =
        prompts.writer.options_enabled || dir.join(format!("variant-{variant}.options")).exists();
    let thinking = prompts.writer.thinking_enabled;
    let mut pending = FuturesUnordered::new();
    for name in &fixtures {
        let fixture: Fixture = serde_json::from_str(&std::fs::read_to_string(
            dir.join(format!("fixture-{name}.json")),
        )?)?;
        let snapshot = WorldState::decode(&fixture.world.to_string())?;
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
        let instructions =
            render_player_character(&base_instructions, &context.session.player_character);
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
        let bg = &fixture.background;
        let mut world = format!(
            "\n\n## 后台已发生的可感知变化与独立 Drama 方向\n{}",
            serde_json::to_string(&serde_json::json!({
                "current_time":bg.target_time,"foreground":bg.foreground,"visible_changes":bg.visible,
                "drama_directions":snapshot.drama.as_ref().map(|s| s.writer_projection(context.transcript.len()+1)),
                "boundary":"未选人物仍可参与。后台变化已发生，仅可感知部分能进入正文；不重新表演离屏经过。先承接玩家，不代替玩家决定。没有背景更新不表示人物冻结。创作方向结束不取消事实与承诺。"
            }))?
        );
        for (old, new) in &patches {
            world = world.replace(old.as_str(), new.as_str());
        }
        let start = snapshot.through_time.clone().unwrap();
        world.push_str(&format!(
            "\n\n## 本轮计时契约\n上一提交时间：{}。Planner 已结算至：{}。正文计时起点（narrative_start_time）：{}。此前的跳时及活动已结算，不重复计入 elapsed_minutes。连续性审校仅返回正文新增过程的分钟数，修订也使用同一起点。",
            context.current_time, start, start
        ));
        let mut input = writer_tail(
            &context,
            context.transcript.len(),
            &fixture.current_input,
            options,
        );
        input.push_str(&world);
        if let Ok(extra) =
            std::fs::read_to_string(dir.join(format!("variant-{variant}-{name}.append.txt")))
                .or_else(|_| {
                    std::fs::read_to_string(dir.join(format!("variant-{variant}.append.txt")))
                })
        {
            input.push_str("\n\n");
            input.push_str(extra.trim_end());
        }
        if let Some(reminder) = &turn_reminder {
            input.push_str("\n\n");
            input.push_str(reminder.trim_end());
        }
        std::fs::write(dir.join(format!("input-{variant}-{name}.txt")), &input)?;
        std::fs::write(
            dir.join(format!("instructions-{variant}.txt")),
            &instructions,
        )?;
        for run in 1..=repeat {
            let out = dir.join(format!("run-{variant}-{name}-{run}.json"));
            if out.exists() {
                continue;
            }
            // Revision mode: replay production's revision call on an earlier variant's draft.
            // Approximation: the draft response is replayed as plain JSON text, without the
            // in-attempt thought signature production keeps.
            let (history, input) = if let Some(revise) = &revise {
                let draft_variant = revise["draft_variant"].as_str().unwrap();
                let record: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
                    dir.join(format!("run-{draft_variant}-{name}-{run}.json")),
                )?)?;
                if record["ok"] != true {
                    continue;
                }
                let draft: nekos::domain::narrative::TurnDraft =
                    serde_json::from_value(record["value"].clone())?;
                let draft_input =
                    std::fs::read_to_string(dir.join(format!("input-{draft_variant}-{name}.txt")))?;
                let mut history = history.clone();
                history.push(ModelContent::user_text(draft_input));
                history.push(ModelContent::model_text(serde_json::to_string(
                    &record["value"],
                )?));
                let mut revision = writer_revision_input(
                    &context,
                    context.transcript.len(),
                    &fixture.current_input,
                    &draft,
                    revise["repair"].as_str().unwrap(),
                    options,
                );
                revision.push_str(&world);
                if let Some(reminder) = &turn_reminder {
                    revision.push_str("\n\n");
                    revision.push_str(reminder.trim_end());
                }
                (history, revision)
            } else {
                // Per-run signs: `variant-<v>-<fixture>-<run>.append.txt` goes before the turn
                // reminder; with `variant-<v>.per-run`, runs without such a file are skipped.
                let per_run = dir.join(format!("variant-{variant}-{name}-{run}.append.txt"));
                match std::fs::read_to_string(&per_run) {
                    Ok(extra) => {
                        let mut run_input = input.clone();
                        let tail = turn_reminder
                            .as_ref()
                            .map(|r| format!("\n\n{}", r.trim_end()))
                            .unwrap_or_default();
                        if !tail.is_empty() && run_input.ends_with(&tail) {
                            run_input.truncate(run_input.len() - tail.len());
                        }
                        run_input.push_str("\n\n");
                        run_input.push_str(extra.trim_end());
                        run_input.push_str(&tail);
                        (history.clone(), run_input)
                    }
                    Err(_) if dir.join(format!("variant-{variant}.per-run")).exists() => continue,
                    Err(_) => (history.clone(), input.clone()),
                }
            };
            let attempt = format!("draft-{variant}-{name}-{run}");
            let logical = LogicalContext {
                input_binding: InputBinding::Whole,
                kind: ContextKind::History,
                authority: Some(Authority {
                    session_id: context.session.id.clone(),
                    lane: format!("writer:{variant}{name}{run}"),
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
                history,
                input: input.into(),
            };
            let (writer, instructions) = (&writer, instructions.clone());
            pending.push(async move {
                let result = tokio::time::timeout(
                    std::time::Duration::from_secs(300),
                    writer.write_context(&instructions, &logical, options, thinking),
                )
                .await;
                let record = match result {
                    Ok(Ok(o)) => serde_json::json!({
                        "ok":true,"value":o.value,"usage":o.usage,
                        "duration_ms":o.metrics.duration_ms,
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
