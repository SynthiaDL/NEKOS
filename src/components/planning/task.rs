//! Identity shared by planning configuration and business calls.
use serde::{Deserialize, Serialize};
#[derive(
    strum::VariantArray, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum PlanningTask {
    Background,
    Persona,
    Interaction,
    Events,
    Characterizations,
    Relationships,
    Coupling,
    Foreground,
    TurnAssessment,
    WishGeneration,
}

impl PlanningTask {
    /// Uses `planner.instructions_files`; coupling and designer tasks own separate prompts.
    pub fn uses_planner_instructions(self) -> bool {
        match self {
            Self::Background
            | Self::Foreground
            | Self::Persona
            | Self::Interaction
            | Self::Events
            | Self::Characterizations
            | Self::Relationships
            | Self::TurnAssessment => true,
            Self::Coupling
            | Self::WishGeneration => false,
        }
    }

    /// Snapshot isolation semantics owned by the planning task.
    pub fn snapshot_isolation(self) -> nekos_inference::SnapshotIsolation {
        match self {
            Self::Background => nekos_inference::SnapshotIsolation::Strict,
            Self::Persona
            | Self::Interaction
            | Self::Events
            | Self::Characterizations
            | Self::Relationships
            | Self::Coupling
            | Self::Foreground
            | Self::TurnAssessment
            | Self::WishGeneration => nekos_inference::SnapshotIsolation::Linear,
        }
    }

    /// Diagnostic and lane label, independent of configuration keys and task dispatch.
    pub fn label(self) -> &'static str {
        match self {
            Self::Background => "background_update",
            Self::Persona => "drama_persona",
            Self::Interaction => "drama_interaction",
            Self::Events => "drama_events",
            Self::Characterizations => "drama_characterizations",
            Self::Relationships => "relationship_characterizations",
            Self::Coupling => "activity_coupling",
            Self::Foreground => "foreground_recognition",
            Self::TurnAssessment => "drama_turn_assessment",
            Self::WishGeneration => "drama_wish_generation",
        }
    }

    /// Field name in the explicit configuration, independent of diagnostic labels.
    pub fn configuration_key(self) -> &'static str {
        match self {
            Self::Background => "background",
            Self::Persona => "persona",
            Self::Interaction => "interaction",
            Self::Events => "events",
            Self::Characterizations => "characterizations",
            Self::Relationships => "relationships",
            Self::Coupling => "coupling",
            Self::Foreground => "foreground",
            Self::TurnAssessment => "turn_assessment",
            Self::WishGeneration => "wish_generation",
        }
    }
}
