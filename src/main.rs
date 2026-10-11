mod repl;

use std::{net::IpAddr, path::PathBuf, sync::Arc};

use clap::{Parser, ValueEnum};
use nekos::{
    Result,
    antigravity::AntigravityClient,
    codex_app_server::CodexAppServerClient,
    orchestrator::Orchestrator,
    prompt_config::PromptConfig,
    role_client::{
        GeminiWriterClient, OpenAiCorrectorClient, OpenRouterWriterClient, WriterClient,
    },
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
enum PlannerBackend {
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

#[derive(Debug, Clone, Copy, ValueEnum)]
enum EventDesignerBackend {
    Antigravity,
    Gemini,
}

#[derive(Debug, Parser)]
#[command(version, about)]
struct Args {
    #[arg(
        long,
        env = "NEKOS_PLANNER_BACKEND",
        value_enum,
        default_value = "codex-app-server"
    )]
    planner_backend: PlannerBackend,
    #[arg(long, env = "NEKOS_PLANNER_MODEL", default_value = "gpt-6.1-sol")]
    planner_model: String,
    #[arg(long, env = "NEKOS_PLANNER_REASONING_EFFORT", default_value = "medium")]
    planner_reasoning_effort: String,
    #[arg(long, env = "NEKOS_PLANNER_THINKING_ENABLED", default_value_t = false, action = clap::ArgAction::Set)]
    planner_thinking_enabled: bool,
    #[arg(
        long,
        env = "NEKOS_DRAMA_ASSESSMENT_BACKEND",
        value_enum,
        default_value = "codex-app-server"
    )]
    drama_assessment_backend: PlannerBackend,
    #[arg(
        long,
        env = "NEKOS_DRAMA_ASSESSMENT_MODEL",
        default_value = "gpt-6.1-sol"
    )]
    drama_assessment_model: String,
    #[arg(
        long,
        env = "NEKOS_DRAMA_ASSESSMENT_REASONING_EFFORT",
        default_value = "medium"
    )]
    drama_assessment_reasoning_effort: String,
    #[arg(long, env = "NEKOS_DRAMA_ASSESSMENT_THINKING_ENABLED", default_value_t = false, action = clap::ArgAction::Set)]
    drama_assessment_thinking_enabled: bool,
    #[arg(
        long,
        env = "NEKOS_BACKGROUND_PLANNER_BACKEND",
        value_enum,
        default_value = "codex-app-server"
    )]
    background_planner_backend: PlannerBackend,
    #[arg(
        long,
        env = "NEKOS_BACKGROUND_PLANNER_MODEL",
        default_value = "gpt-6.1-sol"
    )]
    background_planner_model: String,
    #[arg(
        long,
        env = "NEKOS_BACKGROUND_PLANNER_REASONING_EFFORT",
        default_value = "medium"
    )]
    background_planner_reasoning_effort: String,
    #[arg(long, env = "NEKOS_BACKGROUND_PLANNER_THINKING_ENABLED", default_value_t = false, action = clap::ArgAction::Set)]
    background_planner_thinking_enabled: bool,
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
        default_value = "antigravity"
    )]
    writer_backend: WriterBackend,
    #[arg(
        long,
        env = "NEKOS_CORRECTOR_BACKEND",
        value_enum,
        default_value = "codex-app-server"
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
    #[arg(
        long,
        env = "NEKOS_WRITER_MODEL",
        default_value = "gemini-3.8-flash-low"
    )]
    writer_model: String,
    #[arg(
        long,
        env = "NEKOS_EVENT_DESIGNER_BACKEND",
        value_enum,
        default_value = "antigravity"
    )]
    event_designer_backend: EventDesignerBackend,
    #[arg(
        long,
        env = "NEKOS_EVENT_DESIGNER_MODEL",
        default_value = "gemini-3.8-flash-low"
    )]
    event_designer_model: String,
    #[arg(
        long,
        env = "NEKOS_EVENT_DESIGNER_REASONING_EFFORT",
        default_value = "low"
    )]
    event_designer_reasoning_effort: String,
    #[arg(long, env = "NEKOS_WRITER_REASONING_EFFORT", default_value = "low")]
    writer_reasoning_effort: String,
    #[arg(long, env = "NEKOS_CORRECTOR_MODEL", default_value = "gpt-6.1-sol")]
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
    let planner_enabled = prompts.planner.is_some();
    if needs_gemini_key(
        &args,
        planner_enabled,
        prompts.drama_designer.as_ref().is_some_and(|c| c.enabled),
    ) {
        require_runtime_setting("GEMINI_API_KEY", &args.gemini_api_key)?;
    }
    if matches!(args.writer_backend, WriterBackend::Openrouter)
        || (planner_enabled
            && [args.planner_backend, args.background_planner_backend]
                .iter()
                .any(|b| matches!(b, PlannerBackend::Openrouter)))
    {
        require_runtime_setting("OPENROUTER_API_KEY", &args.openrouter_api_key)?;
    }
    if matches!(args.writer_backend, WriterBackend::Openrouter) {
        require_runtime_setting(
            "NEKOS_WRITER_OPENROUTER_PROVIDER or NEKOS_OPENROUTER_PROVIDER",
            writer_openrouter_provider(&args),
        )?;
    }
    if planner_enabled
        && [args.planner_backend, args.background_planner_backend]
            .iter()
            .any(|b| matches!(b, PlannerBackend::Openrouter))
    {
        require_runtime_setting("NEKOS_OPENROUTER_PROVIDER", &args.openrouter_provider)?;
    }
    if matches!(args.corrector_backend, CorrectorBackend::Openai)
        || (planner_enabled
            && [args.planner_backend, args.background_planner_backend]
                .iter()
                .any(|b| matches!(b, PlannerBackend::Openai)))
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
    let planner = if planner_enabled {
        require_runtime_setting("NEKOS_PLANNER_MODEL", &args.planner_model)?;
        Some(build_planner(&args)?)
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
            Box::pin(run_with_writer(args, storage, planner, prompts, writer)).await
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
            Box::pin(run_with_writer(args, storage, planner, prompts, writer)).await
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
            Box::pin(run_with_writer(args, storage, planner, prompts, writer)).await
        }
    }
}

