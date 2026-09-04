use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct UserOption {
    pub input: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SimulatorResult {
    pub elapsed_minutes: u32,
    pub narrative: String,
    pub options: Vec<UserOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RenderedOption {
    pub label: String,
    pub input: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RendererResult {
    pub narrative: String,
    pub options: Vec<RenderedOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub player_character: String,
    pub scene_id: Option<String>,
    pub parent_session_id: Option<String>,
    pub parent_session_last_turn_id: Option<String>,
    pub last_turn_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Scene {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArchivedTurn {
    pub id: String,
    pub session_id: String,
    pub parent_turn_id: Option<String>,
    pub request_id: String,
    pub turn_sequence: u64,
    pub user_input: String,
    pub end_time: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NarrativeOutput {
    pub turn_id: String,
    pub narrative: String,
    pub options: Vec<RenderedOption>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptTurn {
    pub turn: ArchivedTurn,
    pub narrative: String,
}

#[derive(Debug, Clone)]
pub struct ContextDraft {
    pub session: Session,
    pub current_time: String,
    pub scene_context: String,
    pub transcript: Vec<TranscriptTurn>,
    pub character_canon: String,
}

#[derive(Debug, Clone)]
pub struct PendingTurn {
    pub turn_id: String,
    pub request_id: String,
    pub session_id: String,
    pub parent_turn_id: Option<String>,
    pub turn_sequence: u64,
    pub user_input: String,
    pub end_time: String,
    pub rendered: RendererResult,
    pub usage: Vec<Usage>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletedTurn {
    pub turn_id: String,
    pub request_id: String,
    pub narrative: String,
    pub options: Vec<RenderedOption>,
    pub end_time: String,
}

impl SimulatorResult {
    pub fn validate(&self) -> crate::Result<()> {
        if self.narrative.trim().is_empty()
            || self
                .options
                .iter()
                .any(|option| option.input.trim().is_empty())
        {
            return Err(crate::Error::InvalidModelOutput(
                "simulator narrative and option inputs must not be empty".into(),
            ));
        }
        Ok(())
    }
}

impl RendererResult {
    pub fn validate_against(&self, simulated: &SimulatorResult) -> crate::Result<()> {
        if self.narrative.trim().is_empty() {
            return Err(crate::Error::InvalidModelOutput(
                "renderer returned an empty narrative".into(),
            ));
        }
        if self.options.len() != simulated.options.len()
            || self
                .options
                .iter()
                .zip(&simulated.options)
                .any(|(rendered, planned)| {
                    rendered.label.trim().is_empty() || rendered.input != planned.input
                })
        {
            return Err(crate::Error::InvalidModelOutput(
                "renderer changed option identity or count".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_simulator_result() -> SimulatorResult {
        SimulatorResult {
            elapsed_minutes: 1,
            narrative: "Mika: Welcome.".into(),
            options: vec![UserOption {
                input: "Mika: Welcome.".into(),
            }],
        }
    }

    #[test]
    fn invariant_simulator_narrative_and_option_inputs_are_nonempty() {
        let mut result = valid_simulator_result();
        result.narrative.clear();
        assert!(result.validate().is_err());

        let mut result = valid_simulator_result();
        result.options[0].input.clear();
        assert!(result.validate().is_err());
    }

    #[test]
    fn invariant_renderer_preserves_option_count_and_input_identity() {
        let simulated = valid_simulator_result();
        let valid = RendererResult {
            narrative: "Mika welcomes the visitor.".into(),
            options: vec![RenderedOption {
                label: "Reply".into(),
                input: "Mika: Welcome.".into(),
            }],
        };
        assert!(valid.validate_against(&simulated).is_ok());

        let mut changed = valid.clone();
        changed.options[0].input = "Mika: Go away.".into();
        assert!(changed.validate_against(&simulated).is_err());

        let mut missing = valid;
        missing.options.clear();
        assert!(missing.validate_against(&simulated).is_err());
    }

    #[test]
    fn invariant_renderer_narrative_and_option_labels_are_nonempty() {
        let simulated = valid_simulator_result();
        let empty_narrative = RendererResult {
            narrative: " ".into(),
            options: vec![RenderedOption {
                label: "Reply".into(),
                input: "Mika: Welcome.".into(),
            }],
        };
        assert!(empty_narrative.validate_against(&simulated).is_err());

        let empty_label = RendererResult {
            narrative: "Mika welcomes the visitor.".into(),
            options: vec![RenderedOption {
                label: String::new(),
                input: "Mika: Welcome.".into(),
            }],
        };
        assert!(empty_label.validate_against(&simulated).is_err());
    }
}
