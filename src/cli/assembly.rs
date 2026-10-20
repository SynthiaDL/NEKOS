use super::{
    args::{
        Args, CorrectorBackend, EventDesignerBackend, PlannerBackend, WriterBackend,
        writer_openrouter_provider,
    },
    validation::{require_runtime_setting, validate_planner_thinking},
};
use nekos::inference::backends::claude_code::ClaudeTransport;
use nekos::{
    Result, components::review::client::WriterClient, orchestrator::Orchestrator,
    prompt_config::PromptConfig, storage::Storage,
};
use std::sync::Arc;
pub(super) fn build_writer(
    args: &Args,
    storage: &Storage,
) -> Result<nekos::components::review::client::RoleClient> {
    use nekos::{
        components::review::client::{AuditFormat, RoleClient},
        inference::{Backend, InferenceClient},
    };
    let backend: Arc<dyn Backend> = match args.writer_backend {
        WriterBackend::ClaudeCode => Arc::new(ClaudeTransport::new(
            args.claude_bin.clone(),
            args.writer_model.clone(),
            args.writer_reasoning_effort.clone(),
            args.claude_rotation_input_limit,
        )?),
        WriterBackend::Antigravity => Arc::new(
            nekos::inference::backends::antigravity::AntigravityTransport::new(
                args.antigravity_bin.clone(),
                args.writer_model.clone(),
                args.writer_reasoning_effort.clone(),
            )?,
        ),
        WriterBackend::Gemini => Arc::new(gemini_client(args, &args.writer_model)?),
        WriterBackend::Openrouter => {
            Arc::new(nekos::inference::backends::http::OpenRouterClient::new(
                args.openrouter_api_key.clone(),
                &args.openrouter_api_base,
                args.writer_model.clone(),
                writer_openrouter_provider(args).to_owned(),
                args.writer_reasoning_effort.clone(),
                args.max_attempts,
            )?)
        }
    };
    let writer = RoleClient::new(
        InferenceClient::new(backend, Some(storage.clone())),
        AuditFormat::Review,
    );
    Ok(
        if matches!(args.writer_backend, WriterBackend::Openrouter) {
            writer.with_writer_max_output_tokens(16_384)
        } else {
            writer
        },
    )
}

fn build_corrector(
    args: &Args,
    storage: &Storage,
) -> Result<nekos::components::review::client::RoleClient> {
    use nekos::{
        components::review::client::{AuditFormat, RoleClient},
        inference::{Backend, InferenceClient},
    };
    let backend: Arc<dyn Backend> = match args.corrector_backend {
        CorrectorBackend::ClaudeCode => Arc::new(ClaudeTransport::new(
            args.claude_bin.clone(),
            args.corrector_model.clone(),
            args.corrector_reasoning_effort.clone(),
            args.claude_rotation_input_limit,
        )?),
        CorrectorBackend::Antigravity => Arc::new(
            nekos::inference::backends::antigravity::AntigravityTransport::new(
                args.antigravity_bin.clone(),
                args.corrector_model.clone(),
                args.corrector_reasoning_effort.clone(),
            )?,
        ),
        CorrectorBackend::CodexAppServer => Arc::new(
            nekos::inference::backends::codex_app_server::CodexTransport::new(
                args.codex_bin.clone(),
                args.corrector_model.clone(),
                args.corrector_reasoning_effort.clone(),
            )?,
        ),
        CorrectorBackend::Openai => Arc::new(nekos::inference::backends::http::OpenAiClient::new(
            args.openai_api_key.clone(),
            &args.openai_api_base,
            args.corrector_model.clone(),
            args.max_attempts,
            args.corrector_reasoning_effort.clone(),
        )?),
        CorrectorBackend::Deepseek => Arc::new(
            nekos::inference::backends::http::OpenAiClient::new(
                args.deepseek_api_key.clone(),
                &args.deepseek_api_base,
                args.corrector_model.clone(),
                args.max_attempts,
                args.corrector_reasoning_effort.clone(),
            )?
            .with_deepseek()?,
        ),
    };
    let mut client = InferenceClient::new(backend, Some(storage.clone()));
    if matches!(args.corrector_backend, CorrectorBackend::CodexAppServer) {
        let mut policy = client.runtime().policy().clone();
        policy.cache_read_ratio = Some(args.codex_cache_read_ratio);
        client = client.with_policy(policy)?;
    }
    Ok(RoleClient::new(
        client,
        if matches!(args.corrector_backend, CorrectorBackend::Openai) {
            AuditFormat::Outcome
        } else {
            AuditFormat::Review
        },
    ))
}

