//! Explicit artifact adapters for the experiment executables.
pub mod claim_ledger;
pub mod designer;
use nekos::Result;
use nekos::components::context::CommittedContext;
use nekos::components::planning::background::BackgroundUpdate;
use nekos::components::planning::output::WorldInputs;
use nekos::components::planning::proposals::catalog;
use nekos::components::planning::world::WorldState;
use nekos::components::review::inputs::proposal_feedback_input;
use nekos::components::review::inputs::render_world_input as review_world_input;
use nekos::components::writing::inputs::render_world_input as writer_world_input;
use nekos::config::Error as ConfigError;

/// Use the production projections and rejection filtering at this frozen boundary.
pub fn world_inputs(
    context: &CommittedContext,
    state: &WorldState,
    background: Option<&BackgroundUpdate>,
) -> Result<(String, String)> {
    let fallback = BackgroundUpdate {
        target_time: state
            .through_time
            .clone()
            .unwrap_or_else(|| context.current_time.clone()),
        foreground: state.background.foreground.clone(),
        updates: vec![],
        visible: vec![],
    };
    let mut inputs = WorldInputs::from_background(background.unwrap_or(&fallback).clone());
    if let Some(start) = &state.through_time {
        inputs = inputs.with_timing(&context.current_time, start);
    }
    let turn = context.transcript.len() + 1;
    let proposals = state
        .drama
        .as_ref()
        .map(|s| catalog(s, turn))
        .unwrap_or_default();
    let records = state
        .drama
        .as_ref()
        .map(|s| s.creative.proposal_rejections.as_slice())
        .unwrap_or_default();
    let timing = inputs
        .timing()
        .map(|timing| (timing.previous_time(), timing.narrative_start()));
    let writer = writer_world_input(inputs.writing_view(Some(state), turn), timing)?;
    let review = review_world_input(Some(&inputs), Some(&state.review_view()))?;
    let feedback = proposal_feedback_input(&proposals, records);
    Ok((writer + &feedback, review + &feedback))
}

/// Production function settings are selected explicitly; experiment controls stay in the tool.
pub fn runtime_configuration() -> Result<nekos::config::StartupConfig> {
    let path = std::env::var_os("NEKOS_CONFIG").ok_or_else(|| {
        ConfigError::InvalidConfiguration(
            "NEKOS_CONFIG must name a complete runtime configuration for this replay".into(),
        )
    })?;
    Ok(nekos::config::RuntimeConfigFile::load(
        std::path::Path::new(&path),
    )?)
}

pub fn init_logging(config: &nekos::config::StartupConfig) -> Result<()> {
    Ok(tracing_subscriber::fmt()
        .with_env_filter(config.logging().filter.clone())
        .with_writer(std::io::stderr)
        .with_target(false)
        .try_init()
        .map_err(|e| {
            ConfigError::InvalidConfiguration(format!("logging initialization failed: {e}"))
        })?)
}

/// Apply explicit probe overrides through the production configuration boundary.
/// Existing thinking and output limits remain subject to the selected backend's constraints.
pub fn reconfigure_client(
    config: &nekos::config::ClientConfig,
    backend: nekos::config::BackendKind,
    model: &str,
    effort: &str,
) -> Result<nekos::config::ClientConfig> {
    let (settings, _) = config.clone().into_parts();
    let options = settings.call_options();
    let provider = match &settings {
        nekos::config::BackendSettings::Openrouter { provider, .. }
            if backend == nekos::config::BackendKind::Openrouter =>
        {
            provider.as_str()
        }
        _ => "",
    };
    Ok(serde_json::from_value(serde_json::json!({
        "backend": backend.name(),
        "model": model,
        "reasoning_effort": effort,
        "thinking": match options.thinking_enabled { None => "backend", Some(true) => "enabled", Some(false) => "disabled" },
        "provider": provider,
        "max_output_tokens": options.max_output_tokens.unwrap_or(0),
    }))?)
}

#[cfg(test)]
mod client_override_tests {
    use super::*;
    use nekos::config::{BackendKind, ClientConfig};

    fn http_client(thinking: &str, limit: u32) -> ClientConfig {
        serde_json::from_value(serde_json::json!({
            "backend": "gemini", "model": "fixture", "reasoning_effort": "none",
            "thinking": thinking, "provider": "", "max_output_tokens": limit,
        }))
        .unwrap()
    }

    #[test]
    fn backend_override_rejects_inherited_options_that_cli_cannot_express() {
        for config in [http_client("disabled", 0), http_client("backend", 512)] {
            assert!(
                reconfigure_client(&config, BackendKind::Antigravity, "fixture", "none").is_err()
            );
        }
    }

    #[test]
    fn backend_override_preserves_supported_explicit_options() {
        let source = http_client("enabled", 512);
        let expected = source.clone().into_parts().0.call_options();
        let changed =
            reconfigure_client(&source, BackendKind::Openai, "next-model", "high").unwrap();
        let (backend, model) = changed.into_parts();
        assert_eq!(
            serde_json::to_value(backend.call_options()).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
        assert_eq!(backend.reasoning_effort(), Some("high"));
        assert_eq!(model, "next-model");
    }
}
