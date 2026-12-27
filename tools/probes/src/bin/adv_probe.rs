//! Production-aligned ADV selection & portrait direction probe (export, offline replay, live).
use clap::{Parser, ValueEnum};
use nekos::Result;
use nekos::components::adv::{Binding, Decision, Protocol};
use nekos::config::{
    BackendKind, ClientConfig, Error as ConfigError, StartupClient, prepare_client,
};
use nekos_inference::{
    AttemptCompletion, InferenceClient,
    types::{ConfiguredClient, StructuredClient},
};
use nekos_tools::adv::{
    AdvFixture, AdvSession, Checked, ClientOverride, TurnSummary, build_story, collect_jobs,
    create_fresh_output_dir, drive_protocol, ensure_output_dir_absent, export_single_turn,
    replay_results, write_json_pretty, write_output_artifact, write_request_artifacts, write_story,
};
use std::{path::PathBuf, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum CliBackend {
    #[value(name = "antigravity")]
    Antigravity,
    #[value(name = "codex-app-server")]
    CodexAppServer,
    #[value(name = "claude-code")]
    ClaudeCode,
}

impl From<CliBackend> for BackendKind {
    fn from(value: CliBackend) -> Self {
        match value {
            CliBackend::Antigravity => Self::Antigravity,
            CliBackend::CodexAppServer => Self::CodexAppServer,
            CliBackend::ClaudeCode => Self::ClaudeCode,
        }
    }
}

#[derive(Parser)]
#[allow(clippy::struct_excessive_bools)]
#[command(
    about = "Run, export, or replay production ADV background selection and portrait direction"
)]
struct Args {
    /// Path to the ADV turn fixture JSON file.
    #[arg(long)]
    fixture: PathBuf,

    /// Fresh output directory (must not already exist; missing parents are created).
    #[arg(long)]
    output_dir: PathBuf,

    /// Export production request(s) for a single-turn fixture without preparing any backend.
    #[arg(long, conflicts_with_all = ["results", "emit_story"])]
    export_only: bool,

    /// Offline replay from a prior run directory or its records/ subdirectory.
    #[arg(long, conflicts_with = "export_only")]
    results: Option<PathBuf>,

    /// Emit story.json and assets/*.png compatible with scripts/adv-preview.ts.
    #[arg(long, conflicts_with = "export_only")]
    emit_story: bool,

    /// Disable portrait direction even when configured in `NEKOS_CONFIG`.
    #[arg(long)]
    no_direction: bool,

    /// Disable Protocol repair loops in live mode (fail on first validation error).
    #[arg(long, conflicts_with_all = ["export_only", "results"])]
    no_repair: bool,

    /// Override ADV selection instructions prompt file (export and live modes only).
    #[arg(long, conflicts_with = "results")]
    instructions: Option<PathBuf>,

    /// Override ADV portrait direction instructions prompt file (export and live modes only; errors if direction is disabled).
    #[arg(long, conflicts_with = "results")]
    direction_instructions: Option<PathBuf>,

    /// Override selection backend (requires --model and --effort; live mode only).
    #[arg(long, value_enum)]
    backend: Option<CliBackend>,

    /// Override selection model (requires --backend and --effort; live mode only).
    #[arg(long)]
    model: Option<String>,

    /// Override selection reasoning effort (requires --backend and --model; live mode only).
    #[arg(long)]
    effort: Option<String>,

    /// Override direction backend (requires --direction-model and --direction-effort; live mode only).
    #[arg(long, value_enum)]
    direction_backend: Option<CliBackend>,

    /// Override direction model (requires --direction-backend and --direction-effort; live mode only).
    #[arg(long)]
    direction_model: Option<String>,

    /// Override direction reasoning effort (requires --direction-backend and --direction-model; live mode only).
    #[arg(long)]
    direction_effort: Option<String>,
}

struct LiveClients {
    selection: ConfiguredClient<InferenceClient>,
    direction: Option<ConfiguredClient<InferenceClient>>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let selection_override =
        ClientOverride::parse("", args.backend.map(Into::into), args.model, args.effort)?;
    let direction_override = ClientOverride::parse(
        "direction-",
        args.direction_backend.map(Into::into),
        args.direction_model,
        args.direction_effort,
    )?;
    if (args.export_only || args.results.is_some())
        && (selection_override.is_some() || direction_override.is_some())
    {
        return Err(ConfigError::InvalidConfiguration(
            "client overrides (--backend/--model/--effort and --direction-*) are not allowed with --export-only or --results"
                .into(),
        )
        .into());
    }
    ensure_output_dir_absent(&args.output_dir)?;

    let runtime = nekos_tools::runtime_configuration()?;
    nekos_tools::init_logging(&runtime)?;

