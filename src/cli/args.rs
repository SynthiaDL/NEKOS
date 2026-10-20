use clap::{Parser, ValueEnum};
use std::{net::IpAddr, path::PathBuf};
#[derive(Debug, Clone, Copy, ValueEnum)]
pub(super) enum CorrectorBackend {
    ClaudeCode,
    Antigravity,
    Openai,
    Deepseek,
    CodexAppServer,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(super) enum PlannerBackend {
    ClaudeCode,
    Antigravity,
    Gemini,
    Openai,
    Openrouter,
    CodexAppServer,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(super) enum WriterBackend {
    ClaudeCode,
    Antigravity,
    Gemini,
    Openrouter,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(super) enum EventDesignerBackend {
    ClaudeCode,
    Antigravity,
    Gemini,
}

#[derive(Debug, Parser)]
#[command(version, about)]
pub(super) struct Args {
    #[arg(
        long,
        env = "NEKOS_PLANNER_BACKEND",
        value_enum,
        default_value = "codex-app-server"
    )]
    pub(super) planner_backend: PlannerBackend,
    #[arg(long, env = "NEKOS_PLANNER_MODEL", default_value = "gpt-6.1-sol")]
    pub(super) planner_model: String,
    #[arg(long, env = "NEKOS_PLANNER_REASONING_EFFORT", default_value = "medium")]
    pub(super) planner_reasoning_effort: String,
    #[arg(long, env = "NEKOS_PLANNER_THINKING_ENABLED", action = clap::ArgAction::Set)]
    pub(super) planner_thinking_enabled: Option<bool>,
    #[arg(
        long,
        env = "NEKOS_DRAMA_ASSESSMENT_BACKEND",
        value_enum,
        default_value = "codex-app-server"
    )]
    pub(super) drama_assessment_backend: PlannerBackend,
    #[arg(
        long,
        env = "NEKOS_DRAMA_ASSESSMENT_MODEL",
        default_value = "gpt-6.1-sol"
    )]
    pub(super) drama_assessment_model: String,
    #[arg(
        long,
        env = "NEKOS_DRAMA_ASSESSMENT_REASONING_EFFORT",
        default_value = "medium"
    )]
    pub(super) drama_assessment_reasoning_effort: String,
    #[arg(long, env = "NEKOS_DRAMA_ASSESSMENT_THINKING_ENABLED", action = clap::ArgAction::Set)]
    pub(super) drama_assessment_thinking_enabled: Option<bool>,
    /// Override appearance/eligibility, repetition and characterization recognition; events keep the assessment backend.
    #[arg(
        long,
        env = "NEKOS_PERSONA_BACKEND",
        value_enum,
        requires = "persona_model"
    )]
    pub(super) persona_backend: Option<PlannerBackend>,
    #[arg(long, env = "NEKOS_PERSONA_MODEL", requires = "persona_backend")]
    pub(super) persona_model: Option<String>,
    #[arg(
        long,
        env = "NEKOS_PERSONA_REASONING_EFFORT",
        requires = "persona_backend"
    )]
    pub(super) persona_reasoning_effort: Option<String>,
    #[arg(long, env = "NEKOS_PERSONA_THINKING_ENABLED", requires = "persona_backend", action = clap::ArgAction::Set)]
    pub(super) persona_thinking_enabled: Option<bool>,
    #[arg(
        long,
        env = "NEKOS_BACKGROUND_PLANNER_BACKEND",
        value_enum,
        default_value = "codex-app-server"
    )]
    pub(super) background_planner_backend: PlannerBackend,
    #[arg(
        long,
        env = "NEKOS_BACKGROUND_PLANNER_MODEL",
        default_value = "gpt-6.1-sol"
    )]
    pub(super) background_planner_model: String,
    #[arg(
        long,
        env = "NEKOS_BACKGROUND_PLANNER_REASONING_EFFORT",
        default_value = "medium"
    )]
    pub(super) background_planner_reasoning_effort: String,
    #[arg(long, env = "NEKOS_BACKGROUND_PLANNER_THINKING_ENABLED", action = clap::ArgAction::Set)]
    pub(super) background_planner_thinking_enabled: Option<bool>,
    #[arg(long, env = "NEKOS_PROMPT_CONFIG", default_value = "prompts.toml")]
    pub(super) prompt_config: PathBuf,
    #[arg(long, env = "NEKOS_DATABASE", default_value = ".nekos/nekos.sqlite3")]
    pub(super) database: PathBuf,
    #[arg(
        long,
        env = "GEMINI_API_KEY",
        hide_env_values = true,
        default_value = ""
    )]
    pub(super) gemini_api_key: String,
    #[arg(
        long,
        env = "OPENROUTER_API_KEY",
        hide_env_values = true,
        default_value = ""
    )]
    pub(super) openrouter_api_key: String,
    #[arg(
        long,
        env = "OPENAI_API_KEY",
        hide_env_values = true,
        default_value = ""
    )]
    pub(super) openai_api_key: String,
    #[arg(
        long,
        env = "DEEPSEEK_API_KEY",
        hide_env_values = true,
        default_value = ""
    )]
    pub(super) deepseek_api_key: String,
    #[arg(
        long,
        env = "NEKOS_WRITER_BACKEND",
        value_enum,
        default_value = "antigravity"
    )]
    pub(super) writer_backend: WriterBackend,
    #[arg(
        long,
        env = "NEKOS_CORRECTOR_BACKEND",
        value_enum,
        default_value = "codex-app-server"
    )]
    pub(super) corrector_backend: CorrectorBackend,
    #[arg(long, env = "NEKOS_CODEX_BIN", default_value = "codex")]
    pub(super) codex_bin: String,
    #[arg(long, env = "NEKOS_CODEX_CACHE_READ_RATIO", default_value_t = 0.1)]
    pub(super) codex_cache_read_ratio: f64,
    #[arg(long, env = "NEKOS_ANTIGRAVITY_BIN", default_value = "agy")]
    pub(super) antigravity_bin: String,
    #[arg(long, env = "NEKOS_CLAUDE_BIN", default_value = "claude")]
    pub(super) claude_bin: String,
    #[arg(
        long,
        env = "NEKOS_CLAUDE_ROTATION_INPUT_LIMIT",
        default_value_t = 128_000
    )]
    pub(super) claude_rotation_input_limit: u64,
    #[arg(
        long,
        env = "NEKOS_GEMINI_API_BASE",
        default_value = "https://generativelanguage.googleapis.com/v1beta"
    )]
    pub(super) gemini_api_base: String,
    #[arg(long, env = "NEKOS_GEMINI_PROXY", hide_env_values = true)]
    pub(super) gemini_proxy: Option<String>,
    #[arg(long, env = "NEKOS_GEMINI_BIND_ADDRESS")]
    pub(super) gemini_bind_address: Option<IpAddr>,
    #[arg(
        long,
        env = "NEKOS_OPENAI_API_BASE",
        default_value = "https://api.openai.com/v1"
    )]
    pub(super) openai_api_base: String,
    #[arg(
        long,
        env = "NEKOS_DEEPSEEK_API_BASE",
        default_value = "https://api.deepseek.com"
    )]
    pub(super) deepseek_api_base: String,
    #[arg(
        long,
        env = "NEKOS_OPENROUTER_API_BASE",
        default_value = "https://openrouter.ai/api/v1"
    )]
    pub(super) openrouter_api_base: String,
    #[arg(long, env = "NEKOS_OPENROUTER_PROVIDER", default_value = "io-net")]
    pub(super) openrouter_provider: String,
    #[arg(long, env = "NEKOS_WRITER_OPENROUTER_PROVIDER", default_value = "")]
    pub(super) writer_openrouter_provider: String,
    #[arg(long, env = "NEKOS_WRITER_MODEL", default_value = "gemini-4-argon-low")]
    pub(super) writer_model: String,
    #[arg(
        long,
        env = "NEKOS_EVENT_DESIGNER_BACKEND",
        value_enum,
        default_value = "antigravity"
    )]
    pub(super) event_designer_backend: EventDesignerBackend,
    #[arg(
        long,
        env = "NEKOS_EVENT_DESIGNER_MODEL",
        default_value = "gemini-3.8-flash-low"
    )]
    pub(super) event_designer_model: String,
    #[arg(
        long,
        env = "NEKOS_EVENT_DESIGNER_REASONING_EFFORT",
        default_value = "low"
    )]
    pub(super) event_designer_reasoning_effort: String,
    #[arg(long, env = "NEKOS_WRITER_REASONING_EFFORT", default_value = "low")]
    pub(super) writer_reasoning_effort: String,
    #[arg(long, env = "NEKOS_CORRECTOR_MODEL", default_value = "gpt-6.1-sol")]
    pub(super) corrector_model: String,
    #[arg(
        long,
        env = "NEKOS_CORRECTOR_REASONING_EFFORT",
        default_value = "medium"
    )]
    pub(super) corrector_reasoning_effort: String,
    #[arg(long, env = "NEKOS_MAX_ATTEMPTS", default_value_t = 3)]
    pub(super) max_attempts: u32,
    #[arg(long, env = "NEKOS_CHARACTER_CANON", default_value = "")]
    pub(super) character_canon: String,
    #[arg(long, env = "NEKOS_PLAYER_CHARACTER", default_value = "")]
    pub(super) player_character: String,
}

pub(super) fn writer_openrouter_provider(args: &Args) -> &str {
    if args.writer_openrouter_provider.trim().is_empty() {
        &args.openrouter_provider
    } else {
        &args.writer_openrouter_provider
    }
}
