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
    Comedy,
    Payoff,
    ComedyReview,
    ComedyRevision,
    TurnTone,
    ReactiveComedy,
    ComedyEscalation,
    EnvironmentGate,
    EnvironmentDesign,
    WishGate,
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
            | Self::TurnTone
            | Self::EnvironmentGate
            | Self::WishGate => true,
            Self::Coupling
            | Self::Comedy
            | Self::Payoff
            | Self::ComedyReview
            | Self::ComedyRevision
            | Self::ReactiveComedy
            | Self::ComedyEscalation
            | Self::EnvironmentDesign
            | Self::WishGeneration => false,
        }
    }

    /// Snapshot isolation semantics owned by the planning task.
    pub fn snapshot_isolation(self) -> nekos_inference::SnapshotIsolation {
        match self {
            Self::Background | Self::ComedyReview | Self::ComedyRevision => {
                nekos_inference::SnapshotIsolation::Strict
            }
            Self::Persona
            | Self::Interaction
            | Self::Events
            | Self::Characterizations
            | Self::Relationships
            | Self::Coupling
            | Self::Foreground
            | Self::Comedy
            | Self::Payoff
            | Self::TurnTone
            | Self::ReactiveComedy
            | Self::ComedyEscalation
            | Self::EnvironmentGate
            | Self::EnvironmentDesign
            | Self::WishGate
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
            Self::Comedy => "drama_comedy",
            Self::Payoff => "drama_payoff",
            Self::ComedyReview => "drama_comedy_review",
            Self::ComedyRevision => "drama_comedy_revision",
            Self::TurnTone => "drama_turn_tone",
            Self::ReactiveComedy => "drama_reactive_comedy",
            Self::ComedyEscalation => "drama_comedy_escalation",
            Self::EnvironmentGate => "drama_environment_gate",
            Self::EnvironmentDesign => "drama_environment_design",
            Self::WishGate => "drama_wish_gate",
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
            Self::Comedy => "comedy",
            Self::Payoff => "payoff",
            Self::ComedyReview => "comedy_review",
            Self::ComedyRevision => "comedy_revision",
            Self::TurnTone => "turn_tone",
            Self::ReactiveComedy => "reactive_comedy",
            Self::ComedyEscalation => "comedy_escalation",
            Self::EnvironmentGate => "environment_gate",
            Self::EnvironmentDesign => "environment_design",
            Self::WishGate => "wish_gate",
            Self::WishGeneration => "wish_generation",
        }
    }
}
