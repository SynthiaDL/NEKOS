//! Replay frozen real drafts through six concurrent Claude audits; no gameplay writes.
use futures::{StreamExt, stream::FuturesUnordered};
use nekos::{
    components::review::{
        client::{ClaudeCodeClient, CorrectorClient},
        inputs::*,
    },
    contracts::persistence::{ArchivedTurn, Session},
    domain::{
        narrative::TurnDraft,
        turns::{ContextDraft, TranscriptTurn},
        world::WorldState,
    },
    inference::{
        Authority, ContextKind, InputBinding, LogicalContext,
        types::{CallInput, InputPart, ModelContent},
    },
    prompt_config::{PromptConfig, render_player_character},
};
use serde::Deserialize;
use std::{path::PathBuf, time::Instant};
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
    state: WorldState,
    draft: TurnDraft,
}
#[tokio::main]
async fn main() -> nekos::Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter("nekos=info")
        .with_writer(std::io::stderr)
        .init();
    let dir = PathBuf::from(std::env::args().nth(1).expect("artifact directory"));
    let prompts = PromptConfig::load(std::path::Path::new("prompts.toml"))?;
    let store = nekos::storage::Storage::open(dir.join("probe.sqlite3")).await?;
    let client = ClaudeCodeClient::new(
        store,
        std::env::var("NEKOS_CLAUDE_BIN").unwrap_or_else(|_| "claude".into()),
        "claude-opus-5-5".into(),
        "medium".into(),
        128_000,
    )?;
    for round in 1..=3 {
        let fixture: Fixture = serde_json::from_str(&std::fs::read_to_string(
            dir.join(format!("fixture-{round}.json")),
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
        let instructions = render_player_character(
            &prompts.corrector.instructions,
            &context.session.player_character,
        );
        let start = fixture
            .state
            .through_time
            .as_deref()
            .expect("settled world time");
        let world = format!(
            "\n\n## 世界状态（background 是已结算事实；drama 中方向、opening、proposed 伏笔及未来回收方向不是事实或玩家承诺；仅 actual events/终稿证据已成立。离屏事实不得因此让玩家或角色全知）\n{}\n\n## 本轮计时契约\n上一提交时间：{}。Planner 已结算至：{}。正文计时起点（narrative_start_time）：{}。此前的跳时及活动已结算，不重复计入 elapsed_minutes。连续性审校仅返回正文新增过程的分钟数，修订也使用同一起点。",
            serde_json::to_string(&fixture.state)?,
            context.current_time,
            start,
            start
        );
        let full_shared = corrector_shared_input(
            &context,
            context.transcript.len(),
            &fixture.current_input,
            &fixture.draft,
        ) + &world;
        let recent_shared =
            corrector_candidate_input(&context, &fixture.current_input, &fixture.draft) + &world;
        let voice = prompts.corrector.voice_monitor.as_ref().and_then(|c| {
            nekos::domain::voice_monitor::Window::new(&context, &fixture.draft.narrative, c)
        });
        let mut requests = Vec::new();
        for audit in &prompts.corrector.audits {
            let mut question =
                render_player_character(&audit.question, &context.session.player_character);
            let mut shared = if audit.full_context {
                full_shared.clone()
            } else {
                recent_shared.clone()
            };
            if audit.task == nekos::components::review::client::AuditTask::Character {
                if prompts.corrector.voice_monitor.is_some() {
                    question.push_str(nekos::domain::voice_monitor::INSTRUCTIONS);
                } else {
                    question.push_str("\n没有 runtime 声线识别任务时 voice_style 返回 null。");
                }
                if let Some(v) = &voice {
                    shared.push_str(&v.input()?);
                }
            }
            let history = if audit.full_context {
                anchored_transcript_input(&context, context.transcript.len())
            } else {
                recent_transcript_input(&context, prompts.corrector.sliding_window_turns)
            };
            let selected = context
                .transcript
                .iter()
                .skip(if audit.full_context {
                    0
                } else {
                    context
                        .transcript
                        .len()
                        .saturating_sub(prompts.corrector.sliding_window_turns)
                })
                .map(|t| t.turn.id.clone())
                .collect();
            let logical = LogicalContext {
                input_binding: InputBinding::Whole,
                kind: ContextKind::Snapshot,
                authority: Some(Authority {
                    session_id: context.session.id.clone(),
                    lane: format!("audit:{}", audit.name),
                    context_revision: context.session.context_revision,
                    parent_turn_id: context.session.last_turn_id.clone(),
                    attempt_id: Some(format!("corrector-probe-{round}")),
                    request_id: format!("corrector-probe-{round}"),
                    committed_turn_ids: selected,
                }),
                fixed: vec![ModelContent::user_text(context_cache_prefix(&context))],
                history: vec![ModelContent::user_text(history)],
                input: CallInput::Parts(vec![
                    InputPart::cached(shared),
                    InputPart::text(audit_input()),
                ]),
            };
            std::fs::write(
                dir.join(format!("request-{round}-{}.json", audit.name)),
                serde_json::to_string_pretty(
                    &serde_json::json!({"instructions":instructions,"question":question,"fixed":logical.fixed,"history":logical.history,"input":logical.input.text(),"authority":logical.authority,"fingerprint":logical.fingerprint()}),
                )?,
            )?;
            requests.push((audit.task, audit.name.clone(), question, logical));
        }
        let wall = Instant::now();
        let mut pending: FuturesUnordered<_> = requests
            .into_iter()
            .map(|(task, name, question, logical)| {
                let client = &client;
                let instructions = &instructions;
                async move {
                    let started = Instant::now();
                    let result = tokio::time::timeout(
                        std::time::Duration::from_secs(180),
                        client.audit_task(task, instructions, &question, &logical),
                    )
                    .await;
                    (name, started.elapsed().as_millis() as u64, result)
                }
            })
            .collect();
        let mut outcomes = Vec::new();
        while let Some((name, wall_ms, result)) = pending.next().await {
            let mut record = match result {
                Ok(Ok(output)) => {
                    serde_json::json!({"name":name,"wall_ms":wall_ms,"value":output.value,"usage":output.usage,"duration_ms":output.metrics.duration_ms,"request_attempts":output.metrics.request_attempts,"retry_wait_ms":output.metrics.retry_wait_ms,"ok":true})
                }
                Ok(Err(e)) => {
                    serde_json::json!({"name":name,"wall_ms":wall_ms,"error":e.to_string(),"ok":false})
                }
                Err(e) => {
                    serde_json::json!({"name":name,"wall_ms":wall_ms,"error":e.to_string(),"ok":false})
                }
            };
            if name == "stable_character" && record["ok"] == true {
                if let Some(v) = &voice {
                    let check = record["value"]["voice_style"].clone();
                    let valid = serde_json::from_value(check)
                        .map_err(|e| e.to_string())
                        .and_then(|a| {
                            v.decide(
                                a,
                                prompts.corrector.voice_monitor.as_ref().unwrap(),
                                "probe",
                            )
                            .map_err(|e| e.to_string())
                        });
                    record["voice_validation"] = match valid {
                        Ok(d) => serde_json::json!({"ok":true,"decision":d}),
                        Err(e) => serde_json::json!({"ok":false,"error":e}),
                    };
                }
            }
            std::fs::write(
                dir.join(format!("run-{round}-{name}.json")),
                serde_json::to_string_pretty(&record)?,
            )?;
            println!(
                "round={round} lane={name} wall_ms={wall_ms} ok={}",
                record["ok"]
            );
            outcomes.push(record);
        }
        let record = serde_json::json!({"round":round,"wall_ms":wall.elapsed().as_millis() as u64,"model":"claude-opus-5-5","effort":"medium","history_turns":context.transcript.len(),"outcomes":outcomes});
        std::fs::write(
            dir.join(format!("round-{round}.json")),
            serde_json::to_string_pretty(&record)?,
        )?;
        println!("round={round} all_audits_wall_ms={}", record["wall_ms"]);
        if let Some(runtime) = client.runtime() {
            runtime
                .finish_attempt(
                    &format!("corrector-probe-{round}"),
                    Some("frozen-reference"),
                )
                .await?;
        }
    }
    Ok(())
}
