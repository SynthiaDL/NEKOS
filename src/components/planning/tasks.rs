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
enum PreparationScope {
    Independent,
    AfterForeground(Option<String>),
}

#[derive(Debug, Clone)]
pub struct PlanningRequest {
    pub task: PlanningTask,
    pub request: StructuredRequest,
    /// Logical committed turns required by the component before rendering. Never recovered from prompt text.
    pub committed_turns: Vec<u64>,
    history: HistoryPolicy,
    prefix_scope: PrefixScope,
    preparation: PreparationScope,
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
            preparation: PreparationScope::Independent,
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

    // A foreground preparation has a single immutable winner. Events may run in
    // parallel, but its acceptance depends on that winner, including on replay.
    pub(crate) fn bind_recognitions(
        tasks: &mut [Self],
        context: &StoryContext,
        attempt: &str,
        request_id: &str,
        foreground_client: &impl nekos_inference::types::StructuredClient,
    ) -> Result<()> {
        for task in &mut *tasks {
            task.bind(context, attempt, request_id)?;
        }
        if let Some(scene) = tasks.iter().find(|t| t.task == PlanningTask::Foreground)
            && let Some(index) = tasks.iter().position(|t| t.task == PlanningTask::Events)
        {
            let key = scene.request.preparation_key(foreground_client)?;
            tasks[index].preparation = PreparationScope::AfterForeground(key);
        }
        Ok(())
    }

    pub(super) fn preparation_key(
        &self,
        client: &(impl nekos_inference::types::StructuredClient + ?Sized),
    ) -> Result<Option<String>> {
        let Some(key) = self.request.preparation_key(client)? else {
            return Ok(None);
        };
        Ok(match &self.preparation {
            PreparationScope::Independent => Some(key),
            PreparationScope::AfterForeground(Some(scene)) => Some(format!("events:{scene}:{key}")),
            PreparationScope::AfterForeground(None) => None,
        })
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
    /// Keep the events wire schema turn-invariant so single-session prefix caches stay reusable;
    /// `CreativeState::reconcile_with` enforces pending-beat presence and `running_gag.id`
    /// deterministically at the boundary.
    pub fn schema(candidate_count: usize) -> Result<serde_json::Value> {
        let mut schema = serde_json::to_value(schemars::schema_for!(Self))?;
        for field in [
            "running_gag",
            "new_gag",
            "environment_review",
            "wish_performed",
        ] {
            ensure_required(&mut schema["$defs"]["FactReview"], field);
        }
        schema["$defs"]["FactReview"]["properties"]["candidates"]["maxItems"] =
            candidate_count.into();
        schema["$defs"]["Citation"]["properties"]["turn"]["minimum"] = 1.into();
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
#[derive(Debug, Clone)]
pub enum RecognitionResult {
    Persona(PersonaResult),
    Interaction(InteractionResult),
    Events(EventsResult),
    Relationships(RelationshipsResult),
    Coupling(crate::components::planning::drama::ActivityCoupling),
    TurnAssessment(crate::components::planning::drama::events::TurnAssessmentVerdict),
}
impl RecognitionResult {
    pub fn decode(task: PlanningTask, value: serde_json::Value) -> Result<Self> {
        Ok(match task {
            PlanningTask::Persona => Self::Persona(serde_json::from_value(value)?),
            PlanningTask::Interaction => Self::Interaction(serde_json::from_value(value)?),
            PlanningTask::Events => Self::Events(serde_json::from_value(value)?),
            PlanningTask::Relationships => Self::Relationships(serde_json::from_value(value)?),
            PlanningTask::Coupling => Self::Coupling(serde_json::from_value(value)?),
            PlanningTask::TurnAssessment => Self::TurnAssessment(serde_json::from_value(value)?),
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
pub(super) fn nullable_schema<T: schemars::JsonSchema>(
    generator: &mut schemars::SchemaGenerator,
) -> schemars::Schema {
    <Option<T> as schemars::JsonSchema>::json_schema(generator)
}

pub(super) fn required_nullable<'de, D, T>(
    deserializer: D,
) -> std::result::Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

#[cfg(test)]
#[path = "tasks_tests.rs"]
mod tests;
