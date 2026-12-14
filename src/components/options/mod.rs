//! Advisory player options generation, validation, configuration, and boundary persistence.
pub mod config;
pub mod persistence;
pub mod types;

pub use config::{CheckedOptionsConfig, OptionsConfig};
pub use persistence::{
    CheckedStoredOptions, OPTIONS_DOCUMENT_KIND, OPTIONS_DOCUMENT_VERSION, OPTIONS_NAMESPACE,
    StoredOptions, StoredOptionsData, load_options, save_options,
};
pub use types::{CheckedOptionSet, OptionSet, SuggestedOption};

use crate::components::{
    context::{SnapshotIsolation, TurnContext},
    error::Error as ComponentError,
    planning::OptionsWorldView,
    prompt::render_player_character,
};
use nekos_inference::types::{
    CallInput, CallOptions, ModelOutput, SchemaValue, StructuredClient, StructuredRequest,
};
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct GeneratedOptions {
    pub option_set: CheckedOptionSet,
    pub stages: Vec<(String, ModelOutput<Value>)>,
}

#[derive(Debug)]
pub struct GenerateOptionsError {
    pub source: crate::Error,
    pub stages: Vec<(String, ModelOutput<Value>)>,
}

impl std::fmt::Display for GenerateOptionsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.source, f)
    }
}

impl std::error::Error for GenerateOptionsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.source.as_ref())
    }
}

impl GenerateOptionsError {
    pub fn into_error(self) -> crate::Error {
        self.source
    }
}

#[derive(Serialize)]
struct OptionsInput<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    world: Option<&'a OptionsWorldView<'a>>,
    current_time: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    player_hint: Option<&'a str>,
}

fn render_options_instructions(
    template: &str,
    player_character: &str,
    option_count: usize,
) -> String {
    render_player_character(template, player_character)
        .replace("{{OPTION_COUNT}}", &option_count.to_string())
}

#[derive(Serialize)]
struct ProtocolCorrection<'a> {
    error: String,
    rejected_output: &'a Value,
}

fn parse_and_validate_options(
    value: Value,
    schema: &Value,
    option_count: usize,
    player_character: &str,
) -> crate::Result<CheckedOptionSet> {
    let checked = SchemaValue::new(value).check(schema, "options")?;
    let option_set: OptionSet = checked.decode()?;
    Ok(option_set.check(option_count, player_character)?)
}

pub async fn generate_options(
    client: &(impl StructuredClient + ?Sized),
    config: &CheckedOptionsConfig,
    turn: &TurnContext<'_>,
    world: Option<&OptionsWorldView<'_>>,
    player_hint: Option<&str>,
) -> std::result::Result<GeneratedOptions, GenerateOptionsError> {
    let mut stages = Vec::new();
    let fail = |source: crate::Error, stages| Err(GenerateOptionsError { source, stages });

    if !config.enabled {
        return fail(
            ComponentError::InvalidConfiguration("options generation is disabled".into()).into(),
            stages,
        );
    }
    if let Err(error) = turn.context.require_player() {
        return fail(error.into(), stages);
    }

    let player_character = turn.context.session.player_character.trim();
    let player_hint = player_hint.map(str::trim).filter(|s| !s.is_empty());
    let instructions =
        render_options_instructions(&config.instructions, player_character, config.option_count);

    let schema = match serde_json::to_value(schemars::schema_for!(OptionSet)) {
        Ok(schema) => schema,
        Err(error) => return fail(error.into(), stages),
    };

    let base_input = OptionsInput {
        current_time: &turn.context.current_time,
        player_hint,
        world,
    };
    let base_input_value = match serde_json::to_value(&base_input) {
        Ok(value) => value,
        Err(error) => return fail(error.into(), stages),
    };
    let mut input_text = match serde_json::to_string(&base_input_value) {
        Ok(text) => text,
        Err(error) => return fail(error.into(), stages),
    };

    for attempt in 0..=config.protocol_repair_attempts {
        let stage_name = if attempt == 0 {
            "options_generation".to_owned()
        } else {
            format!("options_repair_{attempt}")
        };
        let request = StructuredRequest {
            logical_context: Some(turn.snapshot(
                "options_generation",
                config.history,
                SnapshotIsolation::Linear,
                CallInput::Text(input_text.clone()),
            )),
            name: "options".into(),
            instructions: instructions.clone(),
            input: CallInput::Text(input_text.clone()),
            schema: schema.clone(),
            options: CallOptions::default(),
        };

        let mut raw = match client.complete_native(request).await {
            Ok(output) => output.into_completion(),
            Err(error) => return fail(error.into(), stages),
        };
        raw.input = Some(input_text);
        stages.push((stage_name, raw));

        let recorded_value = stages
            .last()
            .expect("stage was just pushed")
            .1
            .value
            .clone();
        match parse_and_validate_options(
            recorded_value.clone(),
            &schema,
            config.option_count,
            player_character,
        ) {
            Ok(option_set) => {
                return Ok(GeneratedOptions { option_set, stages });
            }
            Err(error) => {
                if attempt == config.protocol_repair_attempts {
                    return fail(error, stages);
                }
                let mut repair_payload = base_input_value.clone();
                repair_payload["protocol_correction"] =
                    match serde_json::to_value(ProtocolCorrection {
                        error: format!("{error:#}"),
                        rejected_output: &recorded_value,
                    }) {
                        Ok(value) => value,
                        Err(ser_err) => return fail(ser_err.into(), stages),
                    };
                input_text = match serde_json::to_string(&repair_payload) {
                    Ok(text) => text,
                    Err(ser_err) => return fail(ser_err.into(), stages),
                };
            }
        }
    }

    unreachable!()
}

#[cfg(test)]
mod tests;
