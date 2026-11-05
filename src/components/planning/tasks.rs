//! Task semantics are independent of diagnostic names and inference lanes.
use crate::Result;
use crate::components::context::StoryContext;
use crate::components::error::Error as ComponentError;
use crate::inference::Authority;
use crate::inference::LogicalContext;
use crate::inference::types::StructuredRequest;
use serde::{Deserialize, Serialize};

pub use crate::components::planning::task::PlanningTask;
impl PlanningTask {
    pub fn label(self) -> &'static str {
        match self {
            Self::Background => "background_update",
            Self::Persona => "drama_persona",
            Self::Interaction => "drama_interaction",
            Self::Events => "drama_events",
            Self::Metrics => "drama_metrics",
            Self::Characterizations => "drama_characterizations",
            Self::Relationships => "relationship_characterizations",
            Self::Coupling => "activity_coupling",
            Self::Setups => "drama_setups",
            Self::Opening => "drama_opening",
            Self::Payoff => "drama_payoff",
            Self::OpeningReview => "drama_opening_review",
            Self::OpeningRevision => "drama_opening_revision",
        }
    }
}
#[derive(Debug, Clone)]
pub struct PlanningRequest {
    pub task: PlanningTask,
    pub request: StructuredRequest,
    /// Selected by the component before rendering. Never recovered from prompt text.
    pub committed_turns: Vec<u64>,
}
impl PlanningRequest {
    pub fn bind(&mut self, context: &StoryContext, attempt: &str, request_id: &str) -> Result<()> {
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
    #[schemars(required, schema_with = "nullable_recheck_schema")]
    #[serde(deserialize_with = "required_nullable_recheck")]
    pub activity_recheck: Option<crate::components::planning::drama::activity::ActivityRecheck>,
    pub activity_turns: Vec<crate::components::planning::drama::activity::Turn>,
    pub required_actors: Vec<crate::components::planning::drama::activity::RequiredActor>,
    pub pending_requests: Vec<crate::components::planning::drama::activity::PendingRequest>,
}
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EventsResult {
    pub reviews: Vec<crate::components::planning::drama::Review>,
    pub facts: crate::components::planning::drama::events::FactReview,
    #[schemars(required, schema_with = "nullable_reason_schema")]
    pub block_new_reason: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MetricsResult {
    pub metrics: crate::components::planning::drama::Metrics,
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
    #[serde(deserialize_with = "required_nullable_reason")]
    #[schemars(required, schema_with = "nullable_reason_schema")]
    pub block_new_reason: Option<String>,
}
#[derive(Debug, Clone)]
pub enum RecognitionResult {
    Persona(PersonaResult),
    Interaction(InteractionResult),
    Events(EventsResult),
    Metrics(MetricsResult),
    Relationships(RelationshipsResult),
    Coupling(crate::components::planning::drama::ActivityCoupling),
}
impl RecognitionResult {
    pub fn decode(task: PlanningTask, value: serde_json::Value) -> Result<Self> {
        Ok(match task {
            PlanningTask::Persona => Self::Persona(serde_json::from_value(value)?),
            PlanningTask::Interaction => Self::Interaction(serde_json::from_value(value)?),
            PlanningTask::Events => Self::Events(serde_json::from_value(value)?),
            PlanningTask::Metrics => Self::Metrics(serde_json::from_value(value)?),
            PlanningTask::Relationships => Self::Relationships(serde_json::from_value(value)?),
            PlanningTask::Coupling => Self::Coupling(serde_json::from_value(value)?),
            _ => {
                return Err(ComponentError::InvalidModelOutput(
                    "task is not a recognition component".into(),
                )
                .into());
            }
        })
    }
}

// Presence is mandatory on the model wire, while a missing prohibition is explicit null.
fn nullable_reason_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
    <Option<String> as schemars::JsonSchema>::json_schema(generator)
}

fn required_nullable_reason<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error> {
    Option::<String>::deserialize(deserializer)
}

fn required_nullable_recheck<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<
    Option<crate::components::planning::drama::activity::ActivityRecheck>,
    D::Error,
> {
    Option::<crate::components::planning::drama::activity::ActivityRecheck>::deserialize(
        deserializer,
    )
}

fn nullable_recheck_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
    <Option<crate::components::planning::drama::activity::ActivityRecheck> as schemars::JsonSchema>::json_schema(generator)
}