async fn run_with_writer<W: WriterClient>(
    args: Args,
    storage: Storage,
    planner: Option<Arc<dyn nekos::llm::StructuredClient>>,
    prompts: PromptConfig,
    writer: W,
) -> Result<()> {
    let drama_assessment = if prompts.planner.is_some()
        && prompts
            .drama_designer
            .as_ref()
            .is_some_and(|config| config.enabled)
    {
        require_runtime_setting("NEKOS_DRAMA_ASSESSMENT_MODEL", &args.drama_assessment_model)?;
        Some(build_structured_planner(
            &args,
            args.drama_assessment_backend,
            &args.drama_assessment_model,
            &args.drama_assessment_reasoning_effort,
            args.drama_assessment_thinking_enabled,
        )?)
    } else {
        None
    };
    let background_planner = if prompts.planner.is_some() {
        require_runtime_setting(
            "NEKOS_BACKGROUND_PLANNER_MODEL",
            &args.background_planner_model,
        )?;
        Some(build_structured_planner(
            &args,
            args.background_planner_backend,
            &args.background_planner_model,
            &args.background_planner_reasoning_effort,
            args.background_planner_thinking_enabled,
        )?)
    } else {
        None
    };
    let event_designer: Option<Arc<dyn nekos::llm::StructuredClient>> =
        if prompts.drama_designer.as_ref().is_some_and(|c| c.enabled) {
            require_runtime_setting("NEKOS_EVENT_DESIGNER_MODEL", &args.event_designer_model)?;
            Some(build_event_designer(&args)?)
        } else {
            None
        };
    match args.corrector_backend {
        CorrectorBackend::Antigravity => {
            let corrector = AntigravityClient::new(
                storage.clone(),
                args.antigravity_bin.clone(),
                args.corrector_model.clone(),
                args.corrector_reasoning_effort.clone(),
            )?;
            let mut runtime = Orchestrator::new(storage, writer, corrector, prompts);
            if let Some(planner) = planner {
                runtime = runtime.with_planner(planner);
            }
            if let Some(client) = drama_assessment {
                runtime = runtime.with_drama_assessment(client);
            }
            if let Some(client) = background_planner {
                runtime = runtime.with_background_planner(client);
            }
            if let Some(client) = event_designer {
                runtime = runtime.with_event_designer(client);
            }
            repl::run(&runtime, &args.character_canon, &args.player_character).await
        }
        CorrectorBackend::Openai => {
            let corrector = OpenAiCorrectorClient::new(
                args.openai_api_key,
                &args.openai_api_base,
                args.corrector_model,
                args.max_attempts,
                args.corrector_reasoning_effort,
            )?;
            let mut runtime = Orchestrator::new(storage, writer, corrector, prompts);
            if let Some(planner) = planner {
                runtime = runtime.with_planner(planner);
            }
            if let Some(client) = drama_assessment {
                runtime = runtime.with_drama_assessment(client);
            }
            if let Some(client) = background_planner {
                runtime = runtime.with_background_planner(client);
            }
            if let Some(client) = event_designer {
                runtime = runtime.with_event_designer(client);
            }
            repl::run(&runtime, &args.character_canon, &args.player_character).await
        }
        CorrectorBackend::CodexAppServer => {
            let corrector = CodexAppServerClient::new(
                storage.clone(),
                args.codex_bin,
                args.corrector_model,
                args.corrector_reasoning_effort,
            )?;
            let mut runtime = Orchestrator::new(storage, writer, corrector, prompts);
            if let Some(planner) = planner {
                runtime = runtime.with_planner(planner);
            }
            if let Some(client) = drama_assessment {
                runtime = runtime.with_drama_assessment(client);
            }
            if let Some(client) = background_planner {
                runtime = runtime.with_background_planner(client);
            }
            if let Some(client) = event_designer {
                runtime = runtime.with_event_designer(client);
            }
            repl::run(&runtime, &args.character_canon, &args.player_character).await
        }
    }
}

