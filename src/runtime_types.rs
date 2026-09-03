use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum PresentationBeat {
    Narration { meaning: String },
    Action { actor: String, meaning: String },
    Dialogue { speaker: String, meaning: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct UserOption {
    pub input: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ResolvedTurn {
    pub beats: Vec<PresentationBeat>,
    pub options: Vec<UserOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum TimelineEntry {
    Time { value: String },
    Event { text: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SimulatorResult {
    pub timeline: Vec<TimelineEntry>,
    pub resolved_turn: ResolvedTurn,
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

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CompactionResult {
    pub state: String,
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
    pub parent_session_id: Option<String>,
    pub parent_session_last_turn_id: Option<String>,
    pub last_turn_id: Option<String>,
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
pub struct CanonicalTimelineEntry {
    pub turn_id: String,
    pub entry_index: u64,
    pub entry: TimelineEntry,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CanonicalEvent {
    pub turn_id: String,
    pub entry_index: u64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NarrativeOutput {
    pub turn_id: String,
    pub narrative: String,
    pub options: Vec<RenderedOption>,
}

#[derive(Debug, Clone)]
pub struct ContextDraft {
    pub session: Session,
    pub current_time: String,
    pub compacted_state: String,
    pub compacted_through_turn_id: Option<String>,
    pub compacted_state_time: String,
    pub timeline: Vec<CanonicalTimelineEntry>,
    pub character_canon: String,
}

impl ContextDraft {
    pub fn estimated_tokens(&self) -> usize {
        let chars = self.compacted_state.chars().count()
            + self.character_canon.chars().count()
            + self
                .timeline
                .iter()
                .map(|entry| match &entry.entry {
                    TimelineEntry::Time { value } => value.chars().count(),
                    TimelineEntry::Event { text } => text.chars().count(),
                })
                .sum::<usize>();
        chars.div_ceil(3).max(1)
    }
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
    pub simulator: SimulatorResult,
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
        if self.timeline.iter().any(|entry| match entry {
            TimelineEntry::Time { value } => value.trim().is_empty(),
            TimelineEntry::Event { text } => text.trim().is_empty(),
        }) {
            return Err(crate::Error::InvalidModelOutput(
                "simulator timeline entries must not contain empty values".into(),
            ));
        }
        let mut has_dialogue = false;
        let invalid_beat = self.resolved_turn.beats.iter().any(|beat| match beat {
            PresentationBeat::Narration { meaning } => meaning.trim().is_empty(),
            PresentationBeat::Action { actor, meaning } => {
                actor.trim().is_empty() || meaning.trim().is_empty()
            }
            PresentationBeat::Dialogue { speaker, meaning } => {
                has_dialogue = true;
                speaker.trim().is_empty() || meaning.trim().is_empty()
            }
        });
        if !has_dialogue || invalid_beat {
            return Err(crate::Error::InvalidModelOutput(
                "resolved turn must contain ordered, complete presentation beats including at least one dialogue"
                    .into(),
            ));
        }
        Ok(())
    }
}

impl RendererResult {
    pub fn validate_against(&self, resolved: &ResolvedTurn) -> crate::Result<()> {
        if self.narrative.trim().is_empty() {
            return Err(crate::Error::InvalidModelOutput(
                "renderer returned an empty narrative".into(),
            ));
        }
        if self.options.len() != resolved.options.len()
            || self
                .options
                .iter()
                .zip(&resolved.options)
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
            timeline: vec![TimelineEntry::Event {
                text: "The door opens.".into(),
            }],
            resolved_turn: ResolvedTurn {
                beats: vec![PresentationBeat::Dialogue {
                    speaker: "Mika".into(),
                    meaning: "Mika greets the visitor.".into(),
                }],
                options: vec![UserOption {
                    input: "Mika: Welcome.".into(),
                }],
            },
        }
    }

    #[test]
    fn invariant_simulator_timeline_and_presentation_fields_are_nonempty() {
        let mut result = valid_simulator_result();
        result.timeline[0] = TimelineEntry::Event { text: " ".into() };
        assert!(result.validate().is_err());

        let mut result = valid_simulator_result();
        result.resolved_turn.beats[0] = PresentationBeat::Action {
            actor: String::new(),
            meaning: "Moves.".into(),
        };
        assert!(result.validate().is_err());
    }

    #[test]
    fn invariant_resolved_turn_contains_at_least_one_dialogue_beat() {
        let mut result = valid_simulator_result();
        result.resolved_turn.beats = vec![PresentationBeat::Narration {
            meaning: "The room is quiet.".into(),
        }];
        assert!(result.validate().is_err());
    }

    #[test]
    fn invariant_renderer_preserves_option_count_and_input_identity() {
        let simulated = valid_simulator_result();
        let resolved = &simulated.resolved_turn;
        let valid = RendererResult {
            narrative: "Mika welcomes the visitor.".into(),
            options: vec![RenderedOption {
                label: "Reply".into(),
                input: "Mika: Welcome.".into(),
            }],
        };
        assert!(valid.validate_against(resolved).is_ok());

        let mut changed = valid.clone();
        changed.options[0].input = "Mika: Go away.".into();
        assert!(changed.validate_against(resolved).is_err());

        let mut missing = valid;
        missing.options.clear();
        assert!(missing.validate_against(resolved).is_err());
    }

    #[test]
    fn invariant_renderer_narrative_and_option_labels_are_nonempty() {
        let simulated = valid_simulator_result();
        let resolved = &simulated.resolved_turn;
        let empty_narrative = RendererResult {
            narrative: " ".into(),
            options: vec![RenderedOption {
                label: "Reply".into(),
                input: "Mika: Welcome.".into(),
            }],
        };
        assert!(empty_narrative.validate_against(resolved).is_err());

        let empty_label = RendererResult {
            narrative: "Mika welcomes the visitor.".into(),
            options: vec![RenderedOption {
                label: String::new(),
                input: "Mika: Welcome.".into(),
            }],
        };
        assert!(empty_label.validate_against(resolved).is_err());
    }
}
