use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PlannedDialogue {
    pub speaker: String,
    pub meaning: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct UserOption {
    pub intent: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ResolvedTurn {
    pub dialogue: Vec<PlannedDialogue>,
    #[schemars(required)]
    pub narration: Option<String>,
    pub options: Vec<UserOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SimulatorResult {
    pub events: Vec<String>,
    pub tick_advance: u64,
    pub resolved_turn: ResolvedTurn,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RenderedOption {
    pub label: String,
    pub intent: String,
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
    pub through_turn_id: String,
    pub in_world_tick: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub parent_session_id: Option<String>,
    pub fork_boundary_turn_id: Option<String>,
    pub time_origin: String,
    pub in_world_tick: u64,
    pub head_turn_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TurnRecord {
    pub id: String,
    pub session_id: String,
    pub parent_turn_id: Option<String>,
    pub request_id: String,
    pub turn_sequence: u64,
    pub user_input: String,
    pub in_world_tick: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EventRecord {
    pub turn_id: String,
    pub event_index: u64,
    pub in_world_tick: u64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NarrativeRecord {
    pub turn_id: String,
    pub narrative: String,
    pub options: Vec<RenderedOption>,
}

#[derive(Debug, Clone)]
pub struct ContextDraft {
    pub session: Session,
    pub snapshot: String,
    pub snapshot_through_turn_id: Option<String>,
    pub events: Vec<EventRecord>,
    pub character_canon: String,
}

impl ContextDraft {
    pub fn estimated_tokens(&self) -> usize {
        let chars = self.snapshot.chars().count()
            + self.character_canon.chars().count()
            + self
                .events
                .iter()
                .map(|event| event.text.chars().count())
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
    pub resulting_tick: u64,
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
    pub in_world_tick: u64,
}

impl SimulatorResult {
    pub fn validate(&self) -> crate::Result<()> {
        if self.events.is_empty() || self.events.iter().any(|text| text.trim().is_empty()) {
            return Err(crate::Error::InvalidModelOutput(
                "simulator must return at least one non-empty event".into(),
            ));
        }
        if self.resolved_turn.dialogue.is_empty()
            || self
                .resolved_turn
                .dialogue
                .iter()
                .any(|line| line.speaker.trim().is_empty() || line.meaning.trim().is_empty())
        {
            return Err(crate::Error::InvalidModelOutput(
                "resolved turn must contain at least one complete dialogue plan".into(),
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
                    rendered.label.trim().is_empty() || rendered.intent != planned.intent
                })
        {
            return Err(crate::Error::InvalidModelOutput(
                "renderer changed option identity or count".into(),
            ));
        }
        Ok(())
    }
}
