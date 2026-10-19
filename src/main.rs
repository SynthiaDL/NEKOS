mod repl;

use std::{net::IpAddr, path::PathBuf, sync::Arc};

use clap::{CommandFactory, FromArgMatches, Parser, ValueEnum};
use nekos::{
    Result,
    antigravity::AntigravityClient,
    claude_code::{ClaudeCodeClient, ClaudeTransport},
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
    ClaudeCode,
    Antigravity,
    Openai,
    Deepseek,
    CodexAppServer,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum PlannerBackend {
    ClaudeCode,
    Antigravity,
    Gemini,
    Openai,
    Openrouter,
    CodexAppServer,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum WriterBackend {
    ClaudeCode,
    Antigravity,
    Gemini,
    Openrouter,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum EventDesignerBackend {
    ClaudeCode,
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
    #[arg(long, env = "NEKOS_PLANNER_THINKING_ENABLED", action = clap::ArgAction::Set)]
    planner_thinking_enabled: Option<bool>,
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
    #[arg(long, env = "NEKOS_DRAMA_ASSESSMENT_THINKING_ENABLED", action = clap::ArgAction::Set)]
    drama_assessment_thinking_enabled: Option<bool>,
    /// Override appearance/eligibility, repetition and characterization recognition; events keep the assessment backend.
    #[arg(
        long,
        env = "NEKOS_PERSONA_BACKEND",
        value_enum,
        requires = "persona_model"
    )]
    persona_backend: Option<PlannerBackend>,
    #[arg(long, env = "NEKOS_PERSONA_MODEL", requires = "persona_backend")]
    persona_model: Option<String>,
    #[arg(
        long,
        env = "NEKOS_PERSONA_REASONING_EFFORT",
        requires = "persona_backend"
    )]
    persona_reasoning_effort: Option<String>,
    #[arg(long, env = "NEKOS_PERSONA_THINKING_ENABLED", requires = "persona_backend", action = clap::ArgAction::Set)]
    persona_thinking_enabled: Option<bool>,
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
    #[arg(long, env = "NEKOS_BACKGROUND_PLANNER_THINKING_ENABLED", action = clap::ArgAction::Set)]
    background_planner_thinking_enabled: Option<bool>,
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
        env = "DEEPSEEK_API_KEY",
        hide_env_values = true,
        default_value = ""
    )]
    deepseek_api_key: String,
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
    #[arg(long, env = "NEKOS_CODEX_CACHE_READ_RATIO", default_value_t = 0.1)]
    codex_cache_read_ratio: f64,
    #[arg(long, env = "NEKOS_ANTIGRAVITY_BIN", default_value = "agy")]
    antigravity_bin: String,
    #[arg(long, env = "NEKOS_CLAUDE_BIN", default_value = "claude")]
    claude_bin: String,
    #[arg(
        long,
        env = "NEKOS_CLAUDE_ROTATION_INPUT_LIMIT",
        default_value_t = 128_000
    )]
    claude_rotation_input_limit: u64,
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
        env = "NEKOS_DEEPSEEK_API_BASE",
        default_value = "https://api.deepseek.com"
    )]
    deepseek_api_base: String,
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
    #[arg(long, env = "NEKOS_WRITER_MODEL", default_value = "gemini-4-argon-low")]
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
    let matches = Args::command().get_matches();
    let args = Args::from_arg_matches(&matches).unwrap_or_else(|e| e.exit());
    let prompts = PromptConfig::load(&args.prompt_config)?;
    let planner_enabled = prompts.planner.is_some();
    validate_claude_models(
        &args,
        &matches,
        planner_enabled,
        prompts.drama_designer.as_ref().is_some_and(|c| c.enabled),
    )?;
    validate_runtime_configuration(
        &args,
        planner_enabled,
        prompts.drama_designer.as_ref().is_some_and(|c| c.enabled),
    )?;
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
        WriterBackend::ClaudeCode => {
            let writer = ClaudeCodeClient::new(
                storage.clone(),
                args.claude_bin.clone(),
                args.writer_model.clone(),
                args.writer_reasoning_effort.clone(),
                args.claude_rotation_input_limit,
            )?;
            Box::pin(run_with_writer(args, storage, planner, prompts, writer)).await
        }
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
            )?
            .with_storage(storage.clone());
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

