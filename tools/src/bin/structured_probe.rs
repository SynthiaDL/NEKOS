//! Opt-in experiment runner: explicit input artifacts, storage-free transports, no gameplay commit.
use clap::{Parser, ValueEnum};
use nekos::config::ClientConfig;
use nekos::{Result, inference::types::StructuredRequest};
use std::path::PathBuf;
#[derive(Clone, ValueEnum)]
enum Backend {
    Openai,
    Openrouter,
    Gemini,
    Codex,
    Antigravity,
}
#[derive(Parser)]
struct Args {
    #[arg(long, value_enum)]
    backend: Backend,
    #[arg(long)]
    model: String,
    #[arg(long)]
    effort: String,
    #[arg(long)]
    instructions: PathBuf,
    #[arg(long)]
    developer_instructions: Option<PathBuf>,
    #[arg(long)]
    input: PathBuf,
    #[arg(long)]
    schema: PathBuf,
    #[arg(long)]
    output: PathBuf,
    #[arg(long)]
    provider: Option<String>,
    #[arg(long,value_parser=["backend","enabled","disabled"])]
    thinking: String,
    #[arg(long)]
    max_output_tokens: u32,
}
#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let runtime = nekos_tools::runtime_configuration()?;
    nekos_tools::init_logging(&runtime)?;
    let request = StructuredRequest {
        logical_context: None,
        options: nekos::inference::types::CallOptions::default(),
        developer_instructions: args
            .developer_instructions
            .map(std::fs::read_to_string)
            .transpose()?
            .unwrap_or_default(),
        name: "experiment".into(),
        instructions: std::fs::read_to_string(args.instructions)?,
        input: std::fs::read_to_string(args.input)?.into(),
        schema: serde_json::from_str(&std::fs::read_to_string(args.schema)?)?,
    };
    if !matches!(args.backend, Backend::Openrouter) && args.provider.is_some() {
        return Err(nekos::config::Error::InvalidConfiguration(
            "provider is only supported for OpenRouter".into(),
        )
        .into());
    }
    let backend = match args.backend {
        Backend::Openai => "openai",
        Backend::Openrouter => "openrouter",
        Backend::Gemini => "gemini",
        Backend::Codex => "codex-app-server",
        Backend::Antigravity => "antigravity",
    };
    let provider = match args.provider {
        Some(provider) => provider,
        None if backend == "openrouter" => {
            return Err(nekos::config::Error::InvalidConfiguration(
                "OpenRouter provider must be set".into(),
            )
            .into());
        }
        None => String::new(),
    };
    let config: ClientConfig = serde_json::from_value(serde_json::json!({
        "backend": backend,
        "model": args.model,
        "reasoning_effort": args.effort,
        "thinking": args.thinking,
        "provider": provider,
        "max_output_tokens": args.max_output_tokens,
    }))?;
    let client = config
        .clone()
        .check(runtime.llm_backends())?
        .prepare()?
        .build_structured(None)?;
    let result = request.decode::<serde_json::Value, _>(client.complete(&request).await?)?;
    let artifact = serde_json::json!({"value":result.value,"usage":result.usage,"metrics":{"duration_ms":result.metrics.duration_ms,"request_attempts":result.metrics.request_attempts,"retry_wait_ms":result.metrics.retry_wait_ms}});
    std::fs::write(args.output, serde_json::to_string_pretty(&artifact)?)?;
    Ok(())
}
