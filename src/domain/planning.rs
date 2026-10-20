//! Identity shared by planning configuration and business calls.
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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

impl PlanningTask {
    /// Field name in the explicit configuration, independent of diagnostic labels.
    pub fn configuration_key(self) -> &'static str {
        match self {
            Self::Background => "background",
            Self::Persona => "persona",
            Self::Interaction => "interaction",
            Self::Events => "events",
            Self::Metrics => "metrics",
            Self::Characterizations => "characterizations",
            Self::Coupling => "coupling",
            Self::Setups => "setups",
            Self::Opening => "opening",
            Self::Payoff => "payoff",
            Self::OpeningReview => "opening_review",
            Self::OpeningRevision => "opening_revision",
        }
    }
}
