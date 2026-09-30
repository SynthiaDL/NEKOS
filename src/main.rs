mod repl;

use std::{net::IpAddr, path::PathBuf, sync::Arc};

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

#[derive(Debug, Clone, Copy, ValueEnum)]
enum DirectorBackend {
    Gemini,
    Openai,
    CodexAppServer,
}

#[derive(Debug, Parser)]
#[command(version, about)]
struct Args {
    #[arg(
        long,
        env = "NEKOS_DIRECTOR_BACKEND",
        value_enum,
        default_value = "openai"
    )]
    director_backend: DirectorBackend,
    #[arg(long, env = "NEKOS_DIRECTOR_MODEL", default_value = "")]
    director_model: String,
    #[arg(
        long,
        env = "NEKOS_DIRECTOR_REASONING_EFFORT",
        default_value = "medium"
    )]
    director_reasoning_effort: String,
    #[arg(long, env = "NEKOS_DIRECTOR_THINKING_ENABLED", default_value_t = true, action = clap::ArgAction::Set)]
    director_thinking_enabled: bool,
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
#[allow(clippy::too_many_lines)]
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
    if matches!(args.corrector_backend, CorrectorBackend::Openai)
        || (prompts.director.is_some() && matches!(args.director_backend, DirectorBackend::Openai))
    {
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
    let director: Option<DirectorClients> = if prompts.director.is_some() {
        require_runtime_setting("NEKOS_DIRECTOR_MODEL", &args.director_model)?;
        Some(match args.director_backend {
            DirectorBackend::Gemini => director_clients(nekos::sequence::GeminiDirector {
                client: GeminiWriterClient::new_with_network(
                    args.gemini_api_key.clone(),
                    &args.gemini_api_base,
                    &args.director_model,
                    args.max_attempts,
                    args.gemini_proxy.as_deref(),
                    args.gemini_bind_address,
                )?,
                thinking_enabled: args.director_thinking_enabled,
            }),
            DirectorBackend::Openai => director_clients(OpenAiCorrectorClient::new(
                args.openai_api_key.clone(),
                &args.openai_api_base,
                args.director_model.clone(),
                args.max_attempts,
                String::new(),
                args.director_reasoning_effort.clone(),
            )?),
            DirectorBackend::CodexAppServer => director_clients(CodexAppServerClient::new(
                storage.clone(),
                args.codex_bin.clone(),
                args.director_model.clone(),
                args.director_reasoning_effort.clone(),
                String::new(),
            )?),
        })
    } else {
        None
    };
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
            )?;
            let mut runtime = Orchestrator::new(storage, writer, corrector, prompts);
            if let Some(director) = director {
                runtime = runtime
                    .with_director(director.0)
                    .with_activity_planner(director.1);
            }
            repl::run(&runtime, &args.character_canon, &args.player_character).await
        }
        CorrectorBackend::CodexAppServer => {
            let corrector = CodexAppServerClient::new(
                storage.clone(),
                args.codex_bin,
                args.corrector_model,
                args.corrector_reasoning_effort,
                prompts.corrector.instructions.clone(),
            )?;
            let mut runtime = Orchestrator::new(storage, writer, corrector, prompts);
            if let Some(director) = director {
                runtime = runtime
                    .with_director(director.0)
                    .with_activity_planner(director.1);
            }
            repl::run(&runtime, &args.character_canon, &args.player_character).await
        }
    }
}

type DirectorClients = (
    Arc<dyn nekos::sequence::SequenceDirectorClient>,
    Arc<dyn nekos::activity_planner::ActivityPlannerClient>,
);

fn director_clients<
    T: nekos::sequence::SequenceDirectorClient
        + nekos::activity_planner::ActivityPlannerClient
        + 'static,
>(
    client: T,
) -> DirectorClients {
    let client = Arc::new(client);
    (client.clone(), client)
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
