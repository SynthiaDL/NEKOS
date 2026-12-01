//! Replay frozen long-context drafts through the full-context Corrector audits on one backend.
//! Usage: `NEKOS_REVIEW_CONFIG=path corrector_backend_probe <dir> <deepseek|codex|claude> <model> <effort> <label> <parallel_sessions>`
//! Sessions run concurrently; attempts within a session run in order, lanes in parallel.
use futures::{StreamExt, stream::FuturesUnordered};
use nekos::components::review::client::audit_task;
use nekos::components::review::config::CheckedReviewConfig;
use nekos::components::review::requests::AuditRequest;
use nekos::components::writing::TurnDraft;
use nekos::config::Error as ConfigError;
use nekos_contracts::persistence::Session;
use nekos_inference::types::StructuredClient;
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Instant,
};

enum ReplayClient {
    Production(nekos_inference::types::ConfiguredClient<nekos_inference::InferenceClient>),
    ClaimLedger(nekos_inference::types::ConfiguredClient<nekos_inference::InferenceClient>),
}
impl ReplayClient {
    fn with_session(&self, lanes: &nekos_inference::SessionLanes) -> Self {
        match self {
            Self::Production(c) => Self::Production(c.with_session(lanes)),
            Self::ClaimLedger(c) => Self::ClaimLedger(c.with_session(lanes)),
        }
    }
    async fn audit(
        &self,
        request: &AuditRequest,
    ) -> nekos::Result<
        nekos::components::review::client::ReviewOutput<
            nekos::components::review::types::AuditResult,
        >,
    > {
        match self {
            Self::Production(client) => {
                audit_task(
                    client,
                    request.task,
                    &request.instructions,
                    &request.context,
                )
                .await
            }
            Self::ClaimLedger(client) => nekos_tools::claim_ledger::audit(client, request).await,
        }
    }
    fn runtime(&self) -> Option<&nekos_inference::Runtime> {
        match self {
            Self::Production(client) | Self::ClaimLedger(client) => client.runtime(),
        }
    }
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
    transcript: Vec<nekos_tools::ReplayTurn>,
    current_time: String,
    scene_context: String,
    current_input: String,
    // Raw snapshot: older sessions predate current drama enums; authority is its JSON text.
    state: serde_json::Value,
    draft: TurnDraft,
}

async fn run_attempt(
    client: &ReplayClient,
    prompts: &CheckedReviewConfig,
    name: &str,
    fixture: Fixture,
    out: &Path,
) -> nekos::Result<()> {
    let context = nekos_tools::story_context(
        fixture.session,
        fixture.transcript,
        fixture.current_time,
        fixture.scene_context,
    );
    let state: nekos::components::planning::state::PlanningState =
        nekos::components::planning::state::PlanningState::decode(&fixture.state.to_string())?;
    let worlds = nekos_tools::world_inputs(&context, &state, None)?;
    let draft = fixture.draft.check(&context.session.player_character)?;
    let attempt_id = format!("probe-{}", fixture.attempt.id);
    let wall = Instant::now();
    let mut pending: FuturesUnordered<_> = prompts
        .audits
        .iter()
        .filter(|a| a.history == nekos::components::context::HistorySelection::Full)
        .map(|audit| {
            let request = nekos::components::review::requests::audit_request(
                audit,
                nekos::components::review::requests::AuditInput {
                    context: &context,
                    user_input: &fixture.current_input,
                    draft: &draft,
                    world_context_text: &worlds.review,
                    continuity_timing_text: &worlds.continuity_timing,
                    attempt_id: &attempt_id,
                    request_id: &attempt_id,
                },
            );
            async move {
                let started = Instant::now();
                let result = tokio::time::timeout(
                    std::time::Duration::from_secs(600),
                    client.audit(&request),
                )
                .await;
                Ok::<_, nekos::Error>((audit.id.clone(), started.elapsed().as_millis(), result))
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
        let completion = fixture.attempt.linked_turn_id.as_deref().map_or(
            nekos_inference::AttemptCompletion::Aborted,
            nekos_inference::AttemptCompletion::TurnCommitted,
        );
        runtime.finish_attempt(&attempt_id, completion).await?;
    }
    Ok(())
}

async fn run_all(
    client: &ReplayClient,
    prompts: &CheckedReviewConfig,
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
    let results: Vec<nekos::Result<()>> = futures::stream::iter(sessions.into_iter())
        .map(|(id, attempts)| async move {
            let lanes = client
                .runtime()
                .expect("prepared transport")
                .open_session(&id)?;
            let client = client.with_session(&lanes);
            for (name, fixture) in attempts {
                run_attempt(&client, prompts, &name, fixture, out).await?;
            }
            lanes.close().await;
            Ok(())
        })
        .buffer_unordered(parallel)
        .collect()
        .await;
    results.into_iter().collect()
}

#[derive(clap::Parser)]
struct Args {
    directory: PathBuf,
    backend: String,
    model: String,
    effort: String,
    label: String,
    parallel_sessions: usize,
}

#[tokio::main]
async fn main() -> nekos::Result<()> {
    let Args {
        directory: dir,
        backend,
        model,
        effort,
        label,
        parallel_sessions: parallel,
    } = <Args as clap::Parser>::parse();
    if parallel == 0 {
        return Err(
            ConfigError::InvalidConfiguration("parallel_sessions must be positive".into()).into(),
        );
    }
    let runtime = nekos_tools::runtime_configuration()?;
    nekos_tools::init_logging(&runtime)?;
    // NEKOS_REVIEW_CONFIG lets a backend-specific prompt variant replay without editing review.toml.
    let prompt_path = std::env::var_os("NEKOS_REVIEW_CONFIG")
        .map(PathBuf::from)
        .ok_or_else(|| {
            ConfigError::InvalidConfiguration(
                "NEKOS_REVIEW_CONFIG must name the review configuration for this experiment".into(),
            )
        })?;
    let prompts = nekos::components::review::config::file::load_review_config(&prompt_path)?;
    let out = dir.join("runs").join(&label);
    std::fs::create_dir_all(&out)?;
    let backend = match backend.as_str() {
        "deepseek" => "deepseek",
        "codex" => "codex-app-server",
        "claude" => "claude-code",
        other => {
            return Err(
                ConfigError::InvalidConfiguration(format!("unknown backend {other}")).into(),
            );
        }
    };
    let config: nekos::config::ClientConfig = if backend == "deepseek" {
        serde_json::from_value(serde_json::json!({
            "backend": backend,
            "model": model,
            "reasoning_effort": effort,
            "thinking": "backend",
            "max_output_tokens": "unlimited",
        }))?
    } else {
        serde_json::from_value(serde_json::json!({
            "backend": backend,
            "model": model,
            "reasoning_effort": effort,
            "thinking": "backend",
        }))?
    };
    let store = nekos_storage::Storage::open(out.join("probe.sqlite3")).await?;
    let config = nekos::config::prepare_client(config, runtime.llm_backends())?;
    let client = if backend == "deepseek" && std::env::var_os("NEKOS_CLAIM_LEDGER").is_some() {
        ReplayClient::ClaimLedger(config.build_structured(&store)?)
    } else {
        ReplayClient::Production(config.build_structured(&store)?)
    };
    run_all(&client, &prompts, &dir, &out, parallel).await
}
