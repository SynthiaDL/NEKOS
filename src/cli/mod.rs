//! Command-line startup; arguments, configuration checks, client assembly and interaction live in separate modules.
mod args;
mod assembly;
mod repl;
mod validation;
use args::Args;
use assembly::{build_planner, build_writer, run_with_writer};
use clap::{CommandFactory, FromArgMatches};
use nekos::{Result, prompt_config::PromptConfig, storage::Storage};
use tracing_subscriber::EnvFilter;
use validation::{require_runtime_setting, validate_claude_models, validate_runtime_configuration};
pub(crate) async fn run() -> Result<()> {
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
    let writer = build_writer(&args, &storage)?;
    run_with_writer(args, storage, planner, prompts, writer).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::{
        args::{CorrectorBackend, EventDesignerBackend, PlannerBackend, WriterBackend},
        assembly::{build_event_designer, build_structured_planner},
        validation::needs_gemini_key,
    };
    use clap::Parser;
    use nekos::inference::backends::claude_code::ClaudeTransport;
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
