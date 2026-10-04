mod repl;

use std::{net::IpAddr, path::PathBuf, sync::Arc};

use clap::{Parser, ValueEnum};
use nekos::{
    Result,
    antigravity::AntigravityClient,
    codex_app_server::CodexAppServerClient,
    model_client::{
        GeminiWriterClient, OpenAiCorrectorClient, OpenRouterWriterClient, WriterClient,
    },
    orchestrator::Orchestrator,
    prompt_config::PromptConfig,
    storage::Storage,
};
use tracing_subscriber::EnvFilter;

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CorrectorBackend {
    Antigravity,
    Openai,
    CodexAppServer,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum DirectorBackend {
    Antigravity,
    Gemini,
    Openai,
    Openrouter,
    CodexAppServer,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum WriterBackend {
    Antigravity,
    Gemini,
    Openrouter,
}

#[derive(Debug, Parser)]
#[command(version, about)]
struct Args {
    #[arg(
        long,
        env = "NEKOS_ACTIVITY_PLANNER_BACKEND",
        value_enum,
        default_value = "codex-app-server"
    )]
    activity_planner_backend: DirectorBackend,
    #[arg(
        long,
        env = "NEKOS_ACTIVITY_PLANNER_MODEL",
        default_value = "gpt-6-sol"
    )]
    activity_planner_model: String,
    #[arg(
        long,
        env = "NEKOS_ACTIVITY_PLANNER_REASONING_EFFORT",
        default_value = "medium"
    )]
    activity_planner_reasoning_effort: String,
    #[arg(long, env = "NEKOS_ACTIVITY_PLANNER_THINKING_ENABLED", default_value_t = false, action = clap::ArgAction::Set)]
    activity_planner_thinking_enabled: bool,
    #[arg(
        long,
        env = "NEKOS_DIRECTOR_BACKEND",
        value_enum,
        default_value = "openrouter"
    )]
    director_backend: DirectorBackend,
    #[arg(
        long,
        env = "NEKOS_DIRECTOR_MODEL",
        default_value = "deepseek/deepseek-v4.1-flash"
    )]
    director_model: String,
    #[arg(long, env = "NEKOS_DIRECTOR_REASONING_EFFORT", default_value = "none")]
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
        env = "OPENROUTER_API_KEY",
        hide_env_values = true,
        default_value = ""
    )]
    openrouter_api_key: String,
    #[arg(
        long,
        env = "OPENAI_API_KEY",
        hide_env_values = true,
        default_value = ""
    )]
    openai_api_key: String,
    #[arg(
        long,
        env = "NEKOS_WRITER_BACKEND",
        value_enum,
        default_value = "gemini"
    )]
    writer_backend: WriterBackend,
    #[arg(
        long,
        env = "NEKOS_CORRECTOR_BACKEND",
        value_enum,
        default_value = "openai"
    )]
    corrector_backend: CorrectorBackend,
    #[arg(long, env = "NEKOS_CODEX_BIN", default_value = "codex")]
    codex_bin: String,
    #[arg(long, env = "NEKOS_ANTIGRAVITY_BIN", default_value = "agy")]
    antigravity_bin: String,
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
    #[arg(
        long,
        env = "NEKOS_OPENROUTER_API_BASE",
        default_value = "https://openrouter.ai/api/v1"
    )]
    openrouter_api_base: String,
    #[arg(long, env = "NEKOS_OPENROUTER_PROVIDER", default_value = "io-net")]
    openrouter_provider: String,
    #[arg(long, env = "NEKOS_WRITER_OPENROUTER_PROVIDER", default_value = "")]
    writer_openrouter_provider: String,
    #[arg(long, env = "NEKOS_WRITER_MODEL", default_value = "gemini-3.8-flash")]
    writer_model: String,
    #[arg(long, env = "NEKOS_WRITER_REASONING_EFFORT", default_value = "none")]
    writer_reasoning_effort: String,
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
    let activity_enabled = prompts
        .director
        .as_ref()
        .is_some_and(|d| d.activity_catalog.is_some());
    let legacy_director_enabled = prompts.director.is_some() && !activity_enabled;
    if matches!(args.writer_backend, WriterBackend::Gemini)
        || (legacy_director_enabled && matches!(args.director_backend, DirectorBackend::Gemini))
        || (activity_enabled && matches!(args.activity_planner_backend, DirectorBackend::Gemini))
    {
        require_runtime_setting("GEMINI_API_KEY", &args.gemini_api_key)?;
    }
    if matches!(args.writer_backend, WriterBackend::Openrouter)
        || (legacy_director_enabled && matches!(args.director_backend, DirectorBackend::Openrouter))
        || (activity_enabled
            && matches!(args.activity_planner_backend, DirectorBackend::Openrouter))
    {
        require_runtime_setting("OPENROUTER_API_KEY", &args.openrouter_api_key)?;
    }
    if matches!(args.writer_backend, WriterBackend::Openrouter) {
        require_runtime_setting(
            "NEKOS_WRITER_OPENROUTER_PROVIDER or NEKOS_OPENROUTER_PROVIDER",
            writer_openrouter_provider(&args),
        )?;
    }
    if (legacy_director_enabled && matches!(args.director_backend, DirectorBackend::Openrouter))
        || (activity_enabled
            && matches!(args.activity_planner_backend, DirectorBackend::Openrouter))
    {
        require_runtime_setting("NEKOS_OPENROUTER_PROVIDER", &args.openrouter_provider)?;
    }
    if matches!(args.corrector_backend, CorrectorBackend::Openai)
        || (legacy_director_enabled && matches!(args.director_backend, DirectorBackend::Openai))
        || (activity_enabled && matches!(args.activity_planner_backend, DirectorBackend::Openai))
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
    let director = if legacy_director_enabled {
        require_runtime_setting("NEKOS_DIRECTOR_MODEL", &args.director_model)?;
        Some(build_director(&args, &storage)?)
    } else {
        None
    };
    let activity_planner = if activity_enabled {
        require_runtime_setting("NEKOS_ACTIVITY_PLANNER_MODEL", &args.activity_planner_model)?;
        Some(build_activity_planner(&args, &storage)?)
    } else {
        None
    };
    match args.writer_backend {
        WriterBackend::Antigravity => {
            let writer = AntigravityClient::new(
                storage.clone(),
                args.antigravity_bin.clone(),
                args.writer_model.clone(),
                args.writer_reasoning_effort.clone(),
            )?;
            Box::pin(run_with_writer(
                args,
                storage,
                director,
                activity_planner,
                prompts,
                writer,
            ))
            .await
        }
        WriterBackend::Gemini => {
            let writer = GeminiWriterClient::new_with_network(
                args.gemini_api_key.clone(),
                &args.gemini_api_base,
                &args.writer_model,
                args.max_attempts,
                args.gemini_proxy.as_deref(),
                args.gemini_bind_address,
            )?;
            Box::pin(run_with_writer(
                args,
                storage,
                director,
                activity_planner,
                prompts,
                writer,
            ))
            .await
        }
        WriterBackend::Openrouter => {
            let provider = writer_openrouter_provider(&args).to_owned();
            let writer = OpenRouterWriterClient::new(
                args.openrouter_api_key.clone(),
                &args.openrouter_api_base,
                args.writer_model.clone(),
                provider,
                args.writer_reasoning_effort.clone(),
                args.max_attempts,
            )?;
            Box::pin(run_with_writer(
                args,
                storage,
                director,
                activity_planner,
                prompts,
                writer,
            ))
            .await
        }
    }
}