fn build_planner(args: &Args) -> Result<Arc<dyn nekos::llm::StructuredClient>> {
    build_structured_planner(
        args,
        args.planner_backend,
        &args.planner_model,
        &args.planner_reasoning_effort,
        args.planner_thinking_enabled,
    )
}

fn build_structured_planner(
    args: &Args,
    backend: PlannerBackend,
    model: &str,
    effort: &str,
    thinking: bool,
) -> Result<Arc<dyn nekos::llm::StructuredClient>> {
    Ok(match backend {
        PlannerBackend::Antigravity => Arc::new(nekos::antigravity::AntigravityTransport::new(
            args.antigravity_bin.clone(),
            model.to_owned(),
            effort.to_owned(),
        )?),
        PlannerBackend::Gemini => Arc::new(gemini_client(args, model)?.with_thinking(thinking)),
        PlannerBackend::Openai => Arc::new(nekos::model_client::OpenAiClient::new(
            args.openai_api_key.clone(),
            &args.openai_api_base,
            model.to_owned(),
            args.max_attempts,
            effort.to_owned(),
        )?),
        PlannerBackend::Openrouter => Arc::new(nekos::model_client::OpenRouterClient::new(
            args.openrouter_api_key.clone(),
            &args.openrouter_api_base,
            model.to_owned(),
            args.openrouter_provider.clone(),
            effort.to_owned(),
            args.max_attempts,
        )?),
        PlannerBackend::CodexAppServer => Arc::new(nekos::codex_app_server::CodexTransport::new(
            args.codex_bin.clone(),
            model.to_owned(),
            effort.to_owned(),
        )?),
    })
}

