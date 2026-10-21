//! Isolated designer probe: default is request export, not a paid call.
use clap::{Parser, ValueEnum};
use nekos::Result;
use nekos::config::Error as ConfigError;
use nekos::inference::Error as InferenceError;
use std::path::PathBuf;
#[derive(Clone, Copy, ValueEnum)]
enum Backend {
    Antigravity,
    Gemini,
}
#[derive(Clone, Copy, ValueEnum)]
enum Phase {
    Opening,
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
    let config = nekos::prompt_config::BehaviorConfig::load(&args.config)?
        .drama_designer
        .ok_or_else(|| ConfigError::InvalidConfiguration("drama configuration required".into()))?;
    let phase = match args.phase {
        Phase::Opening => nekos::components::planning::designer::DesignerPhase::Opening,
        Phase::Setups => nekos::components::planning::designer::DesignerPhase::Setups,
        Phase::Payoff => nekos::components::planning::designer::DesignerPhase::Payoff,
    };
    let input: nekos::components::planning::designer::DesignerInput =
        serde_json::from_str(&std::fs::read_to_string(args.input)?)?;
    let input = input.check(phase)?;
    let request = nekos::components::planning::designer::designer_request(
        phase,
        &config.event_designer,
        &input.player_character,
        &input,
    )?;
    let rendered: serde_json::Value = serde_json::from_str(&request.input.text())?;
    let mut artifact = serde_json::json!({"instructions":request.instructions,"input":rendered,"schema":request.schema,"called":false});
    if args.call {
        let runtime = nekos_tools::runtime_configuration()?;
        nekos_tools::init_logging(&runtime)?;
        let task = match phase {
            nekos::components::planning::designer::DesignerPhase::Opening => {
                nekos::components::planning::PlanningTask::Opening
            }
            nekos::components::planning::designer::DesignerPhase::Setups => {
                nekos::components::planning::PlanningTask::Setups
            }
            nekos::components::planning::designer::DesignerPhase::Payoff => {
                nekos::components::planning::PlanningTask::Payoff
            }
        };
        let mut client_config = runtime
            .planning
            .get(&task)
            .ok_or_else(|| {
                ConfigError::InvalidConfiguration(
                    "missing selected creative function configuration".into(),
                )
            })?
            .clone();
        if let Some(backend) = args.backend {
            client_config.backend = match backend {
                Backend::Antigravity => nekos::config::BackendKind::Antigravity,
                Backend::Gemini => nekos::config::BackendKind::Gemini,
            };
        }
        if let Some(model) = args.model {
            client_config.model = model;
        }
        if let Some(effort) = args.effort {
            client_config.reasoning_effort = effort;
        }
        let client = client_config
            .clone()
            .check(&runtime.llm_backends)?
            .prepare()?
            .build_structured(None)?;
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(phase.settings(&config.event_designer).timeout_seconds),
            client.complete(&request),
        )
        .await
        .map_err(|_| InferenceError::RequestTimeout("isolated drama probe".into()))??;
        let checked = request.check_output(result.value.clone())?;
        artifact["validation"] =
            match nekos::components::planning::designer::validate_designer_output(
                &input,
                phase.settings(&config.event_designer).candidate_count,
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
