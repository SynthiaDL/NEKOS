//! Export or run an isolated continuation of a committed joke.
use clap::{Parser, ValueEnum};
use nekos::Result;
use nekos::config::Error as ConfigError;
use nekos_inference::Error as InferenceError;
use nekos_inference::types::StructuredClient;
use std::path::PathBuf;
#[derive(Clone, Copy, ValueEnum)]
enum Backend {
    Antigravity,
    Codex,
    Claude,
}
#[derive(Parser)]
#[command(about = "Export a running-gag escalation request, or opt into a model call")]
struct Args {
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
    /// Explicit model-call opt-in (uses account quota); never commits gameplay.
    #[arg(long)]
    call: bool,
}
#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let config = nekos::components::planning::config::file::load_drama_config(&args.config)?
        .ok_or_else(|| ConfigError::InvalidConfiguration("drama configuration required".into()))?;
    let escalation = &config.event_designer().comedy_escalation;
    let input: nekos_tools::designer::EscalationInput =
        serde_json::from_str(&std::fs::read_to_string(args.input)?)?;
    let input = input.check(escalation)?;
    let request = input.request()?;
    let rendered: serde_json::Value = serde_json::from_str(&request.input.text())?;
    let mut artifact = serde_json::json!({"instructions":request.instructions,"input":rendered,"schema":request.schema,"called":false});
    if args.call {
        let runtime = nekos_tools::runtime_configuration()?;
        nekos_tools::init_logging(&runtime)?;
        let task = nekos::components::planning::PlanningTask::ComedyEscalation;
        let client_config = runtime.planning().get(&task).ok_or_else(|| {
            ConfigError::InvalidConfiguration(
                "missing selected creative function configuration".into(),
            )
        })?;
        let settings = client_config.backend();
        let configured_model = client_config.model();
        let backend = match args.backend {
            Some(Backend::Antigravity) => nekos::config::BackendKind::Antigravity,
            Some(Backend::Codex) => nekos::config::BackendKind::CodexAppServer,
            Some(Backend::Claude) => nekos::config::BackendKind::ClaudeCode,
            None => settings.kind(),
        };
        let model = args.model.unwrap_or_else(|| configured_model.clone());
        let effort = args
            .effort
            .as_deref()
            .or_else(|| settings.reasoning_effort());
        let client_config =
            nekos_tools::reconfigure_client(client_config, backend, &model, effort)?;
        let storage = nekos_storage::Storage::open_in_memory().await?;
        let client = nekos::config::prepare_client(client_config, runtime.llm_backends())?
            .build_structured(&storage)?;
        let schema = request.schema.clone();
        let request_name = request.name.clone();
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(escalation.timeout_seconds),
            client.complete(request),
        )
        .await
        .map_err(|_| InferenceError::RequestTimeout("isolated drama probe".into()))??;
        let checked = nekos_inference::types::SchemaValue::new(result.value.clone())
            .check(&schema, &request_name)?;
        artifact["validation"] = match input.check_output(checked) {
            Ok(decision) => serde_json::json!({"passed":true,"decision":decision}),
            Err(error) => serde_json::json!({"passed":false,"error":error.to_string()}),
        };
        artifact["called"] = true.into();
        artifact["value"] = result.value;
        artifact["usage"] = serde_json::to_value(result.usage)?;
        artifact["metrics"] = serde_json::json!({
            "duration_ms": result.metrics.duration_ms,
            "request_attempts": result.metrics.request_attempts,
            "retry_wait_ms": result.metrics.retry_wait_ms
        });
    }
    std::fs::write(args.output, serde_json::to_string_pretty(&artifact)?)?;
    Ok(())
}
