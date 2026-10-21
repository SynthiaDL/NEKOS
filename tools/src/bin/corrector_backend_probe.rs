//! Replay frozen long-context drafts through the full-context Corrector audits on one backend.
//! Usage: `[NEKOS_PROMPT_CONFIG=path] corrector_backend_probe <dir> <deepseek|codex|claude> <model> <effort> <label> <parallel_sessions>`
//! Sessions run concurrently; attempts within a session run in order, lanes in parallel.
use futures::{StreamExt, stream::FuturesUnordered};
use nekos::config::Error as ConfigError;
use nekos::{
    components::review::client::CorrectorClient,
    contracts::persistence::{ArchivedTurn, Session},
    domain::{
        narrative::TurnDraft,
        turns::{CommittedContext, TranscriptTurn},
    },
    prompt_config::BehaviorConfig,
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
    prompts: &BehaviorConfig,
    name: &str,
    fixture: Fixture,
    out: &Path,
) -> nekos::Result<()> {
    let context = CommittedContext {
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
    let state: nekos::domain::world::WorldState =
        nekos::domain::world::WorldState::decode(&fixture.state.to_string())?;
    let (_, world) = nekos_tools::world_inputs(&context, &state, None)?;
    let attempt_id = format!("probe-{}", fixture.attempt.id);
    let wall = Instant::now();
    let mut pending: FuturesUnordered<_> = prompts
        .corrector
        .audits
        .iter()
        .filter(|a| a.history == nekos::prompt_config::HistorySelection::Full)
        .map(|audit| {
            let request = nekos::components::review::requests::audit_request(
                prompts,
                audit,
                nekos::components::review::requests::AuditInput {
                    context: &context,
                    user_input: &fixture.current_input,
                    draft: &fixture.draft,
                    world_context_text: &world,
                    attempt_id: &attempt_id,
                    request_id: &attempt_id,
                },
            );
            async move {
                let started = Instant::now();
                let result = tokio::time::timeout(
                    std::time::Duration::from_secs(600),
                    client.audit_task(
                        request.task,
                        &request.instructions,
                        &request.question,
                        &request.context,
                    ),
                )
                .await;
                Ok::<_, nekos::Error>((audit.name.clone(), started.elapsed().as_millis(), result))
            }
        })
        .collect();
    let mut lanes = Vec::new();
    while let Some(result) = pending.next().await {
        let (lane, wall_ms, result) = result?;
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
        "parallel_wall_ms":wall.elapsed().as_millis(),"lanes":lanes});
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
    prompts: &BehaviorConfig,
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
    let runtime = nekos_tools::runtime_configuration()?;
    nekos_tools::init_logging(&runtime)?;
    let args: Vec<String> = std::env::args().collect();
    let dir = PathBuf::from(&args[1]);
    let (backend, model, effort, label) = (&args[2], &args[3], &args[4], &args[5]);
    let parallel = args
        .get(6)
        .expect("explicit parallel session count")
        .parse()
        .expect("parallel sessions");
    // NEKOS_PROMPT_CONFIG lets a backend-specific prompt variant replay without editing prompts.toml.
    let prompt_path = std::env::var_os("NEKOS_PROMPT_CONFIG")
        .map_or_else(|| runtime.prompt_config_path.clone(), PathBuf::from);
    let prompts = BehaviorConfig::load(&prompt_path)?;
    let out = dir.join("runs").join(label);
    std::fs::create_dir_all(&out)?;
    let backend = match backend.as_str() {
        "deepseek" => nekos::config::BackendKind::Deepseek,
        "codex" => nekos::config::BackendKind::CodexAppServer,
        "claude" => nekos::config::BackendKind::ClaudeCode,
        other => {
            return Err(
                ConfigError::InvalidConfiguration(format!("unknown backend {other}")).into(),
            );
        }
    };
    let config: nekos::config::ClientConfig = nekos::config::ClientSettings {
        backend,
        model: model.clone(),
        reasoning_effort: effort.clone(),
        thinking_enabled: None,
        openrouter_provider: None,
        max_output_tokens: None,
    }
    .into();
    let store = nekos::storage::Storage::open(out.join("probe.sqlite3")).await?;
    let client = config
        .clone()
        .check(&runtime.llm_backends)?
        .prepare()?
        .build_review(&store)?;
    let client = if backend == nekos::config::BackendKind::Deepseek
        && std::env::var_os("NEKOS_CLAIM_LEDGER").is_some()
    {
        client.with_claim_ledger()
    } else {
        client
    };
    run_all(&client, &prompts, &dir, &out, parallel).await
}
