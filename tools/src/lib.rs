//! Explicit artifact adapters for the experiment executables.
use nekos::config::Error as ConfigError;
use nekos::{
    Result,
    components::{planning::output::WorldInputs, review::inputs::render_inputs},
    domain::{
        background::BackgroundUpdate, proposal_feedback::catalog, turns::ContextDraft,
        world::WorldState,
    },
};

/// Use the production projections and rejection filtering at this frozen boundary.
pub fn world_inputs(
    context: &ContextDraft,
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
    render_inputs(Some(&inputs), Some(state), &proposals, records, turn)
}

/// Production function settings are selected explicitly; experiment controls stay in the tool.
pub fn runtime_configuration() -> Result<nekos::config::StartupConfig> {
    let path = std::env::var_os("NEKOS_CONFIG").ok_or_else(|| {
        ConfigError::InvalidConfiguration(
            "NEKOS_CONFIG must name a complete runtime configuration for this replay".into(),
        )
    })?;
    Ok(nekos::config::RuntimeFile::load(std::path::Path::new(
        &path,
    ))?)
}

pub fn init_logging(config: &nekos::config::StartupConfig) -> Result<()> {
    let filter = tracing_subscriber::EnvFilter::try_new(&config.infrastructure.log_filter)
        .map_err(|e| ConfigError::InvalidConfiguration(format!("invalid log_filter: {e}")))?;
    Ok(tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_target(false)
        .try_init()
        .map_err(|e| {
            ConfigError::InvalidConfiguration(format!("logging initialization failed: {e}"))
        })?)
}