async fn run_with_writer<W: WriterClient>(
    args: Args,
    storage: Storage,
    director: Option<Arc<dyn nekos::sequence::SequenceDirectorClient>>,
    activity_planner: Option<Arc<dyn nekos::activity_planner::ActivityPlannerClient>>,
    prompts: PromptConfig,
    writer: W,
) -> Result<()> {
    match args.corrector_backend {
        CorrectorBackend::Antigravity => {
            let corrector = AntigravityClient::new(
                storage.clone(),
                args.antigravity_bin.clone(),
                args.corrector_model.clone(),
                args.corrector_reasoning_effort.clone(),
            )?;
            let mut runtime = Orchestrator::new(storage, writer, corrector, prompts);
            if let Some(director) = director {
                runtime = runtime.with_director(director);
            }
            if let Some(activity_planner) = activity_planner {
                runtime = runtime.with_activity_planner(activity_planner);
            }
            repl::run(&runtime, &args.character_canon, &args.player_character).await
        }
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
                runtime = runtime.with_director(director);
            }
            if let Some(activity_planner) = activity_planner {
                runtime = runtime.with_activity_planner(activity_planner);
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
                runtime = runtime.with_director(director);
            }
            if let Some(activity_planner) = activity_planner {
                runtime = runtime.with_activity_planner(activity_planner);
            }
            repl::run(&runtime, &args.character_canon, &args.player_character).await
        }
    }
}

