use super::args::{
    Args, CorrectorBackend, EventDesignerBackend, PlannerBackend, WriterBackend,
    writer_openrouter_provider,
};
use nekos::Result;
pub(super) fn validate_planner_thinking(
    backend: PlannerBackend,
    thinking: Option<bool>,
) -> Result<()> {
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

pub(super) fn validate_runtime_configuration(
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

pub(super) fn needs_gemini_key(args: &Args, planner_enabled: bool, drama_enabled: bool) -> bool {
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

pub(super) fn require_runtime_setting(name: &str, value: &str) -> Result<()> {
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
pub(super) fn validate_claude_models(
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