    let mut binding = runtime.adv().clone().ok_or_else(|| {
        ConfigError::InvalidConfiguration(
            "ADV is disabled in NEKOS_CONFIG (enable [adv] to run adv_probe)".into(),
        )
    })?;
    if args.no_direction {
        binding = binding.without_direction();
    }
    if let Some(path) = &args.instructions {
        let prompt = std::fs::read_to_string(path)?;
        binding = binding.with_instructions(prompt)?;
    }
    if let Some(path) = &args.direction_instructions {
        if binding.direction().is_none() {
            return Err(ConfigError::InvalidConfiguration(
                "--direction-instructions cannot be used when ADV direction is disabled".into(),
            )
            .into());
        }
        let prompt = std::fs::read_to_string(path)?;
        binding = binding.with_direction_instructions(prompt)?;
    }
    if direction_override.is_some() && binding.direction().is_none() {
        return Err(ConfigError::InvalidConfiguration(
            "--direction-backend/--direction-model/--direction-effort cannot be used when ADV direction is disabled"
                .into(),
        )
        .into());
    }

    let catalog = runtime.catalog().clone();
    let raw_fixture = std::fs::read_to_string(&args.fixture)?;
    let fixture: AdvFixture = serde_json::from_str(&raw_fixture)?;
    let fixture = fixture.check(&catalog, runtime.player_character(), args.emit_story)?;

    if args.export_only {
        export_single_turn(&fixture, catalog, &binding, &args.output_dir)?;
        println!(
            "exported turn {} -> {}",
            fixture.turns()[0].turn(),
            args.output_dir.display()
        );
        return Ok(());
    }

    if let Some(results_dir) = &args.results {
        let summaries = replay_results(
            &fixture,
            &catalog,
            &binding,
            results_dir,
            &args.output_dir,
            args.emit_story,
        )?;
        for summary in &summaries {
            println!("turn {}: {}", summary.turn, summary.summary);
        }
        return Ok(());
    }

    let selection_prepared = match selection_override {
        Some(ov) => {
            let reconfigured = nekos_tools::reconfigure_client(
                &binding.client,
                ov.backend,
                &ov.model,
                Some(&ov.effort),
            )?;
            prepare_client(reconfigured, runtime.llm_backends())?
        }
        None => runtime.prepare_selected_client(StartupClient::Adv)?,
    };
    let direction_prepared = binding
        .direction()
        .map(|director| -> Result<_> {
            match direction_override {
                Some(ov) => {
                    let reconfigured = nekos_tools::reconfigure_client(
                        director.client(),
                        ov.backend,
                        &ov.model,
                        Some(&ov.effort),
                    )?;
                    Ok(prepare_client(reconfigured, runtime.llm_backends())?)
                }
                None => Ok(runtime.prepare_selected_client(StartupClient::AdvDirection)?),
            }
        })
        .transpose()?;

    let records_dir = create_fresh_output_dir(&args.output_dir)?;
    let probe_store = nekos_storage::Storage::open(args.output_dir.join("probe.sqlite3")).await?;
    let selection_client = selection_prepared.build_structured(&probe_store)?;
    let direction_client = direction_prepared
        .map(|prepared| prepared.build_structured(&probe_store))
        .transpose()?;

    let mut session = AdvSession::new(catalog.clone(), &fixture);
    let session_id = session.session_id().to_owned();
    let mut sessions = nekos_tools::ReplaySessions::default();
    let clients = LiveClients {
        selection: sessions.bind(&selection_client, &session_id)?,
        direction: direction_client
            .as_ref()
            .map(|client| sessions.bind(client, &session_id))
            .transpose()?,
    };

