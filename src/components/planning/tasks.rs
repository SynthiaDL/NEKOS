//! Task semantics are independent of diagnostic names and inference lanes.
use crate::Result;
use crate::components::context::{StoryContext, TurnContext};
use crate::components::error::Error as ComponentError;
use crate::components::planning::config::BackgroundContextConfig;
use nekos_inference::Authority;
use nekos_inference::LogicalContext;
use nekos_inference::types::{CallInput, InputPart, StructuredRequest};
use serde::{Deserialize, Serialize};

pub use crate::components::planning::task::PlanningTask;

#[derive(Debug, Clone)]
pub struct PlanningRequest {
    pub task: PlanningTask,
    pub request: StructuredRequest,
    /// Selected by the component before rendering. Never recovered from prompt text.
    pub committed_turns: Vec<u64>,
    snapshot_binding: Option<BackgroundContextConfig>,
}
impl PlanningRequest {
    pub fn new(task: PlanningTask, request: StructuredRequest, committed_turns: Vec<u64>) -> Self {
        Self {
            task,
            request,
            committed_turns,
            snapshot_binding: None,
        }
    }
    pub(crate) fn with_snapshot_binding(mut self, binding: BackgroundContextConfig) -> Self {
        self.snapshot_binding = Some(binding);
        self
    }
    pub fn bind(&mut self, context: &StoryContext, attempt: &str, request_id: &str) -> Result<()> {
        if let Some(binding) = &self.snapshot_binding {
            let expected = binding.history_window.select(&context.transcript);
            if !self.committed_turns.is_sorted_by(|a, b| a < b)
                || self
                    .committed_turns
                    .iter()
                    .copied()
                    .ne(expected.iter().map(|entry| entry.turn.turn_sequence))
            {
                return Err(ComponentError::InvalidModelOutput(
                    "background history selection differs from this boundary's configured window"
                        .into(),
                )
                .into());
            }
            let input_text = self.request.input.text().into_owned();
            let input = CallInput::Parts(vec![InputPart::cached(input_text)]);
            self.request.input = input.clone();
            let turn = TurnContext::new(context, "", request_id, attempt);
            let logical = match binding.ephemeral_base_scope.as_option() {
                Some(scope) => turn.snapshot_with_base_scope(
                    &self.request.name,
                    binding.history_window,
                    scope,
                    input,
                ),
                None => turn.snapshot(&self.request.name, binding.history_window, input),
            };
            self.request.logical_context = Some(logical);
            return Ok(());
        }
        let selected: std::collections::BTreeSet<_> =
            self.committed_turns.iter().copied().collect();
        if selected.len() != self.committed_turns.len()
            || selected.iter().any(|turn| {
                !context
                    .transcript
                    .iter()
                    .any(|entry| entry.turn.turn_sequence == *turn)
            })
        {
            return Err(ComponentError::InvalidModelOutput(
                "planning history selection must contain unique committed turns from this boundary"
                    .into(),
            )
            .into());
        }
        let authority = Authority {
            session_id: context.session.id.clone(),
            lane: self.request.name.clone(),
            context_revision: context.session.context_revision,
            parent_turn_id: context.session.last_turn_id.clone(),
            attempt_id: Some(attempt.into()),
            request_id: request_id.into(),
            committed_turn_ids: context
                .transcript
                .iter()
                .filter(|t| self.committed_turns.contains(&t.turn.turn_sequence))
                .map(|t| t.turn.id.clone())
                .collect(),
        };
        self.request.logical_context = Some(LogicalContext::json_snapshot(
            &self.request.input,
            Some(authority),
            &[
                "protocol",
                "phase",
                "characters",
                "player_character",
                "scene",
                "drama.catalog",
                "drama.characterization_candidates",
                "drama.relationship_groups",
            ],
            &["committed_turns"],
        )?);
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PersonaResult {
    pub appearances: Vec<crate::components::planning::drama::AppearanceBatch>,
    pub eligibility: Vec<crate::components::planning::drama::Eligibility>,
}
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InteractionResult {
    pub activity_turns: Vec<crate::components::planning::drama::activity::Turn>,
    pub pending_requests: Vec<crate::components::planning::drama::activity::PendingRequest>,
}
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EventsResult {
    pub reviews: Vec<crate::components::planning::drama::Review>,
    pub facts: crate::components::planning::drama::events::FactReview,
}
impl EventsResult {
    pub fn schema(
        pending_gag_id: Option<&str>,
        pending_reactive_beat: bool,
        pending_environment_beat: bool,
        pending_wish_beat: bool,
    ) -> Result<serde_json::Value> {
        let mut schema = serde_json::to_value(schemars::schema_for!(Self))?;
        if let Some(gag_id) = pending_gag_id {
            schema["$defs"]["FactReview"]["properties"]["running_gag"] =
                serde_json::json!({"$ref": "#/$defs/RunningGagReview"});
            schema["$defs"]["RunningGagReview"]["properties"]["id"]["enum"] =
                serde_json::json!([gag_id]);
        } else {
            schema["$defs"]["FactReview"]["properties"]["running_gag"] =
                serde_json::json!({"type": "null"});
        }
        schema["$defs"]["FactReview"]["properties"]["reactive_performed"] = if pending_reactive_beat
        {
            serde_json::json!({"type": "boolean"})
        } else {
            serde_json::json!({"type": "null"})
        };
        schema["$defs"]["FactReview"]["properties"]["environment_performed"] =
            if pending_environment_beat {
                serde_json::json!({"type": "boolean"})
            } else {
                serde_json::json!({"type": "null"})
            };
        schema["$defs"]["FactReview"]["properties"]["wish_performed"] = if pending_wish_beat {
            serde_json::json!({"type": "boolean"})
        } else {
            serde_json::json!({"type": "null"})
        };
        for field in [
            "running_gag",
            "reactive_performed",
            "environment_performed",
            "wish_performed",
        ] {
            ensure_required(&mut schema["$defs"]["FactReview"], field);
        }
        ensure_required(&mut schema["$defs"]["RunningGagReview"], "beat_summary");
        Ok(schema)
    }
}

fn ensure_required(schema: &mut serde_json::Value, field: &str) {
    let required = schema["required"]
        .as_array_mut()
        .expect("object schema has required array");
    let key = serde_json::Value::String(field.to_owned());
    if !required.contains(&key) {
        required.push(key);
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CharacterizationsResult {
    pub characterizations: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RelationshipOpportunity {
    pub group_id: String,
    pub candidates: Vec<String>,
    pub evidence: Vec<RelationshipEvidence>,
}
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RelationshipEvidence {
    pub turn: usize,
}
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RelationshipRealization {
    pub turn: usize,
    pub groups: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RelationshipsResult {
    pub opportunities: Vec<RelationshipOpportunity>,
    pub realizations: Vec<RelationshipRealization>,
}
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InputConstraintsResult {
    pub required_actors: Vec<String>,
    #[serde(deserialize_with = "required_nullable")]
    #[schemars(required, schema_with = "nullable_schema::<String>")]
    pub events_block_new_reason: Option<String>,
    #[serde(deserialize_with = "required_nullable")]
    #[schemars(required, schema_with = "nullable_schema::<String>")]
    pub relationships_block_new_reason: Option<String>,
    pub rejected_hook_ids: Vec<String>,
}
#[derive(Debug, Clone)]
pub enum RecognitionResult {
    Persona(PersonaResult),
    Interaction(InteractionResult),
    Events(EventsResult),
    Relationships(RelationshipsResult),
    Coupling(crate::components::planning::drama::ActivityCoupling),
    ReactiveGate(crate::components::planning::drama::events::ReactiveGateVerdict),
    EnvironmentGate(crate::components::planning::drama::events::EnvironmentGateVerdict),
    WishGate(crate::components::planning::drama::events::WishGateVerdict),
    InputConstraints(InputConstraintsResult),
}
impl RecognitionResult {
    pub fn decode(task: PlanningTask, value: serde_json::Value) -> Result<Self> {
        Ok(match task {
            PlanningTask::Persona => Self::Persona(serde_json::from_value(value)?),
            PlanningTask::Interaction => Self::Interaction(serde_json::from_value(value)?),
            PlanningTask::Events => Self::Events(serde_json::from_value(value)?),
            PlanningTask::Relationships => Self::Relationships(serde_json::from_value(value)?),
            PlanningTask::Coupling => Self::Coupling(serde_json::from_value(value)?),
            PlanningTask::ReactiveGate => Self::ReactiveGate(serde_json::from_value(value)?),
            PlanningTask::EnvironmentGate => Self::EnvironmentGate(serde_json::from_value(value)?),
            PlanningTask::WishGate => Self::WishGate(serde_json::from_value(value)?),
            PlanningTask::InputConstraints => {
                Self::InputConstraints(serde_json::from_value(value)?)
            }
            _ => {
                return Err(ComponentError::InvalidModelOutput(
                    "task is not a recognition component".into(),
                )
                .into());
            }
        })
    }
}

// Presence is mandatory on the model wire, while a missing value is explicit null.
fn nullable_schema<T: schemars::JsonSchema>(
    generator: &mut schemars::SchemaGenerator,
) -> schemars::Schema {
    <Option<T> as schemars::JsonSchema>::json_schema(generator)
}

fn required_nullable<'de, D, T>(deserializer: D) -> std::result::Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

#[cfg(test)]
mod tests {
    use super::{EventsResult, InputConstraintsResult, InteractionResult};
    use serde_json::json;

    #[test]
    fn required_nullable_fields_reject_omission_and_accept_explicit_null() {
        let missing = json!({
            "required_actors": [],
            "rejected_hook_ids": []
        });
        assert!(serde_json::from_value::<InputConstraintsResult>(missing.clone()).is_err());
        let mut with_nulls = missing;
        with_nulls["events_block_new_reason"] = serde_json::Value::Null;
        with_nulls["relationships_block_new_reason"] = serde_json::Value::Null;
        assert!(serde_json::from_value::<InputConstraintsResult>(with_nulls).is_ok());

        let interaction = json!({
            "activity_turns": [], "pending_requests": []
        });
        assert!(serde_json::from_value::<InteractionResult>(interaction.clone()).is_ok());
        let mut legacy_interaction = interaction;
        legacy_interaction["activity_recheck"] = serde_json::Value::Null;
        assert!(serde_json::from_value::<InteractionResult>(legacy_interaction).is_err());
    }

    #[test]
    fn events_schema_requires_nullable_comedy_review_fields() {
        let schema = EventsResult::schema(Some("gag-1"), true, true, true).unwrap();
        let fact_required = schema["$defs"]["FactReview"]["required"]
            .as_array()
            .unwrap();
        assert!(fact_required.contains(&json!("running_gag")));
        assert!(fact_required.contains(&json!("reactive_performed")));
        assert!(fact_required.contains(&json!("environment_performed")));
        assert!(fact_required.contains(&json!("wish_performed")));
        let gag_required = schema["$defs"]["RunningGagReview"]["required"]
            .as_array()
            .unwrap();
        assert!(gag_required.contains(&json!("beat_summary")));
    }
}