struct PlannerClients {
    planner: Option<Arc<dyn nekos::inference::types::StructuredClient>>,
    assessment: Option<Arc<dyn nekos::inference::types::StructuredClient>>,
    persona: Option<Arc<dyn nekos::inference::types::StructuredClient>>,
    background: Option<Arc<dyn nekos::inference::types::StructuredClient>>,
    designer: Option<Arc<dyn nekos::inference::types::StructuredClient>>,
}
impl PlannerClients {
    fn attach<W: WriterClient, C: nekos::components::review::client::CorrectorClient>(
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

pub(super) async fn run_with_writer(
    args: Args,
    storage: Storage,
    planner: Option<Arc<dyn nekos::inference::types::StructuredClient>>,
    prompts: PromptConfig,
    writer: nekos::components::review::client::RoleClient,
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
    let event_designer: Option<Arc<dyn nekos::inference::types::StructuredClient>> =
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
    let corrector = build_corrector(&args, &storage)?;
    let runtime = clients.attach(Orchestrator::new(storage, writer, corrector, prompts)?);
    super::repl::run(&runtime, &args.character_canon, &args.player_character).await
}

pub(super) fn build_planner(
    args: &Args,
) -> Result<Arc<dyn nekos::inference::types::StructuredClient>> {
    build_structured_planner(
        args,
        args.planner_backend,
        &args.planner_model,
        &args.planner_reasoning_effort,
        args.planner_thinking_enabled,
    )
}

pub(super) fn build_structured_planner(
    args: &Args,
    backend: PlannerBackend,
    model: &str,
    effort: &str,
    thinking: Option<bool>,
) -> Result<Arc<dyn nekos::inference::types::StructuredClient>> {
    validate_planner_thinking(backend, thinking)?;
    let client: Arc<dyn nekos::inference::types::StructuredClient> = match backend {
        PlannerBackend::ClaudeCode => Arc::new(ClaudeTransport::new(
            args.claude_bin.clone(),
            model.to_owned(),
            effort.to_owned(),
            args.claude_rotation_input_limit,
        )?),
        PlannerBackend::Antigravity => Arc::new(
            nekos::inference::backends::antigravity::AntigravityTransport::new(
                args.antigravity_bin.clone(),
                model.to_owned(),
                effort.to_owned(),
            )?,
        ),
        PlannerBackend::Gemini => Arc::new(gemini_client(args, model)?),
        PlannerBackend::Openai => Arc::new(nekos::inference::backends::http::OpenAiClient::new(
            args.openai_api_key.clone(),
            &args.openai_api_base,
            model.to_owned(),
            args.max_attempts,
            effort.to_owned(),
        )?),
        PlannerBackend::Openrouter => {
            Arc::new(nekos::inference::backends::http::OpenRouterClient::new(
                args.openrouter_api_key.clone(),
                &args.openrouter_api_base,
                model.to_owned(),
                args.openrouter_provider.clone(),
                effort.to_owned(),
                args.max_attempts,
            )?)
        }
        PlannerBackend::CodexAppServer => Arc::new(
            nekos::inference::backends::codex_app_server::CodexTransport::new(
                args.codex_bin.clone(),
                model.to_owned(),
                effort.to_owned(),
            )?
            .with_cache_read_ratio(args.codex_cache_read_ratio)?,
        ),
    };
    Ok(Arc::new(nekos::inference::types::ConfiguredClient::new(
        client,
        nekos::inference::types::CallOptions {
            thinking_enabled: thinking,
            ..Default::default()
        },
    )))
}

pub(super) fn build_event_designer(
    args: &Args,
) -> Result<Arc<dyn nekos::inference::types::StructuredClient>> {
    Ok(match args.event_designer_backend {
        EventDesignerBackend::ClaudeCode => Arc::new(ClaudeTransport::new(
            args.claude_bin.clone(),
            args.event_designer_model.clone(),
            args.event_designer_reasoning_effort.clone(),
            args.claude_rotation_input_limit,
        )?),
        EventDesignerBackend::Antigravity => Arc::new(
            nekos::inference::backends::antigravity::AntigravityTransport::new(
                args.antigravity_bin.clone(),
                args.event_designer_model.clone(),
                args.event_designer_reasoning_effort.clone(),
            )?,
        ),
        EventDesignerBackend::Gemini => {
            Arc::new(gemini_client(args, &args.event_designer_model)?.with_thinking(true))
        }
    })
}

fn gemini_client(
    args: &Args,
    model: &str,
) -> Result<nekos::inference::backends::http::GeminiClient> {
    nekos::inference::backends::http::GeminiClient::new_with_network(
        args.gemini_api_key.clone(),
        &args.gemini_api_base,
        model,
        args.max_attempts,
        args.gemini_proxy.as_deref(),
        args.gemini_bind_address,
    )
}