    let outcome = run_live_turns(
        &mut session,
        &fixture,
        &catalog,
        &binding,
        &clients,
        &records_dir,
        &args.output_dir,
        !args.no_repair,
        args.emit_story,
    )
    .await;
    sessions.close().await;
    let summaries = outcome?;
    for summary in &summaries {
        println!("turn {}: {}", summary.turn, summary.summary);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_live_turns(
    session: &mut AdvSession,
    fixture: &AdvFixture<Checked>,
    catalog: &Arc<nekos::components::adv::Catalog>,
    binding: &Binding<ClientConfig>,
    clients: &LiveClients,
    records_dir: &std::path::Path,
    output_dir: &std::path::Path,
    allow_repair: bool,
    emit_story: bool,
) -> Result<Vec<TurnSummary>> {
    let mut summaries = Vec::with_capacity(fixture.turns().len());
    let mut all_jobs = Vec::new();

    for turn in fixture.turns() {
        let turn_num = turn.turn();
        let req_id = format!("adv-probe-req-{turn_num}");
        let attempt_id = format!("adv-probe-attempt-{turn_num}");
        let prepared = session.prepare_turn(turn, &req_id, &attempt_id, binding)?;

        write_request_artifacts(
            records_dir,
            turn_num,
            "selection",
            &prepared.selection_request,
        )?;
        let selection_protocol = Protocol::selection(
            prepared.selection,
            prepared.selection_request,
            binding.repair(),
        );
        let direction_protocol = match (prepared.direction, binding.direction()) {
            (Some((direction, dir_request)), Some(director)) => {
                write_request_artifacts(records_dir, turn_num, "direction", &dir_request)?;
                Some(Protocol::direction(
                    direction,
                    dir_request,
                    director.repair(),
                ))
            }
            _ => None,
        };

        let call_result = match (clients.direction.as_ref(), direction_protocol) {
            (Some(dir_client), Some(dir_protocol)) => {
                let sel_fut = drive_protocol(selection_protocol, allow_repair, |req| {
                    let client = &clients.selection;
                    async move { Ok(client.complete(req).await?) }
                });
                let dir_fut = drive_protocol(dir_protocol, allow_repair, |req| async move {
                    Ok(dir_client.complete(req).await?)
                });
                tokio::try_join!(sel_fut, dir_fut).map(|(sel, dir)| (sel, Some(dir)))
            }
            _ => drive_protocol(selection_protocol, allow_repair, |req| {
                let client = &clients.selection;
                async move { Ok(client.complete(req).await?) }
            })
            .await
            .map(|sel| (sel, None)),
        };

        let (sel_outcome, dir_outcome) = match call_result {
            Ok(outcomes) => outcomes,
            Err(error) => {
                finish_turn_attempt(clients, &attempt_id, AttemptCompletion::Aborted).await;
                return Err(error);
            }
        };

        let (sel_decision, sel_recorded, sel_usage, sel_repairs) =
            sel_outcome.into_recorded_output();
        write_output_artifact(records_dir, turn_num, "selection", &sel_recorded)?;
        let (mut track, prediction_warning) = match sel_decision {
            Decision::Background(track, warning) => (track, warning),
            Decision::Foreground(_) => unreachable!("selection protocol returns background"),
        };

        let mut dir_repairs = None;
        let mut dir_usage = None;
        if let Some(outcome) = dir_outcome {
            let (dir_decision, dir_recorded, usage, repairs) = outcome.into_recorded_output();
            write_output_artifact(records_dir, turn_num, "direction", &dir_recorded)?;
            match dir_decision {
                Decision::Foreground(directed) => directed.apply(&mut track),
                Decision::Background(_, _) => unreachable!("direction protocol returns foreground"),
            }
            dir_repairs = (repairs > 0).then_some(repairs);
            dir_usage = Some(usage);
        }

        let jobs = binding
            .painting()
            .map(|painting| collect_jobs(turn_num, &track, painting))
            .unwrap_or_default();
        all_jobs.extend(jobs.iter().cloned());
        summaries.push(TurnSummary {
            turn: turn_num,
            summary: track.summary(),
            track: track.details(),
            prediction_warning,
            jobs,
            selection_repairs: (sel_repairs > 0).then_some(sel_repairs),
            direction_repairs: dir_repairs,
            selection_usage: Some(sel_usage),
            direction_usage: dir_usage,
        });

        let committed_id = session.commit_turn(turn, track)?;
        finish_turn_attempt(
            clients,
            &attempt_id,
            AttemptCompletion::TurnCommitted(&committed_id),
        )
        .await;
    }

    write_json_pretty(&output_dir.join("summary.json"), &summaries)?;
    if binding.painting().is_some() {
        write_json_pretty(&output_dir.join("jobs.json"), &all_jobs)?;
    }
    if emit_story {
        let bundle = build_story(
            fixture,
            session.timeline(),
            catalog,
            binding
                .direction()
                .map(|director| director.portraits().as_ref()),
        )?;
        write_story(output_dir, &bundle)?;
    }
    Ok(summaries)
}

async fn finish_turn_attempt(
    clients: &LiveClients,
    attempt_id: &str,
    completion: AttemptCompletion<'_>,
) {
    if let Some(runtime) = clients.selection.runtime()
        && let Err(error) = runtime.finish_attempt(attempt_id, completion).await
    {
        tracing::warn!(%error, attempt_id, "failed to finalize ADV selection probe attempt");
    }
    if let Some(dir_client) = clients.direction.as_ref()
        && let Some(runtime) = dir_client.runtime()
        && let Err(error) = runtime.finish_attempt(attempt_id, completion).await
    {
        tracing::warn!(%error, attempt_id, "failed to finalize ADV direction probe attempt");
    }
}
