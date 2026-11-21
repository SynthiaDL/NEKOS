//! Candidate acceptance rules used by creative planning and isolated replay.
use crate::Result;
use crate::components::error::Error as ComponentError;
use crate::components::planning::drama::events::{
    ComedyBeatMode, ComedyOpening, ComedyOpenings, Openings,
};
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

pub(crate) fn valid_key_line(key_line: &str, known_names: &[String], player: &str) -> bool {
    let trimmed = key_line.trim();
    if trimmed.is_empty() || trimmed.contains('*') {
        return false;
    }
    for name in known_names
        .iter()
        .map(String::as_str)
        .chain(std::iter::once(player))
    {
        let name = name.trim();
        if !name.is_empty()
            && (trimmed.starts_with(&format!("{name}:"))
                || trimmed.starts_with(&format!("{name}：")))
        {
            return false;
        }
    }
    if let Some(colon_idx) = trimmed.find([':', '：']) {
        let prefix = &trimmed[..colon_idx];
        let char_count = prefix.chars().count();
        if (1..=10).contains(&char_count)
            && prefix.chars().all(|c| {
                !c.is_whitespace()
                    && !matches!(
                        c,
                        '，' | '。'
                            | '！'
                            | '？'
                            | '、'
                            | '；'
                            | ','
                            | '.'
                            | '!'
                            | '?'
                            | ';'
                            | '“'
                            | '”'
                            | '"'
                            | '「'
                            | '」'
                            | '（'
                            | '）'
                            | '('
                            | ')'
                    )
            })
        {
            return false;
        }
    }
    true
}

pub(crate) fn valid_comedy_initiation_mode(opening: &ComedyOpening, allow_gag_premise: bool) -> bool {
    match (opening.mode, opening.gag_premise.as_ref()) {
        (ComedyBeatMode::Closing, None) => true,
        (ComedyBeatMode::Volley, Some(premise)) => allow_gag_premise && !premise.trim().is_empty(),
        _ => false,
    }
}

pub(crate) fn valid_comedy_opening(
    candidate: &ComedyOpening,
    constraints: &OpeningConstraints,
    allow_gag_premise: bool,
    player: &str,
) -> bool {
    candidate.validate(&constraints.foreground, &constraints.required)
        && valid_comedy_initiation_mode(candidate, allow_gag_premise)
        && valid_key_line(&candidate.key_line, &constraints.foreground, player)
        && constraints
            .counterparts
            .iter()
            .all(|a| candidate.actors.contains(a))
}

pub(crate) fn valid_reactive_comedy_opening(
    candidate: &ComedyOpening,
    foreground: &[String],
    player: &str,
) -> bool {
    candidate.validate_standalone(foreground, player)
        && valid_comedy_initiation_mode(candidate, true)
        && valid_key_line(&candidate.key_line, foreground, player)
}

pub(crate) fn valid_escalation_opening(
    candidate: &ComedyOpening,
    expected_mode: ComedyBeatMode,
    foreground: &[String],
    player: &str,
) -> bool {
    candidate.gag_premise.is_none()
        && candidate.mode == expected_mode
        && candidate.validate_standalone(foreground, player)
        && valid_key_line(&candidate.key_line, foreground, player)
}

