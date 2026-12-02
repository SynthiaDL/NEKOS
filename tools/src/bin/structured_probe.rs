//! Opt-in experiment runner: explicit input artifacts, storage-free transports, no gameplay commit.
use clap::{Parser, ValueEnum};
use nekos::Result;
use nekos::config::ClientConfig;
use nekos_inference::types::StructuredRequest;
use std::path::PathBuf;
#[derive(Clone, ValueEnum)]
enum Backend {
    Antigravity,
    Codex,
    Claude,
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
    input: PathBuf,
    #[arg(long)]
    schema: PathBuf,
    #[arg(long)]
    output: PathBuf,
    #[arg(long, value_parser = ["backend", "enabled"])]
    thinking: String,
}
#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let runtime = nekos_tools::runtime_configuration()?;
    nekos_tools::init_logging(&runtime)?;
    let request = StructuredRequest {
        logical_context: None,
        options: nekos_inference::types::CallOptions::default(),
        name: "experiment".into(),
        instructions: std::fs::read_to_string(args.instructions)?,
        input: std::fs::read_to_string(args.input)?.into(),
        schema: serde_json::from_str(&std::fs::read_to_string(args.schema)?)?,
    };
    let backend = match args.backend {
        Backend::Antigravity => "antigravity",
        Backend::Codex => "codex-app-server",
        Backend::Claude => "claude-code",
    };
    let mut map = serde_json::Map::new();
    map.insert("backend".into(), backend.into());
    map.insert("model".into(), args.model.into());
    map.insert("thinking".into(), args.thinking.into());
    map.insert("reasoning_effort".into(), args.effort.into());
    let config: ClientConfig = serde_json::from_value(serde_json::Value::Object(map))?;
    let storage = nekos_storage::Storage::open_in_memory().await?;
    let client = nekos::config::prepare_client(config, runtime.llm_backends())?
        .build_structured(&storage)?;
    let result =
        nekos_inference::types::execute_typed::<serde_json::Value>(&client, request).await?;
    let artifact = serde_json::json!({"value":result.value,"usage":result.usage,"metrics":{"duration_ms":result.metrics.duration_ms,"request_attempts":result.metrics.request_attempts,"retry_wait_ms":result.metrics.retry_wait_ms}});
    std::fs::write(args.output, serde_json::to_string_pretty(&artifact)?)?;
    Ok(())
}