struct PlannerClients {
    planner: Option<Arc<dyn nekos::llm::StructuredClient>>,
    assessment: Option<Arc<dyn nekos::llm::StructuredClient>>,
    persona: Option<Arc<dyn nekos::llm::StructuredClient>>,
    background: Option<Arc<dyn nekos::llm::StructuredClient>>,
    designer: Option<Arc<dyn nekos::llm::StructuredClient>>,
}
impl PlannerClients {
    fn attach<W: WriterClient, C: nekos::role_client::CorrectorClient>(
        self,
        mut runtime: Orchestrator<W, C>,
    ) -> Orchestrator<W, C> {
        if let Some(client) = self.planner {
            runtime = runtime.with_planner(client);
        }
        if let Some(client) = self.assessment {
            runtime = runtime.with_drama_assessment(client);
        }
        if let Some(client) = self.persona {
            runtime = runtime.with_persona(client);
        }
        if let Some(client) = self.background {
            runtime = runtime.with_background_planner(client);
        }
        if let Some(client) = self.designer {
            runtime = runtime.with_event_designer(client);
        }
        runtime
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
    let persona = if drama_assessment.is_some() {
        args.persona_backend
            .map(|backend| {
                build_structured_planner(
                    &args,
                    backend,
                    args.persona_model
                        .as_deref()
                        .expect("clap requires persona model"),
                    args.persona_reasoning_effort.as_deref().unwrap_or("medium"),
                    args.persona_thinking_enabled,
                )
            })
            .transpose()?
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
    let clients = PlannerClients {
        planner,
        assessment: drama_assessment,
        persona,
        background: background_planner,
        designer: event_designer,
    };
    match args.corrector_backend {
        CorrectorBackend::ClaudeCode => {
            let corrector = ClaudeCodeClient::new(
                storage.clone(),
                args.claude_bin.clone(),
                args.corrector_model.clone(),
                args.corrector_reasoning_effort.clone(),
                args.claude_rotation_input_limit,
            )?;
            let runtime = clients.attach(Orchestrator::new(storage, writer, corrector, prompts));
            repl::run(&runtime, &args.character_canon, &args.player_character).await
        }
        CorrectorBackend::Antigravity => {
            let corrector = AntigravityClient::new(
                storage.clone(),
                args.antigravity_bin.clone(),
                args.corrector_model.clone(),
                args.corrector_reasoning_effort.clone(),
            )?;
            let runtime = clients.attach(Orchestrator::new(storage, writer, corrector, prompts));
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
            let runtime = clients.attach(Orchestrator::new(storage, writer, corrector, prompts));
            repl::run(&runtime, &args.character_canon, &args.player_character).await
        }
        CorrectorBackend::Deepseek => {
            let corrector = OpenAiCorrectorClient::new(
                args.deepseek_api_key,
                &args.deepseek_api_base,
                args.corrector_model,
                args.max_attempts,
                args.corrector_reasoning_effort,
            )?
            .with_deepseek()?;
            let runtime = clients.attach(Orchestrator::new(storage, writer, corrector, prompts));
            repl::run(&runtime, &args.character_canon, &args.player_character).await
        }
        CorrectorBackend::CodexAppServer => {
            let corrector = CodexAppServerClient::new(
                storage.clone(),
                args.codex_bin,
                args.corrector_model,
                args.corrector_reasoning_effort,
            )?
            .with_cache_read_ratio(args.codex_cache_read_ratio)?;
            let runtime = clients.attach(Orchestrator::new(storage, writer, corrector, prompts));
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
    thinking: Option<bool>,
) -> Result<Arc<dyn nekos::llm::StructuredClient>> {
    validate_planner_thinking(backend, thinking)?;
    let client: Arc<dyn nekos::llm::StructuredClient> = match backend {
        PlannerBackend::ClaudeCode => Arc::new(ClaudeTransport::new(
            args.claude_bin.clone(),
            model.to_owned(),
            effort.to_owned(),
            args.claude_rotation_input_limit,
        )?),
        PlannerBackend::Antigravity => Arc::new(nekos::antigravity::AntigravityTransport::new(
            args.antigravity_bin.clone(),
            model.to_owned(),
            effort.to_owned(),
        )?),
        PlannerBackend::Gemini => Arc::new(gemini_client(args, model)?),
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
        PlannerBackend::CodexAppServer => Arc::new(
            nekos::codex_app_server::CodexTransport::new(
                args.codex_bin.clone(),
                model.to_owned(),
                effort.to_owned(),
            )?
            .with_cache_read_ratio(args.codex_cache_read_ratio)?,
        ),
    };
    Ok(Arc::new(nekos::llm::ConfiguredClient::new(
        client,
        nekos::llm::CallOptions {
            thinking_enabled: thinking,
            ..Default::default()
        },
    )))
}

fn build_event_designer(args: &Args) -> Result<Arc<dyn nekos::llm::StructuredClient>> {
    Ok(match args.event_designer_backend {
        EventDesignerBackend::ClaudeCode => Arc::new(ClaudeTransport::new(
            args.claude_bin.clone(),
            args.event_designer_model.clone(),
            args.event_designer_reasoning_effort.clone(),
            args.claude_rotation_input_limit,
        )?),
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

fn validate_planner_thinking(backend: PlannerBackend, thinking: Option<bool>) -> Result<()> {
    if thinking == Some(false)
        && matches!(
            backend,
            PlannerBackend::CodexAppServer
                | PlannerBackend::Antigravity
                | PlannerBackend::ClaudeCode
        )
    {
        return Err(nekos::Error::UnsupportedCallOption {
            backend: match backend {
                PlannerBackend::CodexAppServer => "codex-app-server",
                PlannerBackend::ClaudeCode => "claude-code",
                _ => "antigravity",
            }
            .into(),
            option: "thinking_enabled=false".into(),
        });
    }
    Ok(())
}

fn validate_runtime_configuration(
    args: &Args,
    planner_enabled: bool,
    drama_enabled: bool,
) -> Result<()> {
    require_runtime_setting("NEKOS_WRITER_MODEL", &args.writer_model)?;
    require_runtime_setting("NEKOS_CORRECTOR_MODEL", &args.corrector_model)?;
    let mut planners = Vec::new();
    if planner_enabled {
        planners.push((
            args.planner_backend,
            &args.planner_model,
            args.planner_thinking_enabled,
        ));
        planners.push((
            args.background_planner_backend,
            &args.background_planner_model,
            args.background_planner_thinking_enabled,
        ));
        if drama_enabled {
            planners.push((
                args.drama_assessment_backend,
                &args.drama_assessment_model,
                args.drama_assessment_thinking_enabled,
            ));
            if let Some(backend) = args.persona_backend {
                let model = args.persona_model.as_ref().ok_or_else(|| {
                    nekos::Error::InvalidPromptConfig(
                        "persona backend requires NEKOS_PERSONA_MODEL".into(),
                    )
                })?;
                planners.push((backend, model, args.persona_thinking_enabled));
            }
        }
    }
    for (backend, model, thinking) in &planners {
        require_runtime_setting("planner component model", model)?;
        validate_planner_thinking(*backend, *thinking)?;
    }
    if drama_enabled {
        require_runtime_setting("NEKOS_EVENT_DESIGNER_MODEL", &args.event_designer_model)?;
    }
    if needs_gemini_key(args, planner_enabled, drama_enabled) {
        require_runtime_setting("GEMINI_API_KEY", &args.gemini_api_key)?;
    }
    if matches!(args.corrector_backend, CorrectorBackend::Openai)
        || planners
            .iter()
            .any(|(backend, _, _)| matches!(backend, PlannerBackend::Openai))
    {
        require_runtime_setting("OPENAI_API_KEY", &args.openai_api_key)?;
    }
    if matches!(args.corrector_backend, CorrectorBackend::Deepseek) {
        require_runtime_setting("DEEPSEEK_API_KEY", &args.deepseek_api_key)?;
    }
    let router_planner = planners
        .iter()
        .any(|(backend, _, _)| matches!(backend, PlannerBackend::Openrouter));
    if matches!(args.writer_backend, WriterBackend::Openrouter) || router_planner {
        require_runtime_setting("OPENROUTER_API_KEY", &args.openrouter_api_key)?;
    }
    if router_planner {
        require_runtime_setting("NEKOS_OPENROUTER_PROVIDER", &args.openrouter_provider)?;
    }
    if matches!(args.writer_backend, WriterBackend::Openrouter) {
        require_runtime_setting(
            "NEKOS_WRITER_OPENROUTER_PROVIDER or NEKOS_OPENROUTER_PROVIDER",
            writer_openrouter_provider(args),
        )?;
    }
    Ok(())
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
        || (planner_enabled
            && drama_enabled
            && matches!(args.persona_backend, Some(PlannerBackend::Gemini)))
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

/// Model defaults belong to the existing backends; selecting Claude requires an
/// explicit per-role model from the command line or environment.
fn validate_claude_models(
    args: &Args,
    matches: &clap::ArgMatches,
    planner: bool,
    drama: bool,
) -> Result<()> {
    for (selected, id) in [
        (
            matches!(args.writer_backend, WriterBackend::ClaudeCode),
            "writer_model",
        ),
        (
            matches!(args.corrector_backend, CorrectorBackend::ClaudeCode),
            "corrector_model",
        ),
        (
            planner && matches!(args.planner_backend, PlannerBackend::ClaudeCode),
            "planner_model",
        ),
        (
            planner && matches!(args.background_planner_backend, PlannerBackend::ClaudeCode),
            "background_planner_model",
        ),
        (
            planner && drama && matches!(args.drama_assessment_backend, PlannerBackend::ClaudeCode),
            "drama_assessment_model",
        ),
        (
            drama
                && matches!(
                    args.event_designer_backend,
                    EventDesignerBackend::ClaudeCode
                ),
            "event_designer_model",
        ),
    ] {
        if selected && matches.value_source(id) == Some(clap::parser::ValueSource::DefaultValue) {
            return Err(nekos::Error::InvalidPromptConfig(format!(
                "claude-code requires explicit --{} or NEKOS_{} (for example sonnet)",
                id.replace('_', "-"),
                id.to_uppercase()
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn configuration_args() -> Args {
        let mut args = Args::try_parse_from(["nekos"]).unwrap();
        args.writer_backend = WriterBackend::Antigravity;
        args.corrector_backend = CorrectorBackend::CodexAppServer;
        args.planner_backend = PlannerBackend::CodexAppServer;
        args.background_planner_backend = PlannerBackend::CodexAppServer;
        args.drama_assessment_backend = PlannerBackend::CodexAppServer;
        args.event_designer_backend = EventDesignerBackend::Antigravity;
        args.planner_thinking_enabled = None;
        args.background_planner_thinking_enabled = None;
        args.drama_assessment_thinking_enabled = None;
        args.openai_api_key.clear();
        args.deepseek_api_key.clear();
        args.openrouter_api_key.clear();
        args.gemini_api_key.clear();
        args.openrouter_provider.clear();
        args
    }

    #[test]
    fn claude_configuration_requires_explicit_role_models_and_keeps_defaults() {
        for (role, backend_arg, model_arg) in [
            ("writer", "--writer-backend", "--writer-model"),
            ("corrector", "--corrector-backend", "--corrector-model"),
            ("planner", "--planner-backend", "--planner-model"),
            (
                "assessment",
                "--drama-assessment-backend",
                "--drama-assessment-model",
            ),
            (
                "background",
                "--background-planner-backend",
                "--background-planner-model",
            ),
            (
                "designer",
                "--event-designer-backend",
                "--event-designer-model",
            ),
        ] {
            let matches = Args::command()
                .try_get_matches_from(["nekos", backend_arg, "claude-code"])
                .unwrap();
            let args = Args::from_arg_matches(&matches).unwrap();
            assert!(
                validate_claude_models(&args, &matches, true, true).is_err(),
                "{role}"
            );
            let matches = Args::command()
                .try_get_matches_from(["nekos", backend_arg, "claude-code", model_arg, "sonnet"])
                .unwrap();
            let args = Args::from_arg_matches(&matches).unwrap();
            validate_claude_models(&args, &matches, true, true).unwrap();
        }
        let args = configuration_args();
        assert_eq!(args.claude_bin, "claude");
        assert_eq!(args.claude_rotation_input_limit, 128_000);
        assert!(
            build_structured_planner(&args, PlannerBackend::ClaudeCode, "sonnet", "low", None)
                .is_ok()
        );
        assert!(
            build_structured_planner(
                &args,
                PlannerBackend::ClaudeCode,
                "sonnet",
                "low",
                Some(false)
            )
            .is_err()
        );
        assert!(
            ClaudeTransport::new("claude".into(), "gpt-6.1-sol".into(), "low".into(), 128_000)
                .is_err()
        );
        assert!(
            ClaudeTransport::new("claude".into(), "sonnet".into(), "none".into(), 128_000).is_err()
        );
        assert!(ClaudeTransport::new("claude".into(), "sonnet".into(), "low".into(), 0).is_err());
    }

    #[test]
    fn independent_assessment_credentials_are_validated_before_startup() {
        let mut args = configuration_args();
        validate_runtime_configuration(&args, true, true).unwrap();
        args.drama_assessment_backend = PlannerBackend::Openai;
        assert!(
            validate_runtime_configuration(&args, true, true)
                .unwrap_err()
                .to_string()
                .contains("OPENAI_API_KEY")
        );
        validate_runtime_configuration(&args, true, false).unwrap();
        args.openai_api_key = "key".into();
        validate_runtime_configuration(&args, true, true).unwrap();
        args.drama_assessment_backend = PlannerBackend::Openrouter;
        assert!(
            validate_runtime_configuration(&args, true, true)
                .unwrap_err()
                .to_string()
                .contains("OPENROUTER_API_KEY")
        );
        args.openrouter_api_key = "key".into();
        assert!(
            validate_runtime_configuration(&args, true, true)
                .unwrap_err()
                .to_string()
                .contains("NEKOS_OPENROUTER_PROVIDER")
        );
        args.openrouter_provider = "provider".into();
        validate_runtime_configuration(&args, true, true).unwrap();
        args.drama_assessment_backend = PlannerBackend::Gemini;
        assert!(
            validate_runtime_configuration(&args, true, true)
                .unwrap_err()
                .to_string()
                .contains("GEMINI_API_KEY")
        );
        args.gemini_api_key = "key".into();
        validate_runtime_configuration(&args, true, true).unwrap();
    }

    #[test]
    fn planner_thinking_distinguishes_defaults_from_explicit_disabling() {
        let args = configuration_args();
        for backend in [
            PlannerBackend::Gemini,
            PlannerBackend::Openai,
            PlannerBackend::Openrouter,
            PlannerBackend::CodexAppServer,
            PlannerBackend::Antigravity,
        ] {
            for thinking in [None, Some(true), Some(false)] {
                let client = build_structured_planner(&args, backend, "model", "medium", thinking);
                let unsupported = thinking == Some(false)
                    && matches!(
                        backend,
                        PlannerBackend::CodexAppServer | PlannerBackend::Antigravity
                    );
                assert_eq!(client.is_err(), unsupported);
                if unsupported {
                    assert!(matches!(
                        client.err().unwrap(),
                        nekos::Error::UnsupportedCallOption { .. }
                    ));
                }
            }
        }
        let parsed = Args::try_parse_from([
            "nekos",
            "--planner-thinking-enabled",
            "false",
            "--background-planner-thinking-enabled",
            "true",
        ])
        .unwrap();
        assert_eq!(parsed.planner_thinking_enabled, Some(false));
        assert_eq!(parsed.background_planner_thinking_enabled, Some(true));
        let mut args = configuration_args();
        args.drama_assessment_thinking_enabled = Some(false);
        assert!(validate_runtime_configuration(&args, true, true).is_err());
        validate_runtime_configuration(&args, true, false).unwrap();
    }

    #[test]
    fn persona_override_requires_explicit_pair_and_validates_its_backend() {
        assert!(Args::try_parse_from(["nekos", "--persona-backend", "claude-code"]).is_err());
        assert!(Args::try_parse_from(["nekos", "--persona-model", "claude-opus-5-5"]).is_err());
        let mut args = configuration_args();
        assert!(args.persona_backend.is_none());
        args.persona_backend = Some(PlannerBackend::ClaudeCode);
        args.persona_model = Some("claude-opus-5-5".into());
        validate_runtime_configuration(&args, true, true).unwrap();
        args.persona_thinking_enabled = Some(false);
        assert!(matches!(
            validate_runtime_configuration(&args, true, true),
            Err(nekos::Error::UnsupportedCallOption { .. })
        ));
        args.persona_thinking_enabled = None;
        args.persona_backend = Some(PlannerBackend::Gemini);
        assert!(needs_gemini_key(&args, true, true));
        assert!(validate_runtime_configuration(&args, true, true).is_err());
    }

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
        assert_eq!(args.writer_model, "gemini-4-argon-low");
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
