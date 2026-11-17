//! Candidate acceptance rules used by creative planning and isolated replay.
use crate::Result;
use crate::components::error::Error as ComponentError;
use crate::components::planning::drama::events::{ComedyOpening, ComedyOpenings, Openings};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone)]
pub struct OpeningConstraints {
    pub foreground: Vec<String>,
    pub required: Vec<String>,
    pub counterparts: Vec<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpeningMode {
    Comedy,
    Payoff,
    ReactiveComedy,
    ComedyEscalation,
    EnvironmentDesign,
}
impl OpeningMode {
    pub fn phase(self) -> &'static str {
        match self {
            Self::Comedy => "comedy",
            Self::Payoff => "payoff",
            Self::ReactiveComedy => "reactive_comedy",
            Self::ComedyEscalation => "comedy_escalation",
            Self::EnvironmentDesign => "environment_design",
        }
    }
    pub fn task(self) -> super::task::PlanningTask {
        match self {
            Self::Comedy => super::task::PlanningTask::Comedy,
            Self::Payoff => super::task::PlanningTask::Payoff,
            Self::ReactiveComedy => super::task::PlanningTask::ReactiveComedy,
            Self::ComedyEscalation => super::task::PlanningTask::ComedyEscalation,
            Self::EnvironmentDesign => super::task::PlanningTask::EnvironmentDesign,
        }
    }
}

#[derive(
    strum::VariantArray, Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq,
)]
#[serde(rename_all = "snake_case")]
pub enum EscalationDecision {
    Escalate,
    Resolve,
    Drop,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ComedyEscalationOutput {
    pub decision: EscalationDecision,
    pub opening: Option<ComedyOpening>,
    pub drop_reason: Option<String>,
}

impl ComedyEscalationOutput {
    pub fn schema(allowed_decisions: &[EscalationDecision]) -> Result<serde_json::Value> {
        let mut schema = serde_json::to_value(schemars::schema_for!(Self))?;
        schema["properties"]["decision"] = serde_json::json!({
            "type": "string",
            "enum": allowed_decisions
        });
        let required = schema["required"]
            .as_array_mut()
            .expect("ComedyEscalationOutput schema has required array");
        for field in ["opening", "drop_reason"] {
            let key = serde_json::Value::String(field.to_owned());
            if !required.contains(&key) {
                required.push(key);
            }
        }
        Ok(schema)
    }
}

pub fn allowed_escalation_decisions(
    next_beat: usize,
    soft_beats: usize,
    hard_max_beats: usize,
    current_input: &str,
) -> (Vec<EscalationDecision>, bool) {
    if next_beat >= hard_max_beats {
        (
            vec![EscalationDecision::Resolve, EscalationDecision::Drop],
            false,
        )
    } else if next_beat >= soft_beats {
        if current_input.trim().is_empty() {
            (
                vec![EscalationDecision::Resolve, EscalationDecision::Drop],
                false,
            )
        } else {
            (
                vec![
                    EscalationDecision::Escalate,
                    EscalationDecision::Resolve,
                    EscalationDecision::Drop,
                ],
                true,
            )
        }
    } else {
        (
            vec![
                EscalationDecision::Escalate,
                EscalationDecision::Resolve,
                EscalationDecision::Drop,
            ],
            false,
        )
    }
}

pub fn validate_escalation_output(
    output: &ComedyEscalationOutput,
    allowed: &[EscalationDecision],
    foreground: &[String],
    player: &str,
) -> Result<()> {
    if !allowed.contains(&output.decision) {
        return Err(ComponentError::InvalidModelOutput(
            "comedy escalation decision is not allowed at this beat".into(),
        )
        .into());
    }
    match output.decision {
        EscalationDecision::Escalate | EscalationDecision::Resolve => {
            if output.drop_reason.is_some() {
                return Err(ComponentError::InvalidModelOutput(
                    "escalate/resolve decision must have null drop_reason".into(),
                )
                .into());
            }
            let opening = output.opening.as_ref().ok_or_else(|| {
                ComponentError::InvalidModelOutput(
                    "escalate/resolve decision requires an opening".into(),
                )
            })?;
            if opening.gag_premise.is_some() || !opening.validate_standalone(foreground, player) {
                return Err(ComponentError::InvalidModelOutput(
                    "escalation opening must omit gag_premise and satisfy standalone constraints"
                        .into(),
                )
                .into());
            }
        }
        EscalationDecision::Drop => {
            if output.opening.is_some()
                || output
                    .drop_reason
                    .as_ref()
                    .is_none_or(|r| r.trim().is_empty())
            {
                return Err(ComponentError::InvalidModelOutput(
                    "drop decision requires null opening and non-empty drop_reason".into(),
                )
                .into());
            }
        }
    }
    Ok(())
}

pub fn valid_comedy_opening_indices(
    result: &ComedyOpenings,
    constraints: &OpeningConstraints,
    max_candidate_count: usize,
    allow_gag_premise: bool,
) -> Result<Vec<usize>> {
    if result.candidates.len() > max_candidate_count {
        return Err(ComponentError::InvalidModelOutput(
            "return at most the configured candidate count".into(),
        )
        .into());
    }
    if !allow_gag_premise && result.candidates.iter().any(|p| p.gag_premise.is_some()) {
        return Err(ComponentError::InvalidModelOutput(
            "single_beat direction cannot propose a running gag premise".into(),
        )
        .into());
    }
    let mut setups = BTreeSet::new();
    Ok(result
        .candidates
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            setups.insert(p.setup.trim())
                && p.validate(&constraints.foreground, &constraints.required)
                && constraints
                    .counterparts
                    .iter()
                    .all(|a| p.actors.contains(a))
        })
        .map(|(i, _)| i)
        .collect())
}

