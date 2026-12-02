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
    Setups,
    Comedy,
    Payoff,
    ComedyReview,
    ComedyRevision,
    ReactiveGate,
    ReactiveComedy,
    ComedyEscalation,
    EnvironmentGate,
    EnvironmentDesign,
    WishGate,
    WishGeneration,
    InputConstraints,
}

impl PlanningTask {
    /// Uses `planner.instructions_files`; coupling and designer tasks own separate prompts.
    pub fn uses_planner_instructions(self) -> bool {
        match self {
            Self::Background
            | Self::Persona
            | Self::Interaction
            | Self::Events
            | Self::Characterizations
            | Self::Relationships
            | Self::ReactiveGate
            | Self::EnvironmentGate
            | Self::WishGate
            | Self::InputConstraints => true,
            Self::Coupling
            | Self::Setups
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
            | Self::Setups
            | Self::Comedy
            | Self::Payoff
            | Self::ReactiveGate
            | Self::ReactiveComedy
            | Self::ComedyEscalation
            | Self::EnvironmentGate
            | Self::EnvironmentDesign
            | Self::WishGate
            | Self::WishGeneration
            | Self::InputConstraints => nekos_inference::SnapshotIsolation::Linear,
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
            Self::Setups => "drama_setups",
            Self::Comedy => "drama_comedy",
            Self::Payoff => "drama_payoff",
            Self::ComedyReview => "drama_comedy_review",
            Self::ComedyRevision => "drama_comedy_revision",
            Self::ReactiveGate => "drama_reactive_gate",
            Self::ReactiveComedy => "drama_reactive_comedy",
            Self::ComedyEscalation => "drama_comedy_escalation",
            Self::EnvironmentGate => "drama_environment_gate",
            Self::EnvironmentDesign => "drama_environment_design",
            Self::WishGate => "drama_wish_gate",
            Self::WishGeneration => "drama_wish_generation",
            Self::InputConstraints => "turn_input_constraints",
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
            Self::Setups => "setups",
            Self::Comedy => "comedy",
            Self::Payoff => "payoff",
            Self::ComedyReview => "comedy_review",
            Self::ComedyRevision => "comedy_revision",
            Self::ReactiveGate => "reactive_gate",
            Self::ReactiveComedy => "reactive_comedy",
            Self::ComedyEscalation => "comedy_escalation",
            Self::EnvironmentGate => "environment_gate",
            Self::EnvironmentDesign => "environment_design",
            Self::WishGate => "wish_gate",
            Self::WishGeneration => "wish_generation",
            Self::InputConstraints => "input_constraints",
        }
    }
}