fn build_director(
    args: &Args,
    storage: &Storage,
) -> Result<Arc<dyn nekos::sequence::SequenceDirectorClient>> {
    Ok(match args.director_backend {
        DirectorBackend::Antigravity => Arc::new(AntigravityClient::new(
            storage.clone(),
            args.antigravity_bin.clone(),
            args.director_model.clone(),
            args.director_reasoning_effort.clone(),
        )?),
        DirectorBackend::Gemini => Arc::new(nekos::sequence::GeminiDirector {
            client: gemini_client(args, &args.director_model)?,
            thinking_enabled: args.director_thinking_enabled,
        }),
        DirectorBackend::Openai => Arc::new(OpenAiCorrectorClient::new(
            args.openai_api_key.clone(),
            &args.openai_api_base,
            args.director_model.clone(),
            args.max_attempts,
            String::new(),
            args.director_reasoning_effort.clone(),
        )?),
        DirectorBackend::Openrouter => Arc::new(
            OpenAiCorrectorClient::new(
                args.openrouter_api_key.clone(),
                &args.openrouter_api_base,
                args.director_model.clone(),
                args.max_attempts,
                String::new(),
                args.director_reasoning_effort.clone(),
            )?
            .with_openrouter_provider(args.openrouter_provider.clone())?,
        ),
        DirectorBackend::CodexAppServer => Arc::new(CodexAppServerClient::new(
            storage.clone(),
            args.codex_bin.clone(),
            args.director_model.clone(),
            args.director_reasoning_effort.clone(),
            String::new(),
        )?),
    })
}

fn build_activity_planner(
    args: &Args,
    storage: &Storage,
) -> Result<Arc<dyn nekos::activity_planner::ActivityPlannerClient>> {
    Ok(match args.activity_planner_backend {
        DirectorBackend::Antigravity => Arc::new(AntigravityClient::new(
            storage.clone(),
            args.antigravity_bin.clone(),
            args.activity_planner_model.clone(),
            args.activity_planner_reasoning_effort.clone(),
        )?),
        DirectorBackend::Gemini => Arc::new(nekos::sequence::GeminiDirector {
            client: gemini_client(args, &args.activity_planner_model)?,
            thinking_enabled: args.activity_planner_thinking_enabled,
        }),
        DirectorBackend::Openai => Arc::new(OpenAiCorrectorClient::new(
            args.openai_api_key.clone(),
            &args.openai_api_base,
            args.activity_planner_model.clone(),
            args.max_attempts,
            String::new(),
            args.activity_planner_reasoning_effort.clone(),
        )?),
        DirectorBackend::Openrouter => Arc::new(
            OpenAiCorrectorClient::new(
                args.openrouter_api_key.clone(),
                &args.openrouter_api_base,
                args.activity_planner_model.clone(),
                args.max_attempts,
                String::new(),
                args.activity_planner_reasoning_effort.clone(),
            )?
            .with_openrouter_provider(args.openrouter_provider.clone())?,
        ),
        DirectorBackend::CodexAppServer => Arc::new(CodexAppServerClient::new(
            storage.clone(),
            args.codex_bin.clone(),
            args.activity_planner_model.clone(),
            args.activity_planner_reasoning_effort.clone(),
            String::new(),
        )?),
    })
}

