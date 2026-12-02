//! Task semantics are independent of diagnostic names and inference lanes.
use crate::Result;
use crate::components::context::{
    HistoryPolicy, PrefixScope, SnapshotIsolation, StoryContext, TurnContext,
};
use crate::components::error::Error as ComponentError;
use nekos_inference::types::{CallInput, InputPart, StructuredRequest};
use serde::{Deserialize, Serialize};

pub use crate::components::planning::task::PlanningTask;

#[derive(Debug, Clone)]
pub struct PlanningRequest {
    pub task: PlanningTask,
    pub request: StructuredRequest,
    /// Logical committed turns required by the component before rendering. Never recovered from prompt text.
    pub committed_turns: Vec<u64>,
    history: HistoryPolicy,
    prefix_scope: PrefixScope,
}
impl PlanningRequest {
    pub fn new(
        task: PlanningTask,
        request: StructuredRequest,
        committed_turns: Vec<u64>,
        history: HistoryPolicy,
    ) -> Self {
        Self {
            task,
            request,
            committed_turns,
            history,
            prefix_scope: PrefixScope::Private,
        }
    }

    #[must_use]
    pub fn with_prefix_scope(mut self, prefix_scope: PrefixScope) -> Self {
        self.prefix_scope = prefix_scope;
        self
    }

    pub fn history(&self) -> HistoryPolicy {
        self.history
    }

    pub fn prefix_scope(&self) -> &PrefixScope {
        &self.prefix_scope
    }

    pub fn isolation(&self) -> SnapshotIsolation {
        self.task.snapshot_isolation()
    }

    pub fn bind(&mut self, context: &StoryContext, attempt: &str, request_id: &str) -> Result<()> {
        let mut remaining: std::collections::HashSet<_> =
            self.committed_turns.iter().copied().collect();
        let required_turn_ids: Vec<_> = context
            .transcript
            .iter()
            .filter(|entry| remaining.remove(&entry.turn.turn_sequence))
            .map(|entry| entry.turn.id.clone())
            .collect();
        if required_turn_ids.len() != self.committed_turns.len() {
            return Err(ComponentError::InvalidModelOutput(
                "planning history selection must contain unique committed turns from this boundary"
                    .into(),
            )
            .into());
        }
        let required_from_entry_id = required_turn_ids.into_iter().next();
        let input = if self.task == PlanningTask::Background {
            let input = match &self.request.input {
                CallInput::Parts(parts) => CallInput::Parts(parts.clone()),
                CallInput::Text(text) => CallInput::Parts(vec![InputPart::cached(text.clone())]),
            };
            self.request.input = input.clone();
            input
        } else {
            self.request.input.clone()
        };
        let turn = TurnContext::new(context, "", request_id, attempt);
        let logical = turn.snapshot_with_prefix_scope(
            &self.request.name,
            self.history,
            self.prefix_scope.clone(),
            self.task.snapshot_isolation(),
            required_from_entry_id,
            input,
        );
        self.request.logical_context = Some(logical);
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

    #[test]
    fn bind_sets_per_turn_history_prefix_scope_isolation_and_required_from_entry_id() {
        use super::{PlanningRequest, PlanningTask};
        use crate::components::context::{
            CompactionPolicy, ContextKind, HistoryPolicy, PrefixScope, SnapshotIsolation,
            StoryContext, TranscriptTurn,
        };
        use nekos_contracts::persistence::{ArchivedTurn, Session};
        use nekos_inference::types::{CallInput, CallOptions, StructuredRequest};

        let context = StoryContext {
            session: Session {
                id: "s1".into(),
                player_character: "嘉祥".into(),
                scene_id: None,
                fork_origin: None,
                last_turn_id: Some("turn-3".into()),
                context_revision: 4,
            },
            current_time: "2026-10-20T12:00:00Z".into(),
            scene_context: "La Soleil 营业中".into(),
            transcript: (1..=3)
                .map(|turn| TranscriptTurn {
                    turn: ArchivedTurn {
                        id: format!("turn-{turn}"),
                        session_id: "s1".into(),
                        parent_turn_id: (turn > 1).then(|| format!("turn-{}", turn - 1)),
                        request_id: format!("req-{turn}"),
                        turn_sequence: turn,
                        user_input: format!("u{turn}"),
                        end_time: format!("2026-10-20T12:0{turn}:00Z"),
                    },
                    narrative: format!("n{turn}"),
                })
                .collect(),
        };
        let make_req = |name: &str| StructuredRequest {
            logical_context: None,
            name: name.into(),
            instructions: "inst".into(),
            input: "{\"dynamic\":true}".into(),
            schema: json!({}),
            options: CallOptions::default(),
        };

        let mut bg = PlanningRequest::new(
            PlanningTask::Background,
            make_req("background_update"),
            vec![],
            HistoryPolicy::Full,
        )
        .with_prefix_scope(PrefixScope::Shared("background_full".into()));
        bg.bind(&context, "att", "req").unwrap();
        assert!(matches!(
            &bg.request.input,
            CallInput::Parts(parts) if parts.len() == 1 && parts[0].cache_boundary && parts[0].text == "{\"dynamic\":true}"
        ));
        let bg_ctx = bg.request.logical_context.as_ref().unwrap();
        assert_eq!(
            bg_ctx.kind,
            ContextKind::Snapshot {
                isolation: SnapshotIsolation::Strict
            }
        );
        assert_eq!(
            bg_ctx.prefix_scope,
            PrefixScope::Shared("background_full".into())
        );
        assert_eq!(bg_ctx.compaction, CompactionPolicy::Full);
        assert_eq!(bg_ctx.required_from_entry_id, None);
        assert_eq!(bg_ctx.history.len(), 3);

        let mut events = PlanningRequest::new(
            PlanningTask::Events,
            make_req("drama_events"),
            vec![3, 2],
            HistoryPolicy::Compact {
                compaction_limit: 60000,
                retain_turns: 4,
            },
        );
        events.bind(&context, "att", "req").unwrap();
        let ev_ctx = events.request.logical_context.as_ref().unwrap();
        assert_eq!(
            ev_ctx.kind,
            ContextKind::Snapshot {
                isolation: SnapshotIsolation::Linear
            }
        );
        assert_eq!(ev_ctx.prefix_scope, PrefixScope::Private);
        assert_eq!(
            ev_ctx.compaction,
            CompactionPolicy::Compact {
                limit_tokens: 60000,
                retain_turns: 4
            }
        );
        assert_eq!(ev_ctx.required_from_entry_id.as_deref(), Some("turn-2"));
        assert_eq!(
            ev_ctx.authority.as_ref().unwrap().committed_turn_ids,
            vec!["turn-1", "turn-2", "turn-3"]
        );

        let mut review = PlanningRequest::new(
            PlanningTask::ComedyReview,
            make_req("drama_comedy_review"),
            vec![],
            HistoryPolicy::Compact {
                compaction_limit: 60000,
                retain_turns: 8,
            },
        );
        review.bind(&context, "att", "req").unwrap();
        assert_eq!(
            review.request.logical_context.as_ref().unwrap().kind,
            ContextKind::Snapshot {
                isolation: SnapshotIsolation::Strict
            }
        );

        events.committed_turns = vec![99];
        assert!(events.bind(&context, "att", "req").is_err());
        events.committed_turns = vec![2, 2];
        assert!(events.bind(&context, "att", "req").is_err());
    }
}
