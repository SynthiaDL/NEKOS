//! Replay frozen long-context drafts through the full-context Corrector audits on one backend.
//! Usage: [NEKOS_PROMPT_CONFIG=path] corrector_backend_probe <dir> <deepseek|codex> <model> <effort> <label> [parallel_sessions]
//! Sessions run concurrently; attempts within a session run in order, lanes in parallel.
use futures::{StreamExt, stream::FuturesUnordered};
use nekos::{
    components::review::{
        client::{CodexAppServerClient, CorrectorClient, OpenAiCorrectorClient},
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
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Instant,
};

#[derive(Deserialize)]
struct Turn {
    turn: ArchivedTurn,
    narrative: String,
}
#[derive(Deserialize)]
struct Attempt {
    id: String,
    linked_turn_id: Option<String>,
}
#[derive(Deserialize)]
struct Fixture {
    attempt: Attempt,
    session: Session,
    transcript: Vec<Turn>,
    current_time: String,
    scene_context: String,
    character_canon: String,
    current_input: String,
    // Raw snapshot: older sessions predate current drama enums; authority is its JSON text.
    state: serde_json::Value,
    draft: TurnDraft,
}

async fn run_attempt<C: CorrectorClient>(
    client: &C,
    prompts: &PromptConfig,
    name: &str,
    fixture: Fixture,
    out: &Path,
) -> nekos::Result<()> {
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
    let start = fixture.state["through_time"]
        .as_str()
        .expect("settled world time");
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
    let attempt_id = format!("probe-{}", fixture.attempt.id);
    let wall = Instant::now();
    let mut pending: FuturesUnordered<_> = prompts
        .corrector
        .audits
        .iter()
        .filter(|a| a.full_context)
        .map(|audit| {
            let question =
                render_player_character(&audit.question, &context.session.player_character);
            let logical = LogicalContext {
                input_binding: InputBinding::Whole,
                kind: ContextKind::Snapshot,
                authority: Some(Authority {
                    session_id: context.session.id.clone(),
                    lane: format!("audit:{}", audit.name),
                    context_revision: context.session.context_revision,
                    parent_turn_id: context.session.last_turn_id.clone(),
                    attempt_id: Some(attempt_id.clone()),
                    request_id: attempt_id.clone(),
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
            let instructions = &instructions;
            async move {
                let started = Instant::now();
                let result = tokio::time::timeout(
                    std::time::Duration::from_secs(600),
                    client.audit_task(audit.task, instructions, &question, &logical),
                )
                .await;
                (
                    audit.name.clone(),
                    started.elapsed().as_millis() as u64,
                    result,
                )
            }
        })
        .collect();
    let mut lanes = Vec::new();
    while let Some((lane, wall_ms, result)) = pending.next().await {
        let record = match result {
            Ok(Ok(o)) => serde_json::json!({"ok":true,"value":o.value,"usage":o.usage,
                "duration_ms":o.metrics.duration_ms,"request_attempts":o.metrics.request_attempts,
                "retry_wait_ms":o.metrics.retry_wait_ms}),
            Ok(Err(e)) => serde_json::json!({"ok":false,"error":e.to_string()}),
            Err(e) => serde_json::json!({"ok":false,"error":format!("timeout: {e}")}),
        };
        println!("{name} lane={lane} wall_ms={wall_ms} ok={}", record["ok"]);
        lanes.push(serde_json::json!({"lane":lane,"wall_ms":wall_ms,"record":record}));
    }
    let summary = serde_json::json!({"fixture":name,"attempt":fixture.attempt.id,
        "session":context.session.id,"turns":context.transcript.len(),
        "parallel_wall_ms":wall.elapsed().as_millis() as u64,"lanes":lanes});
    std::fs::write(
        out.join(format!("{name}.json")),
        serde_json::to_string_pretty(&summary)?,
    )?;
    if let Some(runtime) = client.runtime() {
        runtime
            .finish_attempt(&attempt_id, fixture.attempt.linked_turn_id.as_deref())
            .await?;
    }
    Ok(())
}

async fn run_all<C: CorrectorClient>(
    client: &C,
    prompts: &PromptConfig,
    dir: &Path,
    out: &Path,
    parallel: usize,
) -> nekos::Result<()> {
    let mut sessions: BTreeMap<String, Vec<(String, Fixture)>> = BTreeMap::new();
    let mut paths: Vec<_> = std::fs::read_dir(dir.join("fixtures"))?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<_>>()?;
    paths.sort();
    for path in paths {
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        if out.join(format!("{name}.json")).exists() {
            continue;
        }
        let fixture: Fixture = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
        sessions
            .entry(fixture.session.id.clone())
            .or_default()
            .push((name, fixture));
    }
    let results: Vec<nekos::Result<()>> = futures::stream::iter(sessions.into_values())
        .map(|attempts| async move {
            for (name, fixture) in attempts {
                run_attempt(client, prompts, &name, fixture, out).await?;
            }
            Ok(())
        })
        .buffer_unordered(parallel)
        .collect()
        .await;
    results.into_iter().collect()
}

#[tokio::main]
async fn main() -> nekos::Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter("nekos=info")
        .with_writer(std::io::stderr)
        .init();
    let args: Vec<String> = std::env::args().collect();
    let dir = PathBuf::from(&args[1]);
    let (backend, model, effort, label) = (&args[2], &args[3], &args[4], &args[5]);
    let parallel = args
        .get(6)
        .map_or(4, |p| p.parse().expect("parallel sessions"));
    // NEKOS_PROMPT_CONFIG lets a backend-specific prompt variant replay without editing prompts.toml.
    let prompt_path =
        std::env::var("NEKOS_PROMPT_CONFIG").unwrap_or_else(|_| "prompts.toml".into());
    let prompts = PromptConfig::load(Path::new(&prompt_path))?;
    let out = dir.join("runs").join(label);
    std::fs::create_dir_all(&out)?;
    match backend.as_str() {
        "deepseek" => {
            let client = OpenAiCorrectorClient::new(
                std::env::var("DEEPSEEK_API_KEY").expect("DEEPSEEK_API_KEY"),
                "https://api.deepseek.com",
                model.clone(),
                3,
                effort.clone(),
            )?
            .with_deepseek()?;
            let client = if std::env::var_os("NEKOS_CLAIM_LEDGER").is_some() {
                client.with_claim_ledger()
            } else {
                client
            };
            run_all(&client, &prompts, &dir, &out, parallel).await
        }
        "codex" => {
            let store = nekos::storage::Storage::open(out.join("probe.sqlite3")).await?;
            let client = CodexAppServerClient::new(
                store,
                std::env::var("NEKOS_CODEX_BIN").unwrap_or_else(|_| "codex".into()),
                model.clone(),
                effort.clone(),
            )?
            .with_cache_read_ratio(0.1)?;
            run_all(&client, &prompts, &dir, &out, parallel).await
        }
        other => panic!("unknown backend {other}"),
    }
}