fn gemini_client(args: &Args, model: &str) -> Result<GeminiWriterClient> {
    GeminiWriterClient::new_with_network(
        args.gemini_api_key.clone(),
        &args.gemini_api_base,
        model,
        args.max_attempts,
        args.gemini_proxy.as_deref(),
        args.gemini_bind_address,
    )
}

fn writer_openrouter_provider(args: &Args) -> &str {
    if args.writer_openrouter_provider.trim().is_empty() {
        &args.openrouter_provider
    } else {
        &args.writer_openrouter_provider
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

#[cfg(test)]
mod config_tests {
    use super::*;

    #[test]
    fn antigravity_is_available_for_all_roles() {
        let args = Args::try_parse_from([
            "nekos",
            "--writer-backend",
            "antigravity",
            "--corrector-backend",
            "antigravity",
            "--director-backend",
            "antigravity",
            "--activity-planner-backend",
            "antigravity",
            "--antigravity-bin",
            "/tmp/agy",
        ])
        .unwrap();
        assert!(matches!(args.writer_backend, WriterBackend::Antigravity));
        assert!(matches!(
            args.corrector_backend,
            CorrectorBackend::Antigravity
        ));
        assert!(matches!(
            args.director_backend,
            DirectorBackend::Antigravity
        ));
        assert!(matches!(
            args.activity_planner_backend,
            DirectorBackend::Antigravity
        ));
        assert_eq!(args.antigravity_bin, "/tmp/agy");
    }

    #[test]
    fn cli_defaults_to_gemini_writer_and_sol_activity_planner() {
        let args = Args::try_parse_from(["nekos"]).unwrap();
        assert!(matches!(args.writer_backend, WriterBackend::Gemini));
        assert!(matches!(args.director_backend, DirectorBackend::Openrouter));
        assert!(matches!(
            args.activity_planner_backend,
            DirectorBackend::CodexAppServer
        ));
        assert_eq!(args.activity_planner_model, "gpt-6-sol");
        assert!(!args.activity_planner_thinking_enabled);
        assert_eq!(args.writer_model, "gemini-3.8-flash");
        assert_eq!(args.director_model, "deepseek/deepseek-v4.1-flash");
        assert_eq!(args.writer_reasoning_effort, "none");
        assert_eq!(args.director_reasoning_effort, "none");
        assert_eq!(args.openrouter_provider, "io-net");
        assert_eq!(writer_openrouter_provider(&args), "io-net");
    }

    #[test]
    fn cli_accepts_gemini_and_custom_openrouter_settings() {
        let gemini = Args::try_parse_from(["nekos", "--writer-backend", "gemini"]).unwrap();
        assert!(matches!(gemini.writer_backend, WriterBackend::Gemini));
        let custom = Args::try_parse_from([
            "nekos",
            "--openrouter-provider",
            "OtherProvider",
            "--openrouter-api-base",
            "http://localhost:8080/v1",
            "--writer-openrouter-provider",
            "anthropic",
        ])
        .unwrap();
        assert_eq!(custom.openrouter_provider, "OtherProvider");
        assert_eq!(custom.openrouter_api_base, "http://localhost:8080/v1");
        assert_eq!(writer_openrouter_provider(&custom), "anthropic");
    }

    #[test]
    fn required_runtime_settings_reject_empty_values() {
        assert!(require_runtime_setting("OPENROUTER_API_KEY", "").is_err());
        assert!(require_runtime_setting("OPENROUTER_API_KEY", "  ").is_err());
        assert!(require_runtime_setting("OPENROUTER_API_KEY", "secret").is_ok());
    }
}
