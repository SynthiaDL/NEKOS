//! Candidate acceptance rules used by creative planning and isolated replay.
use crate::Result;
use crate::components::error::Error as ComponentError;
use crate::components::planning::drama::events::Openings;
use std::collections::BTreeSet;

#[derive(Debug, Clone)]
pub struct OpeningConstraints {
    pub foreground: Vec<String>,
    pub required: Vec<String>,
    pub counterparts: Vec<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpeningMode {
    Opening,
    Payoff,
}
impl OpeningMode {
    pub fn phase(self) -> &'static str {
        match self {
            Self::Opening => "opening",
            Self::Payoff => "payoff",
        }
    }
    pub fn task(self) -> super::task::PlanningTask {
        match self {
            Self::Opening => super::task::PlanningTask::Opening,
            Self::Payoff => super::task::PlanningTask::Payoff,
        }
    }
}
pub fn valid_opening_indices(
    mode: OpeningMode,
    result: &Openings,
    constraints: &OpeningConstraints,
    expected_candidate_count: usize,
) -> Result<Vec<usize>> {
    if !result.candidates.is_empty() && result.candidates.len() != expected_candidate_count {
        return Err(ComponentError::InvalidModelOutput(
            "return configured candidate count or an empty list".into(),
        )
        .into());
    }
    let mut beginnings = BTreeSet::new();
    Ok(result
        .candidates
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            beginnings.insert(p.beginning.trim())
                && match mode {
                    OpeningMode::Opening => {
                        p.validate(&constraints.foreground, &constraints.required)
                    }
                    OpeningMode::Payoff => p.validate_payoff(&constraints.foreground),
                }
                && constraints
                    .counterparts
                    .iter()
                    .all(|a| p.actors.contains(a))
        })
        .map(|(i, _)| i)
        .collect())
}
