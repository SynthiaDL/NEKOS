//! Opt-in experiment runner: explicit input artifacts, storage-free transports, no gameplay commit.
use clap::{Parser, ValueEnum};
use nekos::config::ClientConfig;
use nekos::{Result, inference::types::StructuredRequest};
use std::path::PathBuf;
#[derive(Clone, ValueEnum)]
enum Backend {
    #[value(name = "openai")]
    OpenAi,
    #[value(name = "openrouter")]
    OpenRouter,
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
    effort: Option<String>,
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
    max_output_tokens: Option<String>,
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
    let backend = match args.backend {
        Backend::OpenAi => "openai",
        Backend::OpenRouter => "openrouter",
        Backend::Gemini => "gemini",
        Backend::Codex => "codex-app-server",
        Backend::Antigravity => "antigravity",
    };
    let mut map = serde_json::Map::new();
    map.insert("backend".into(), backend.into());
    map.insert("model".into(), args.model.into());
    map.insert("thinking".into(), args.thinking.into());
    if let Some(effort) = args.effort {
        map.insert("reasoning_effort".into(), effort.into());
    }
    if let Some(provider) = args.provider {
        map.insert("provider".into(), provider.into());
    }
    if let Some(limit) = args.max_output_tokens {
        let value = limit.parse::<i64>().map_or_else(
            |_| serde_json::Value::String(limit),
            serde_json::Value::from,
        );
        map.insert("max_output_tokens".into(), value);
    }
    let config: ClientConfig = serde_json::from_value(serde_json::Value::Object(map))?;
    let client =
        nekos::config::prepare_client(config, runtime.llm_backends())?.build_structured(None)?;
    let result =
        nekos::inference::types::execute_typed::<serde_json::Value>(&client, request).await?;
    let artifact = serde_json::json!({"value":result.value,"usage":result.usage,"metrics":{"duration_ms":result.metrics.duration_ms,"request_attempts":result.metrics.request_attempts,"retry_wait_ms":result.metrics.retry_wait_ms}});
    std::fs::write(args.output, serde_json::to_string_pretty(&artifact)?)?;
    Ok(())
}
