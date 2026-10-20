//! Isolated designer probe: default is request export, not a paid call.
use clap::{Parser, ValueEnum};
use nekos::{
    Result,
    inference::types::{StructuredClient, StructuredRequest},
};
use std::{path::PathBuf, sync::Arc};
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
    #[arg(long, default_value = "prompts.toml")]
    config: PathBuf,
    #[arg(long, value_enum, default_value = "antigravity")]
    backend: Backend,
    #[arg(long, default_value = "gemini-3.8-flash-low")]
    model: String,
    #[arg(long, default_value = "low")]
    effort: String,
    #[arg(long, default_value = "agy")]
    antigravity_bin: String,
    /// Explicit model-call opt-in (uses API or account quota); never commits gameplay.
    #[arg(long)]
    call: bool,
}
#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let config = nekos::prompt_config::PromptConfig::load(&args.config)?
        .drama_designer
        .ok_or_else(|| nekos::Error::InvalidPromptConfig("drama configuration required".into()))?;
    let phase = match args.phase {
        Phase::Opening => "opening",
        Phase::Setups => "setups",
        Phase::Payoff => "payoff",
    };
    let schema = match args.phase {
        Phase::Setups => serde_json::to_value(schemars::schema_for!(
            nekos::domain::drama::events::HookProposals
        ))?,
        _ => serde_json::to_value(schemars::schema_for!(
            nekos::domain::drama::events::Openings
        ))?,
    };
    let mut input: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(args.input)?)?;
    input["phase"] = phase.into();
    input["candidate_count"] = config.event_designer.candidate_count.into();
    let request = StructuredRequest {
        logical_context: None,
        name: format!("drama_{phase}"),
        instructions: config.event_designer.instructions,
        developer_instructions: String::new(),
        input: serde_json::to_string(&input)?.into(),
        schema,
        options: nekos::inference::types::CallOptions {
            thinking_enabled: Some(true),
            ..Default::default()
        },
    };
    let mut artifact = serde_json::json!({"instructions":request.instructions,"input":input,"schema":request.schema,"called":false});
    if args.call {
        dotenvy::dotenv().ok();
        let client: Arc<dyn StructuredClient> = match args.backend {
            Backend::Antigravity => Arc::new(
                nekos::inference::backends::antigravity::AntigravityTransport::new(
                    args.antigravity_bin,
                    args.model,
                    args.effort,
                )?,
            ),
            Backend::Gemini => {
                let key = std::env::var("GEMINI_API_KEY").map_err(|_| {
                    nekos::Error::InvalidPromptConfig(
                        "GEMINI_API_KEY required only with --call --backend gemini".into(),
                    )
                })?;
                let base = std::env::var("NEKOS_GEMINI_API_BASE")
                    .unwrap_or_else(|_| "https://generativelanguage.googleapis.com/v1beta".into());
                Arc::new(
                    nekos::inference::backends::http::GeminiClient::new_with_network(
                        key,
                        &base,
                        &args.model,
                        1,
                        None,
                        None,
                    )?,
                )
            }
        };
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(config.event_designer.timeout_seconds),
            client.complete(&request),
        )
        .await
        .map_err(|_| nekos::Error::RequestTimeout("isolated drama probe".into()))??;
        let result = request.decode::<serde_json::Value>(result)?;
        artifact["called"] = true.into();
        artifact["value"] = result.value;
        artifact["usage"] = serde_json::to_value(result.usage)?;
    }
    std::fs::write(args.output, serde_json::to_string_pretty(&artifact)?)?;
    Ok(())
}
