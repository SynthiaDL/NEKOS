//! Task semantics are independent of diagnostic names and inference lanes.
use crate::{
    Error, Result,
    inference::{Authority, LogicalContext},
    llm::StructuredRequest,
    runtime_types::ContextDraft,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanningTask {
    Background,
    Persona,
    Interaction,
    Events,
    Metrics,
    Characterizations,
    Coupling,
    Setups,
    Opening,
    Payoff,
    OpeningReview,
    OpeningRevision,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanningRole {
    Background,
    Persona,
    Assessment,
    Planner,
    Designer,
}
impl PlanningTask {
    pub fn role(self) -> PlanningRole {
        match self {
            Self::Background => PlanningRole::Background,
            Self::Persona | Self::Metrics | Self::Characterizations => PlanningRole::Persona,
            Self::Events | Self::OpeningReview => PlanningRole::Assessment,
            Self::Interaction => PlanningRole::Planner,
            Self::Coupling
            | Self::Setups
            | Self::Opening
            | Self::Payoff
            | Self::OpeningRevision => PlanningRole::Designer,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Background => "background_update",
            Self::Persona => "drama_persona",
            Self::Interaction => "drama_interaction",
            Self::Events => "drama_events",
            Self::Metrics => "drama_metrics",
            Self::Characterizations => "drama_characterizations",
            Self::Coupling => "activity_coupling",
            Self::Setups => "drama_setups",
            Self::Opening => "drama_opening",
            Self::Payoff => "drama_payoff",
            Self::OpeningReview => "drama_opening_review",
            Self::OpeningRevision => "drama_opening_revision",
        }
    }
    /// Compatibility boundary for existing probes. Production constructs the enum directly.
    pub fn from_legacy_name(name: &str) -> Result<Self> {
        [
            Self::Background,
            Self::Persona,
            Self::Interaction,
            Self::Events,
            Self::Metrics,
            Self::Characterizations,
            Self::Coupling,
            Self::Setups,
            Self::Opening,
            Self::Payoff,
            Self::OpeningReview,
            Self::OpeningRevision,
        ]
        .into_iter()
        .find(|task| task.label() == name)
        .ok_or_else(|| Error::InvalidModelOutput(format!("unknown planning task {name}")))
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
    pub fn bind(&mut self, context: &ContextDraft, attempt: &str, request_id: &str) -> Result<()> {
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
            return Err(Error::InvalidModelOutput(
                "planning history selection must contain unique committed turns from this boundary"
                    .into(),
            ));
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
            self.request.input.clone(),
            Some(authority),
            &[
                "protocol",
                "phase",
                "characters",
                "player_character",
                "scene",
                "session_canon",
                "drama.catalog",
                "drama.characterization_candidates",
            ],
            &["committed_turns"],
        )?);
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersonaResult {
    pub appearances: Vec<crate::drama::AppearanceBatch>,
    pub eligibility: Vec<crate::drama::Eligibility>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InteractionResult {
    pub topology_turns: Vec<crate::drama_topology::Turn>,
    pub required_actors: Vec<crate::drama_topology::RequiredActor>,
    #[serde(default)]
    pub pending_requests: Vec<crate::drama_topology::PendingRequest>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventsResult {
    pub reviews: Vec<crate::drama::Review>,
    pub facts: crate::drama_events::FactReview,
    pub block_new_reason: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricsResult {
    pub metrics: Option<crate::drama::Metrics>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CharacterizationsResult {
    pub characterizations: Vec<String>,
}
#[derive(Debug, Clone)]
pub enum RecognitionResult {
    Persona(PersonaResult),
    Interaction(InteractionResult),
    Events(EventsResult),
    Metrics(MetricsResult),
    Characterizations(CharacterizationsResult),
    Coupling(crate::drama::ActivityCoupling),
}
impl RecognitionResult {
    pub fn decode(task: PlanningTask, value: serde_json::Value) -> Result<Self> {
        Ok(match task {
            PlanningTask::Persona => Self::Persona(serde_json::from_value(value)?),
            PlanningTask::Interaction => Self::Interaction(serde_json::from_value(value)?),
            PlanningTask::Events => Self::Events(serde_json::from_value(value)?),
            PlanningTask::Metrics => Self::Metrics(serde_json::from_value(value)?),
            PlanningTask::Characterizations => {
                Self::Characterizations(serde_json::from_value(value)?)
            }
            PlanningTask::Coupling => Self::Coupling(serde_json::from_value(value)?),
            _ => {
                return Err(Error::InvalidModelOutput(
                    "task is not a recognition component".into(),
                ));
            }
        })
    }
}
