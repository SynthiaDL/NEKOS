//! Opt-in experiment runner: explicit input artifacts, storage-free transports, no gameplay commit.
use clap::{Parser, ValueEnum};
use nekos::{
    Result,
    inference::{
        backends::http::{GeminiClient, OpenAiClient},
        types::{StructuredClient, StructuredRequest},
    },
};
use std::{path::PathBuf, sync::Arc};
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
    #[arg(long, default_value = "medium")]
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
    #[arg(long, default_value = "io-net")]
    provider: String,
}
fn key(name: &str) -> Result<String> {
    std::env::var(name).map_err(|_| nekos::Error::InvalidPromptConfig(format!("{name} required")))
}
#[tokio::main]
async fn main() -> Result<()> {
    dotenvy::dotenv().ok();
    let args = Args::parse();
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
    let client: Arc<dyn StructuredClient> = match args.backend {
        Backend::Openai => Arc::new(OpenAiClient::new(
            key("OPENAI_API_KEY")?,
            "https://api.openai.com/v1",
            args.model,
            1,
            args.effort,
        )?),
        Backend::Openrouter => Arc::new(nekos::inference::backends::http::OpenRouterClient::new(
            key("OPENROUTER_API_KEY")?,
            "https://openrouter.ai/api/v1",
            args.model,
            args.provider,
            args.effort,
            1,
        )?),
        Backend::Gemini => Arc::new(
            GeminiClient::new_with_network(
                key("GEMINI_API_KEY")?,
                "https://generativelanguage.googleapis.com/v1beta",
                &args.model,
                1,
                None,
                None,
            )?
            .with_thinking(true),
        ),
        Backend::Codex => Arc::new(
            nekos::inference::backends::codex_app_server::CodexTransport::new(
                std::env::var("NEKOS_CODEX_BIN").unwrap_or_else(|_| "codex".into()),
                args.model,
                args.effort,
            )?,
        ),
        Backend::Antigravity => Arc::new(
            nekos::inference::backends::antigravity::AntigravityTransport::new(
                std::env::var("NEKOS_ANTIGRAVITY_BIN").unwrap_or_else(|_| "agy".into()),
                args.model,
                args.effort,
            )?,
        ),
    };
    let result = request.decode::<serde_json::Value>(client.complete(&request).await?)?;
    let artifact = serde_json::json!({"value":result.value,"usage":result.usage,"metrics":{"duration_ms":result.metrics.duration_ms,"request_attempts":result.metrics.request_attempts,"retry_wait_ms":result.metrics.retry_wait_ms}});
    std::fs::write(args.output, serde_json::to_string_pretty(&artifact)?)?;
    Ok(())
}
