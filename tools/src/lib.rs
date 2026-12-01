//! Explicit artifact adapters for the experiment executables.
pub mod claim_ledger;
pub mod db_audit;
pub mod designer;
pub mod evidence;
use nekos::Result;
use nekos::components::context::{StoryContext, TranscriptTurn};
use nekos::components::planning::background::BackgroundUpdate;
use nekos::components::planning::output::WorldInputs;
use nekos::components::planning::proposals::{catalog, review_feedback_view};
use nekos::components::planning::state::PlanningState;
use nekos::components::review::inputs::{
    proposal_feedback_input, render_continuity_timing_input,
    render_world_input as review_world_input,
};
use nekos::components::writing::inputs::{TurnTiming, render_world_input as writer_world_input};
use nekos::config::Error as ConfigError;
use nekos_contracts::persistence::{ArchivedTurn, Session};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct ReplayTurn {
    pub turn: ArchivedTurn,
    pub narrative: String,
}

pub fn story_context(
    session: Session,
    transcript: Vec<ReplayTurn>,
    current_time: String,
    scene_context: String,
) -> StoryContext {
    StoryContext {
        session,
        transcript: transcript
            .into_iter()
            .map(|t| TranscriptTurn {
                turn: t.turn,
                narrative: t.narrative,
            })
            .collect(),
        current_time,
        scene_context,
    }
}

pub struct RenderedWorldInputs {
    pub writer: String,
    pub review: String,
    pub continuity_timing: String,
    pub timing: Option<(String, String)>,
}

impl RenderedWorldInputs {
    pub fn writer_timing(&self) -> Option<TurnTiming<'_>> {
        self.timing
            .as_ref()
            .map(|(previous_time, narrative_start)| TurnTiming {
                previous_time,
                narrative_start,
            })
    }
}

/// Use the production projections and rejection filtering at this frozen boundary.
pub fn world_inputs(
    context: &StoryContext,
    state: &PlanningState,
    background: Option<&BackgroundUpdate>,
) -> Result<RenderedWorldInputs> {
    let background = background.cloned().unwrap_or_else(|| BackgroundUpdate {
        target_time: state
            .through_time
            .clone()
            .unwrap_or_else(|| context.current_time.clone()),
        foreground: state.background.foreground.clone(),
        updates: vec![],
        visible: vec![],
    });
    let mut inputs = WorldInputs::from_background(background);
    if let Some(start) = &state.through_time {
        inputs = inputs.with_timing(&context.current_time, start);
    }
    let turn = context.next_turn_number();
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
        .map(|timing| (timing.previous_time().to_owned(), timing.narrative_start().to_owned()));
    let writer = writer_world_input(inputs.writing_view(Some(state), turn))?;
    let review = review_world_input(Some(&state.review_view(turn, &inputs.background().visible)))?;
    let continuity_timing = render_continuity_timing_input(inputs.timing());
    let feedback = proposal_feedback_input(&review_feedback_view(&proposals, records, Some(state), turn));
    Ok(RenderedWorldInputs {
        writer,
        review: review + &feedback,
        continuity_timing,
        timing,
    })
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
    effort: Option<&str>,
) -> Result<nekos::config::ClientConfig> {
    let settings = config.backend();
    let options = settings.call_options();
    let mut map = serde_json::Map::new();
    map.insert("backend".into(), backend.wire_id().into());
    map.insert("model".into(), model.into());
    map.insert(
        "thinking".into(),
        match options.thinking_enabled {
            None => "backend",
            Some(true) => "enabled",
            Some(false) => "disabled",
        }
        .into(),
    );
    if let Some(effort) = effort {
        map.insert("reasoning_effort".into(), effort.into());
    }
    if let nekos::config::BackendSettings::OpenRouter { provider, .. } = settings
        && backend == nekos::config::BackendKind::OpenRouter
    {
        map.insert("provider".into(), provider.as_str().into());
    }
    match options.max_output_tokens {
        Some(limit) => {
            map.insert("max_output_tokens".into(), limit.into());
        }
        None if matches!(
            backend,
            nekos::config::BackendKind::Gemini
                | nekos::config::BackendKind::OpenAi
                | nekos::config::BackendKind::OpenRouter
                | nekos::config::BackendKind::DeepSeek
        ) =>
        {
            map.insert("max_output_tokens".into(), "unlimited".into());
        }
        None => {}
    }
    Ok(serde_json::from_value(serde_json::Value::Object(map))?)
}

#[cfg(test)]
mod client_override_tests {
    use super::*;
    use nekos::config::{BackendKind, ClientConfig};

    fn http_client(thinking: &str, limit: Option<u32>) -> ClientConfig {
        serde_json::from_value(serde_json::json!({
            "backend": "gemini",
            "model": "fixture",
            "thinking": thinking,
            "max_output_tokens": limit.map_or_else(|| serde_json::json!("unlimited"), serde_json::Value::from),
        }))
        .unwrap()
    }

    #[test]
    fn backend_override_rejects_inherited_options_that_cli_cannot_express() {
        for config in [
            http_client("disabled", None),
            http_client("backend", Some(512)),
        ] {
            assert!(
                reconfigure_client(&config, BackendKind::Antigravity, "fixture", Some("low"))
                    .is_err()
            );
        }
        let source = http_client("backend", None);
        assert!(reconfigure_client(&source, BackendKind::Gemini, "fixture", Some("low")).is_err());
    }

    #[test]
    fn backend_override_preserves_supported_explicit_options() {
        let source = http_client("enabled", Some(512));
        let expected = source.backend().call_options();
        let changed =
            reconfigure_client(&source, BackendKind::OpenAi, "next-model", Some("high")).unwrap();
        let (backend, model) = changed.into_parts();
        assert_eq!(
            serde_json::to_value(backend.call_options()).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
        assert_eq!(backend.reasoning_effort(), Some("high"));
        assert_eq!(model, "next-model");
    }
}

/// Frozen fixtures may interleave lanes of the same session. Keep their explicit
/// owner alive across calls, then drain every process before exiting the probe.
#[derive(Default)]
pub struct ReplaySessions(std::collections::BTreeMap<String, nekos_inference::SessionLanes>);

impl ReplaySessions {
    pub fn bind(
        &mut self,
        client: &nekos_inference::types::ConfiguredClient<nekos_inference::InferenceClient>,
        id: &str,
    ) -> nekos::Result<nekos_inference::types::ConfiguredClient<nekos_inference::InferenceClient>>
    {
        use nekos_inference::types::StructuredClient;
        let session = match self.0.entry(id.to_owned()) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => entry.insert(
                client
                    .runtime()
                    .expect("configured inference client")
                    .open_session(id)?,
            ),
        };
        Ok(client.with_session(session))
    }
    pub async fn close(self) {
        for session in self.0.into_values() {
            session.close().await;
        }
    }
}
