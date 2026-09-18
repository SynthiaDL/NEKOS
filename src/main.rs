mod repl;

use std::{net::IpAddr, path::PathBuf};

use clap::{Parser, ValueEnum};
use nekos::{
    Result,
    codex_app_server::CodexAppServerClient,
    model_client::{GeminiWriterClient, OpenAiCorrectorClient},
    orchestrator::Orchestrator,
    prompt_config::PromptConfig,
    storage::Storage,
};
use tracing_subscriber::EnvFilter;

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CorrectorBackend {
    Openai,
    CodexAppServer,
}

#[derive(Debug, Parser)]
#[command(version, about)]
struct Args {
    #[arg(long, env = "NEKOS_PROMPT_CONFIG", default_value = "prompts.toml")]
    prompt_config: PathBuf,
    #[arg(long, env = "NEKOS_DATABASE", default_value = ".nekos/nekos.sqlite3")]
    database: PathBuf,
    #[arg(
        long,
        env = "GEMINI_API_KEY",
        hide_env_values = true,
        default_value = ""
    )]
    gemini_api_key: String,
    #[arg(
        long,
        env = "OPENAI_API_KEY",
        hide_env_values = true,
        default_value = ""
    )]
    openai_api_key: String,
    #[arg(
        long,
        env = "NEKOS_CORRECTOR_BACKEND",
        value_enum,
        default_value = "openai"
    )]
    corrector_backend: CorrectorBackend,
    #[arg(long, env = "NEKOS_CODEX_BIN", default_value = "codex")]
    codex_bin: String,
    #[arg(
        long,
        env = "NEKOS_GEMINI_API_BASE",
        default_value = "https://generativelanguage.googleapis.com/v1beta"
    )]
    gemini_api_base: String,
    #[arg(long, env = "NEKOS_GEMINI_PROXY", hide_env_values = true)]
    gemini_proxy: Option<String>,
    #[arg(long, env = "NEKOS_GEMINI_BIND_ADDRESS")]
    gemini_bind_address: Option<IpAddr>,
    #[arg(
        long,
        env = "NEKOS_OPENAI_API_BASE",
        default_value = "https://api.openai.com/v1"
    )]
    openai_api_base: String,
    #[arg(long, env = "NEKOS_WRITER_MODEL", default_value = "")]
    writer_model: String,
    #[arg(long, env = "NEKOS_CORRECTOR_MODEL", default_value = "")]
    corrector_model: String,
    #[arg(
        long,
        env = "NEKOS_CORRECTOR_REASONING_EFFORT",
        default_value = "medium"
    )]
    corrector_reasoning_effort: String,
    #[arg(long, env = "NEKOS_MAX_ATTEMPTS", default_value_t = 3)]
    max_attempts: u32,
    #[arg(long, env = "NEKOS_CHARACTER_CANON", default_value = "")]
    character_canon: String,
    #[arg(long, env = "NEKOS_PLAYER_CHARACTER", default_value = "")]
    player_character: String,
}

#[tokio::main]
async fn main() -> Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("nekos=info")),
        )
        .with_target(false)
        .init();
    let args = Args::parse();
    let prompts = PromptConfig::load(&args.prompt_config)?;
    require_runtime_setting("GEMINI_API_KEY", &args.gemini_api_key)?;
    if matches!(args.corrector_backend, CorrectorBackend::Openai) {
        require_runtime_setting("OPENAI_API_KEY", &args.openai_api_key)?;
    }
    require_runtime_setting("NEKOS_WRITER_MODEL", &args.writer_model)?;
    require_runtime_setting("NEKOS_CORRECTOR_MODEL", &args.corrector_model)?;
    if let Some(parent) = args
        .database
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    let storage = Storage::open(&args.database).await?;
    let writer = GeminiWriterClient::new_with_network(
        args.gemini_api_key,
        &args.gemini_api_base,
        &args.writer_model,
        args.max_attempts,
        args.gemini_proxy.as_deref(),
        args.gemini_bind_address,
    )?;
    match args.corrector_backend {
        CorrectorBackend::Openai => {
            let corrector = OpenAiCorrectorClient::new(
                args.openai_api_key,
                &args.openai_api_base,
                args.corrector_model,
                args.max_attempts,
                prompts.corrector.instructions.clone(),
                args.corrector_reasoning_effort,
            )?
            .with_director_instructions(prompts.director.instructions.clone());
            let runtime = Orchestrator::new(storage, writer, corrector, prompts);
            repl::run(&runtime, &args.character_canon, &args.player_character).await
        }
        CorrectorBackend::CodexAppServer => {
            let corrector = CodexAppServerClient::new(
                storage.clone(),
                args.codex_bin,
                args.corrector_model,
                args.corrector_reasoning_effort,
                prompts.corrector.instructions.clone(),
                prompts.director.instructions.clone(),
            )?;
            let runtime = Orchestrator::new(storage, writer, corrector, prompts);
            repl::run(&runtime, &args.character_canon, &args.player_character).await
        }
    }
}

fn require_runtime_setting(name: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() {
        Err(nekos::Error::InvalidPromptConfig(format!(
            "{name} must be set"
        )))
    } else {
        Ok(())
    }
}