pub(crate) fn validate_escalation_output(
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
            let expected_mode = match output.decision {
                EscalationDecision::Escalate => ComedyBeatMode::Volley,
                EscalationDecision::Resolve => ComedyBeatMode::Closing,
                EscalationDecision::Drop => unreachable!(),
            };
            if !valid_escalation_opening(opening, expected_mode, foreground, player) {
                return Err(ComponentError::InvalidModelOutput(
                    "escalation opening must match decision mode, omit gag_premise, and satisfy standalone constraints"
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
    player: &str,
) -> Result<Vec<usize>> {
    if result.candidates.len() > max_candidate_count {
        return Err(ComponentError::InvalidModelOutput(
            "return at most the configured candidate count".into(),
        )
        .into());
    }
    if !allow_gag_premise
        && result
            .candidates
            .iter()
            .any(|p| p.mode != ComedyBeatMode::Closing || p.gag_premise.is_some())
    {
        return Err(ComponentError::InvalidModelOutput(
            "single_beat direction must use closing mode without a running gag premise".into(),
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
                && valid_comedy_opening(p, constraints, allow_gag_premise, player)
        })
        .map(|(i, _)| i)
        .collect())
}

pub(crate) fn valid_reactive_comedy_indices(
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
        .filter(|(_, p)| {
            setups.insert(p.setup.trim()) && valid_reactive_comedy_opening(p, foreground, player)
        })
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
    max_candidate_count: usize,
) -> Result<Vec<usize>> {
    if result.candidates.len() > max_candidate_count {
        return Err(ComponentError::InvalidModelOutput(
            "return at most the configured candidate count".into(),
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
            mode: ComedyBeatMode::Closing,
            setup: setup.into(),
            comic_mechanism: "一本正经地把小事当成大事".into(),
            foil_or_ally: Some("香草冷静吐槽".into()),
            key_line: "这可是大事。".into(),
            new_details: vec![],
            actors: vec!["巧克力".into(), "香草".into()],
            selection_actors: vec!["巧克力".into()],
            unresolved: "香草如何回应".into(),
            gag_premise: None,
        }
    }

    #[test]
    fn payoff_accepts_zero_to_limit_and_preserves_candidate_filtering() {
        use crate::components::planning::drama::events::Opening;
        use nekos_inference::types::SchemaValue;

        let constraints = OpeningConstraints {
            foreground: vec!["香草".into(), "嘉祥".into()],
            required: vec![],
            counterparts: vec![],
        };
        let opening = |index| Opening {
            beginning: format!("开端 {index}"),
            new_details: vec![],
            actors: vec!["香草".into()],
            selection_actors: vec!["香草".into()],
            unresolved: "下一步尚未展开".into(),
        };
        let schema = Openings::schema(5).unwrap();
        for count in [0, 1, 3, 5] {
            let result = Openings {
                candidates: (0..count).map(opening).collect(),
            };
            assert!(
                SchemaValue::new(serde_json::to_value(&result).unwrap())
                    .check(&schema, "payoff")
                    .is_ok()
            );
            assert_eq!(
                valid_payoff_opening_indices(&result, &constraints, 5).unwrap(),
                (0..count).collect::<Vec<_>>()
            );
        }
        let excessive = Openings {
            candidates: (0..6).map(opening).collect(),
        };
        assert!(
            SchemaValue::new(serde_json::to_value(&excessive).unwrap())
                .check(&schema, "payoff")
                .is_err()
        );
        assert!(valid_payoff_opening_indices(&excessive, &constraints, 5).is_err());
        let mut offscreen = opening(2);
        offscreen.actors = vec!["椰子".into()];
        offscreen.selection_actors = vec!["椰子".into()];
        let result = Openings {
            candidates: vec![opening(0), opening(0), opening(1), offscreen],
        };
        assert_eq!(
            valid_payoff_opening_indices(&result, &constraints, 5).unwrap(),
            vec![0, 2]
        );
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
            valid_comedy_opening_indices(&empty, &constraints, 3, true, "").unwrap(),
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
            valid_comedy_opening_indices(&two_of_three, &constraints, 3, true, "").unwrap(),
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
        assert!(valid_comedy_opening_indices(&too_many, &constraints, 3, true, "").is_err());

        let mut blank = sample_opening("  ");
        assert!(!blank.validate(&constraints.foreground, &constraints.required));
        blank.setup = "ok".into();
        blank.foil_or_ally = Some(" ".into());
        assert!(!blank.validate(&constraints.foreground, &constraints.required));
        blank.foil_or_ally = None;
        assert!(blank.validate(&constraints.foreground, &constraints.required));
    }

    #[test]
    fn key_line_rejects_speaker_prefixes_and_action_markers_without_blocking_mid_clause_colons() {
        let foreground = vec!["香草".into(), "巧克力".into()];
        assert!(valid_key_line(
            "照主人这说法，下次祭典直接往天上射草莓蛋糕就好了。",
            &foreground,
            "嘉祥"
        ));
        assert!(valid_key_line(
            "这下好了，规则只有一条：不许偷吃！",
            &foreground,
            "嘉祥"
        ));
        assert!(!valid_key_line("香草：不许偷吃", &foreground, "嘉祥"));
        assert!(!valid_key_line("嘉祥: 我才没有", &foreground, "嘉祥"));
        assert!(!valid_key_line("路人甲：快看那边", &foreground, "嘉祥"));
        assert!(!valid_key_line(
            "*推了推眼镜* 这不科学",
            &foreground,
            "嘉祥"
        ));
    }

    #[test]
    fn dual_mode_initiation_and_reactive_validation_enforce_mode_gag_premise_alignment() {
        let constraints = OpeningConstraints {
            foreground: vec!["巧克力".into(), "香草".into(), "嘉祥".into()],
            required: vec!["巧克力".into()],
            counterparts: vec!["香草".into()],
        };
        let mut volley_without_premise = sample_opening("a");
        volley_without_premise.mode = ComedyBeatMode::Volley;
        let mut closing_with_premise = sample_opening("b");
        closing_with_premise.gag_premise = Some("连续梗".into());
        let mut valid_volley = sample_opening("c");
        valid_volley.mode = ComedyBeatMode::Volley;
        valid_volley.gag_premise = Some("连续梗".into());

        let mixed = ComedyOpenings {
            candidates: vec![volley_without_premise, closing_with_premise, valid_volley],
        };
        assert_eq!(
            valid_comedy_opening_indices(&mixed, &constraints, 3, true, "").unwrap(),
            vec![2]
        );

        let mut reactive_closing = sample_opening("r1");
        reactive_closing.selection_actors.clear();
        let mut reactive_volley = sample_opening("r2");
        reactive_volley.selection_actors.clear();
        reactive_volley.mode = ComedyBeatMode::Volley;
        reactive_volley.gag_premise = Some("续接梗".into());
        let mut reactive_bad_prefix = sample_opening("r3");
        reactive_bad_prefix.selection_actors.clear();
        reactive_bad_prefix.key_line = "香草：抢话了".into();
        let reactive = ComedyOpenings {
            candidates: vec![reactive_closing, reactive_volley, reactive_bad_prefix],
        };
        assert_eq!(
            valid_reactive_comedy_indices(&reactive, &constraints.foreground, "嘉祥", 3).unwrap(),
            vec![0, 1]
        );
    }
}