fn build_event_designer(args: &Args) -> Result<Arc<dyn nekos::llm::StructuredClient>> {
    Ok(match args.event_designer_backend {
        EventDesignerBackend::Antigravity => {
            Arc::new(nekos::antigravity::AntigravityTransport::new(
                args.antigravity_bin.clone(),
                args.event_designer_model.clone(),
                args.event_designer_reasoning_effort.clone(),
            )?)
        }
        EventDesignerBackend::Gemini => {
            Arc::new(gemini_client(args, &args.event_designer_model)?.with_thinking(true))
        }
    })
}

fn needs_gemini_key(args: &Args, planner_enabled: bool, drama_enabled: bool) -> bool {
    matches!(args.writer_backend, WriterBackend::Gemini)
        || (planner_enabled
            && [args.planner_backend, args.background_planner_backend]
                .iter()
                .any(|b| matches!(b, PlannerBackend::Gemini)))
        || (planner_enabled
            && drama_enabled
            && matches!(args.drama_assessment_backend, PlannerBackend::Gemini))
        || (drama_enabled && matches!(args.event_designer_backend, EventDesignerBackend::Gemini))
}

fn gemini_client(args: &Args, model: &str) -> Result<nekos::model_client::GeminiClient> {
    nekos::model_client::GeminiClient::new_with_network(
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
mod tests {
    use super::*;
    #[test]
    fn planner_defaults_and_backend_choices() {
        let args = Args::try_parse_from(["nekos"]).unwrap();
        assert!(matches!(
            args.planner_backend,
            PlannerBackend::CodexAppServer
        ));
        assert_eq!(args.planner_model, "gpt-6.1-sol");
        assert_eq!(args.planner_reasoning_effort, "medium");
        assert!(matches!(
            args.drama_assessment_backend,
            PlannerBackend::CodexAppServer
        ));
        assert_eq!(args.drama_assessment_model, "gpt-6.1-sol");
        assert_eq!(args.drama_assessment_reasoning_effort, "medium");
        assert!(matches!(
            args.background_planner_backend,
            PlannerBackend::CodexAppServer
        ));
        assert_eq!(args.background_planner_model, "gpt-6.1-sol");
        assert_eq!(args.background_planner_reasoning_effort, "medium");
        assert!(matches!(args.writer_backend, WriterBackend::Antigravity));
        assert!(matches!(
            args.corrector_backend,
            CorrectorBackend::CodexAppServer
        ));
        assert_eq!(args.corrector_model, "gpt-6.1-sol");
        assert_eq!(args.corrector_reasoning_effort, "medium");
        assert!(matches!(
            args.event_designer_backend,
            EventDesignerBackend::Antigravity
        ));
        assert_eq!(args.writer_reasoning_effort, "low");
        assert_eq!(args.event_designer_reasoning_effort, "low");
        assert!(Args::try_parse_from(["nekos", "--director-backend", "gemini"]).is_err());
        assert!(Args::try_parse_from(["nekos", "--planner-backend", "antigravity"]).is_ok());
    }
    #[test]
    fn event_designer_backend_selection_and_credentials_are_independent() {
        let args = Args::try_parse_from(["nekos"]).unwrap();
        assert!(!needs_gemini_key(&args, true, true));
        let client = build_event_designer(&args).unwrap();
        assert_eq!(client.backend_name(), "antigravity");
        assert_eq!(client.model_name(), "gemini-3.8-flash-low");
        let args = Args::try_parse_from([
            "nekos",
            "--event-designer-backend",
            "gemini",
            "--event-designer-model",
            "gemini-3.8-flash",
        ])
        .unwrap();
        assert!(needs_gemini_key(&args, true, true));
        assert!(!needs_gemini_key(&args, true, false));
        assert_eq!(
            build_event_designer(&args).unwrap().backend_name(),
            "gemini"
        );
    }
}
