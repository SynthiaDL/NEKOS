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
            Self::Opening => "drama_opening",
            Self::Payoff => "drama_payoff",
            Self::OpeningReview => "drama_opening_review",
            Self::OpeningRevision => "drama_opening_revision",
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
            Self::Opening => "opening",
            Self::Payoff => "payoff",
            Self::OpeningReview => "opening_review",
            Self::OpeningRevision => "opening_revision",
        }
    }
}
