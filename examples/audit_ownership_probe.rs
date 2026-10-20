//! Replay frozen first-pass drafts through the three continuity audits, with production
//! questions (A) and with an explicit ownership boundary appended (B). No gameplay writes.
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
    /// Raw snapshot: older sessions carry fields the current struct no longer accepts.
    state: serde_json::Value,
    draft: TurnDraft,
}
#[derive(Deserialize)]
struct Entry {
    name: String,
}
const AUDITS: [&str; 3] = [
    "continuity_reality",
    "provenance_authority",
    "interaction_continuity",
];
#[tokio::main]
async fn main() -> nekos::Result<()> {
    dotenvy::dotenv().ok();
    let dir = PathBuf::from(std::env::args().nth(1).expect("artifact directory"));
    let repeat: usize = std::env::args().nth(2).map_or(1, |r| r.parse().unwrap());
    let prompts = PromptConfig::load(std::path::Path::new("prompts.toml"))?;
    let ownership: BTreeMap<String, String> =
        serde_json::from_str(&std::fs::read_to_string(dir.join("ownership.json"))?)?;
    let manifest: Vec<Entry> =
        serde_json::from_str(&std::fs::read_to_string(dir.join("manifest.json"))?)?;
    let store = nekos::storage::Storage::open(dir.join("probe.sqlite3")).await?;
    let client = CodexAppServerClient::new(
        store,
        std::env::var("NEKOS_CODEX_BIN").unwrap_or_else(|_| "codex".into()),
        std::env::var("NEKOS_CORRECTOR_MODEL").unwrap_or_else(|_| "gpt-6.1-sol".into()),
        std::env::var("NEKOS_CORRECTOR_REASONING_EFFORT").unwrap_or_else(|_| "medium".into()),
    )?;
    for entry in &manifest {
        let fixture: Fixture = serde_json::from_str(&std::fs::read_to_string(
            dir.join(format!("fixture-{}.json", entry.name)),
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
        let start = fixture.state["through_time"]
            .as_str()
            .map_or_else(|| context.current_time.clone(), str::to_owned);
        let world = format!(
            "\n\n## 世界状态（background 是已结算事实；drama 中方向、opening、proposed 伏笔及未来回收方向不是事实或玩家承诺；仅 actual events/终稿证据已成立。离屏事实不得因此让玩家或角色全知）\n{}\n\n## 本轮计时契约\n上一提交时间：{}。Planner 已结算至：{}。正文计时起点（narrative_start_time）：{}。此前的跳时及活动已结算，不重复计入 elapsed_minutes。连续性审校仅返回正文新增过程的分钟数，修订也使用同一起点。",
            serde_json::to_string(&fixture.state)?,
            context.current_time,
            start,
            start
        );
        let shared = corrector_shared_input(
            &context,
            context.transcript.len(),
            &fixture.current_input,
            &fixture.draft,
        ) + &world;
        let history = anchored_transcript_input(&context, context.transcript.len());
        let mut pending = FuturesUnordered::new();
        for run in 1..=repeat {
            for variant in ["A", "B"] {
                for name in AUDITS {
                    let out = dir.join(format!("run-{}-{variant}{run}-{name}.json", entry.name));
                    if out.exists() {
                        continue;
                    }
                    let audit = prompts
                        .corrector
                        .audits
                        .iter()
                        .find(|a| a.name == name)
                        .expect("production audit");
                    let mut question = audit.question.clone();
                    if variant == "B" {
                        question.push_str(&ownership[name]);
                    }
                    let question = render_player_character(&question, &player);
                    let attempt = format!("ownership-{}-{variant}{run}", entry.name);
                    let logical = LogicalContext {
                        input_binding: InputBinding::Whole,
                        kind: ContextKind::Snapshot,
                        authority: Some(Authority {
                            session_id: context.session.id.clone(),
                            lane: format!("audit:{name}:{variant}{run}"),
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
                        fixed: vec![ModelContent::user_text(context_cache_prefix(&context))],
                        history: vec![ModelContent::user_text(history.clone())],
                        input: CallInput::Parts(vec![
                            InputPart::cached(shared.clone()),
                            InputPart::text(audit_input()),
                        ]),
                    };
                    let client = &client;
                    let instructions = &instructions;
                    pending.push(async move {
                        let result = tokio::time::timeout(
                            std::time::Duration::from_secs(300),
                            client.audit_task(audit.task, instructions, &question, &logical),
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
        }
        while let Some((out, record)) = pending.next().await {
            println!("{} ok={}", out.display(), record["ok"]);
            std::fs::write(&out, serde_json::to_string_pretty(&record)?)?;
        }
    }
    Ok(())
}
