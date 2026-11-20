//! Isolated designer probe: default is request export, not a paid call.
use clap::{Parser, ValueEnum};
use nekos::Result;
use nekos::config::Error as ConfigError;
use nekos_inference::Error as InferenceError;
use nekos_inference::types::StructuredClient;
use std::path::PathBuf;
#[derive(Clone, Copy, ValueEnum)]
enum Backend {
    Antigravity,
    Gemini,
}
#[derive(Clone, Copy, ValueEnum)]
enum Phase {
    Comedy,
    Setups,
    Payoff,
}
#[derive(Parser)]
struct Args {
    #[arg(long, value_enum)]
    phase: Phase,
    #[arg(long)]
    input: PathBuf,
    #[arg(long)]
    output: PathBuf,
    #[arg(long)]
    config: PathBuf,
    #[arg(long, value_enum)]
    backend: Option<Backend>,
    #[arg(long)]
    model: Option<String>,
    #[arg(long)]
    effort: Option<String>,
    /// Explicit model-call opt-in (uses API or account quota); never commits gameplay.
    #[arg(long)]
    call: bool,
}
#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let config = nekos::components::planning::config::file::load_drama_config(&args.config)?
        .ok_or_else(|| ConfigError::InvalidConfiguration("drama configuration required".into()))?;
    let phase = match args.phase {
        Phase::Comedy => nekos_tools::designer::DesignerPhase::Comedy,
        Phase::Setups => nekos_tools::designer::DesignerPhase::Setups,
        Phase::Payoff => nekos_tools::designer::DesignerPhase::Payoff,
    };
    let input: nekos_tools::designer::DesignerInput =
        serde_json::from_str(&std::fs::read_to_string(args.input)?)?;
    let input = input.check(phase)?;
    let request = nekos_tools::designer::designer_request(config.event_designer(), &input)?;
    let rendered: serde_json::Value = serde_json::from_str(&request.input.text())?;
    let mut artifact = serde_json::json!({"instructions":request.instructions,"input":rendered,"schema":request.schema,"called":false});
    if args.call {
        let runtime = nekos_tools::runtime_configuration()?;
        nekos_tools::init_logging(&runtime)?;
        let task = match phase {
            nekos_tools::designer::DesignerPhase::Comedy => {
                nekos::components::planning::PlanningTask::Comedy
            }
            nekos_tools::designer::DesignerPhase::Setups => {
                nekos::components::planning::PlanningTask::Setups
            }
            nekos_tools::designer::DesignerPhase::Payoff => {
                nekos::components::planning::PlanningTask::Payoff
            }
        };
        let client_config = runtime.planning().get(&task).ok_or_else(|| {
            ConfigError::InvalidConfiguration(
                "missing selected creative function configuration".into(),
            )
        })?;
        let settings = client_config.backend();
        let configured_model = client_config.model();
        let backend = match args.backend {
            Some(Backend::Antigravity) => nekos::config::BackendKind::Antigravity,
            Some(Backend::Gemini) => nekos::config::BackendKind::Gemini,
            None => settings.kind(),
        };
        let model = args.model.unwrap_or_else(|| configured_model.clone());
        let effort = match args.effort.as_deref() {
            Some(effort) => Some(effort),
            None if backend == nekos::config::BackendKind::Gemini => None,
            None => settings.reasoning_effort(),
        };
        let client_config =
            nekos_tools::reconfigure_client(client_config, backend, &model, effort)?;
        let storage = nekos_storage::Storage::open_in_memory().await?;
        let client = nekos::config::prepare_client(client_config, runtime.llm_backends())?
            .build_structured(&storage)?;
        let schema = request.schema.clone();
        let request_name = request.name.clone();
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(phase.settings(config.event_designer()).timeout_seconds),
            client.complete(request),
        )
        .await
        .map_err(|_| InferenceError::RequestTimeout("isolated drama probe".into()))??;
        let checked = nekos_inference::types::SchemaValue::new(result.value.clone())
            .check(&schema, &request_name)?;
        artifact["validation"] = match nekos_tools::designer::validate_designer_output(
            &input,
            phase.settings(config.event_designer()).candidate_count,
            checked,
        ) {
            Ok(report) => serde_json::json!({"passed":true,"report":report}),
            Err(error) => serde_json::json!({"passed":false,"error":error.to_string()}),
        };
        artifact["called"] = true.into();
        artifact["value"] = result.value;
        artifact["usage"] = serde_json::to_value(result.usage)?;
    }
    std::fs::write(args.output, serde_json::to_string_pretty(&artifact)?)?;
    Ok(())
}