pub fn valid_reactive_comedy_indices(
    result: &ComedyOpenings,
    foreground: &[String],
    player: &str,
    max_candidate_count: usize,
) -> Result<Vec<usize>> {
    if result.candidates.len() > max_candidate_count {
        return Err(ComponentError::InvalidModelOutput(
            "return at most the configured candidate count".into(),
        )
        .into());
    }
    let mut setups = BTreeSet::new();
    Ok(result
        .candidates
        .iter()
        .enumerate()
        .filter(|(_, p)| setups.insert(p.setup.trim()) && p.validate_standalone(foreground, player))
        .map(|(i, _)| i)
        .collect())
}

pub fn dedup_environment_candidates(
    result: &crate::components::planning::drama::events::EnvironmentCandidates,
    candidate_count: usize,
) -> Result<Vec<crate::components::planning::drama::events::EnvironmentCandidate>> {
    if result.candidates.len() > candidate_count {
        return Err(ComponentError::InvalidModelOutput(
            "environment_design exceeded candidate_count".into(),
        )
        .into());
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(result.candidates.len());
    for candidate in &result.candidates {
        let condition_trimmed = candidate.condition.trim();
        if condition_trimmed.is_empty()
            || !(1..=2).contains(&candidate.sensory_details.len())
            || candidate
                .sensory_details
                .iter()
                .any(|d| d.trim().is_empty())
        {
            return Err(ComponentError::InvalidModelOutput(
                "invalid environment candidate fields".into(),
            )
            .into());
        }
        if seen.insert(condition_trimmed.to_owned()) {
            out.push(candidate.clone());
        }
    }
    Ok(out)
}

pub fn valid_payoff_opening_indices(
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
                && p.validate_payoff(&constraints.foreground)
                && constraints
                    .counterparts
                    .iter()
                    .all(|a| p.actors.contains(a))
        })
        .map(|(i, _)| i)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::planning::drama::events::ComedyOpening;

    fn sample_opening(setup: &str) -> ComedyOpening {
        ComedyOpening {
            setup: setup.into(),
            comic_mechanism: "一本正经地把小事当成大事".into(),
            foil_or_ally: "香草冷静吐槽".into(),
            sample_line: "这可是大事。".into(),
            new_details: vec![],
            actors: vec!["巧克力".into(), "香草".into()],
            selection_actors: vec!["巧克力".into()],
            unresolved: "香草如何回应".into(),
            gag_premise: None,
        }
    }

    #[test]
    fn comedy_accepts_zero_to_candidate_count_and_deduplicates_by_setup() {
        let constraints = OpeningConstraints {
            foreground: vec!["巧克力".into(), "香草".into()],
            required: vec!["巧克力".into()],
            counterparts: vec!["香草".into()],
        };
        let empty = ComedyOpenings { candidates: vec![] };
        assert_eq!(
            valid_comedy_opening_indices(&empty, &constraints, 3, true).unwrap(),
            Vec::<usize>::new()
        );
        let two_of_three = ComedyOpenings {
            candidates: vec![
                sample_opening("a"),
                sample_opening(" a "),
                sample_opening("b"),
            ],
        };
        assert_eq!(
            valid_comedy_opening_indices(&two_of_three, &constraints, 3, true).unwrap(),
            vec![0, 2]
        );
        let too_many = ComedyOpenings {
            candidates: vec![
                sample_opening("a"),
                sample_opening("b"),
                sample_opening("c"),
                sample_opening("d"),
            ],
        };
        assert!(valid_comedy_opening_indices(&too_many, &constraints, 3, true).is_err());

        let mut blank = sample_opening("  ");
        assert!(!blank.validate(&constraints.foreground, &constraints.required));
        blank.setup = "ok".into();
        blank.foil_or_ally = " ".into();
        assert!(!blank.validate(&constraints.foreground, &constraints.required));
    }
}
