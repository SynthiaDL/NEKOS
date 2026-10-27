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
    Metrics,
    Characterizations,
    Relationships,
    Coupling,
    Setups,
    Opening,
    Payoff,
    OpeningReview,
    OpeningRevision,
}

impl PlanningTask {
    /// Uses `planner.instructions_files`; coupling and designer tasks own separate prompts.
    pub fn uses_planner_instructions(self) -> bool {
        match self {
            Self::Background
            | Self::Persona
            | Self::Interaction
            | Self::Events
            | Self::Metrics
            | Self::Characterizations
            | Self::Relationships => true,
            Self::Coupling
            | Self::Setups
            | Self::Opening
            | Self::Payoff
            | Self::OpeningReview
            | Self::OpeningRevision => false,
        }
    }

    /// Uses `planner.input_windows`; designer tasks own separate history settings.
    pub fn uses_input_window(self) -> bool {
        match self {
            Self::Background
            | Self::Persona
            | Self::Interaction
            | Self::Events
            | Self::Metrics
            | Self::Characterizations
            | Self::Relationships
            | Self::Coupling => true,
            Self::Setups
            | Self::Opening
            | Self::Payoff
            | Self::OpeningReview
            | Self::OpeningRevision => false,
        }
    }

    /// Field name in the explicit configuration, independent of diagnostic labels.
    pub fn configuration_key(self) -> &'static str {
        match self {
            Self::Background => "background",
            Self::Persona => "persona",
            Self::Interaction => "interaction",
            Self::Events => "events",
            Self::Metrics => "metrics",
            Self::Characterizations => "characterizations",
            Self::Relationships => "relationships",
            Self::Coupling => "coupling",
            Self::Setups => "setups",
            Self::Opening => "opening",
            Self::Payoff => "payoff",
            Self::OpeningReview => "opening_review",
            Self::OpeningRevision => "opening_revision",
        }
    }
}
