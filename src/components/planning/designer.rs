//! Candidate acceptance rules used by creative planning and isolated replay.
use crate::Result;
use crate::components::error::Error as ComponentError;
use crate::components::planning::drama::events::{ComedyBeatMode, ComedyOpening};
use nekos_contracts::state::Unchecked;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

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
#[schemars(rename = "ComedyEscalationOutput")]
struct ComedyEscalationOutputWire {
    decision: EscalationDecision,
    opening: Option<ComedyOpening>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EscalationChecked {
    _private: (),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckedEscalation {
    Escalate(ComedyOpening),
    Resolve(ComedyOpening),
    Drop,
}

/// Running-gag escalation decision and optional beat; validated against allowed decisions and scene rules.
///
/// ```compile_fail
/// use nekos::components::planning::designer::{ComedyEscalationOutput, EscalationChecked};
/// let checked: ComedyEscalationOutput<EscalationChecked> =
///     serde_json::from_str(r#"{"decision":"drop","opening":null}"#).unwrap();
/// ```
/// ```compile_fail
/// use nekos::components::planning::designer::ComedyEscalationOutput;
/// fn read_unchecked(output: &ComedyEscalationOutput) {
///     let _ = output.decision();
/// }
/// ```
/// ```compile_fail
/// use nekos::components::planning::designer::EscalationChecked;
/// let _ = EscalationChecked { _private: () };
/// ```
#[derive(Debug, Clone)]
pub struct ComedyEscalationOutput<State = Unchecked> {
    decision: EscalationDecision,
    opening: Option<ComedyOpening>,
    _state: State,
}

impl<'de> Deserialize<'de> for ComedyEscalationOutput<Unchecked> {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let wire = ComedyEscalationOutputWire::deserialize(deserializer)?;
        Ok(Self::new(wire.decision, wire.opening))
    }
}

impl Serialize for ComedyEscalationOutput<Unchecked> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        ComedyEscalationOutputWire {
            decision: self.decision,
            opening: self.opening.clone(),
        }
        .serialize(serializer)
    }
}

impl ComedyEscalationOutput {
    pub fn new(decision: EscalationDecision, opening: Option<ComedyOpening>) -> Self {
        Self {
            decision,
            opening,
            _state: Unchecked,
        }
    }

    /// Keep the escalation wire schema turn-invariant so single-session prefix caches stay reusable;
    /// `check` enforces `decision ∈ allowed_decisions` deterministically at the boundary.
    pub fn schema() -> Result<serde_json::Value> {
        let mut schema = serde_json::to_value(schemars::schema_for!(ComedyEscalationOutputWire))?;
        let required = schema["required"]
            .as_array_mut()
            .expect("ComedyEscalationOutput schema has required array");
        let key = serde_json::Value::String("opening".to_owned());
        if !required.contains(&key) {
            required.push(key);
        }
        Ok(schema)
    }

    pub fn check(
        self,
        allowed: &[EscalationDecision],
        foreground: &[String],
        player: &str,
    ) -> Result<ComedyEscalationOutput<EscalationChecked>> {
        if !allowed.contains(&self.decision) {
            return Err(ComponentError::InvalidModelOutput(
                "comedy escalation decision is not allowed at this beat".into(),
            )
            .into());
        }
        match self.decision {
            EscalationDecision::Escalate | EscalationDecision::Resolve => {
                let opening = self.opening.as_ref().ok_or_else(|| {
                    ComponentError::InvalidModelOutput(
                        "escalate/resolve decision requires an opening".into(),
                    )
                })?;
                let expected_mode = match self.decision {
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
                if self.opening.is_some() {
                    return Err(ComponentError::InvalidModelOutput(
                        "drop decision requires null opening".into(),
                    )
                    .into());
                }
            }
        }
        Ok(ComedyEscalationOutput {
            decision: self.decision,
            opening: self.opening,
            _state: EscalationChecked { _private: () },
        })
    }
}

impl ComedyEscalationOutput<EscalationChecked> {
    pub fn decision(&self) -> EscalationDecision {
        self.decision
    }

    pub fn opening(&self) -> Option<&ComedyOpening> {
        self.opening.as_ref()
    }

    pub fn into_checked(self) -> CheckedEscalation {
        match self.decision {
            EscalationDecision::Escalate => {
                CheckedEscalation::Escalate(self.opening.expect("checked escalate opening"))
            }
            EscalationDecision::Resolve => {
                CheckedEscalation::Resolve(self.opening.expect("checked resolve opening"))
            }
            EscalationDecision::Drop => CheckedEscalation::Drop,
        }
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

pub(crate) fn valid_comedy_beat_text(text: &str, player: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.contains('*') {
        return false;
    }
    let player = player.trim();
    if !player.is_empty()
        && (trimmed.starts_with(&format!("{player}:"))
            || trimmed.starts_with(&format!("{player}：")))
    {
        return false;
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

fn valid_comedy_beat_texts(candidate: &ComedyOpening, player: &str) -> bool {
    valid_comedy_beat_text(&candidate.buildup, player)
        && valid_comedy_beat_text(&candidate.punch, player)
        && candidate
            .aftershock
            .as_deref()
            .is_none_or(|a| valid_comedy_beat_text(a, player))
        && candidate
            .unresolved
            .as_deref()
            .is_none_or(|u| valid_comedy_beat_text(u, player))
}

pub(crate) fn valid_comedy_opening(
    candidate: &ComedyOpening,
    constraints: &OpeningConstraints,
    allow_gag_premise: bool,
    player: &str,
) -> bool {
    candidate.validate(&constraints.foreground, &constraints.required)
        && valid_comedy_initiation_mode(candidate, allow_gag_premise)
        && valid_comedy_beat_texts(candidate, player)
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
        && valid_comedy_beat_texts(candidate, player)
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
        && valid_comedy_beat_texts(candidate, player)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::planning::drama::events::{ComedyOpening, ComedyOpenings, Openings};

    fn sample_opening(buildup: &str) -> ComedyOpening {
        ComedyOpening {
            mode: ComedyBeatMode::Closing,
            buildup: buildup.into(),
            punch: "这可是头等大事。".into(),
            aftershock: Some("香草冷静吐槽拆穿".into()),
            actors: vec!["巧克力".into(), "香草".into()],
            selection_actors: vec!["巧克力".into()],
            unresolved: None,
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
            cue: format!("切入 {index}"),
            actors: vec!["香草".into()],
            selection_actors: vec!["香草".into()],
        };
        let schema = Openings::schema(5).unwrap();
        for count in [0, 1, 3, 5] {
            let result = Openings::new((0..count).map(opening).collect());
            assert!(
                SchemaValue::new(serde_json::to_value(&result).unwrap())
                    .check(&schema, "payoff")
                    .is_ok()
            );
            assert_eq!(
                result.check_payoff(&constraints, 5).unwrap().indices(),
                (0..count).collect::<Vec<_>>()
            );
        }
        let excessive = Openings::new((0..6).map(opening).collect());
        assert!(
            SchemaValue::new(serde_json::to_value(&excessive).unwrap())
                .check(&schema, "payoff")
                .is_err()
        );
        assert!(excessive.check_payoff(&constraints, 5).is_err());
        let mut offscreen = opening(2);
        offscreen.actors = vec!["椰子".into()];
        offscreen.selection_actors = vec!["椰子".into()];
        let result = Openings::new(vec![opening(0), opening(0), opening(1), offscreen]);
        assert_eq!(
            result.check_payoff(&constraints, 5).unwrap().indices(),
            &[0, 2]
        );
    }

    #[test]
    fn comedy_accepts_zero_to_candidate_count_and_deduplicates_by_buildup_and_punch() {
        let constraints = OpeningConstraints {
            foreground: vec!["巧克力".into(), "香草".into()],
            required: vec!["巧克力".into()],
            counterparts: vec!["香草".into()],
        };
        let empty = ComedyOpenings::new(vec![]);
        assert!(
            empty
                .check_comedy(&constraints, 3, true, "")
                .unwrap()
                .indices()
                .is_empty()
        );
        let two_of_three = ComedyOpenings::new(vec![
            sample_opening("a"),
            sample_opening(" a "),
            sample_opening("b"),
        ]);
        assert_eq!(
            two_of_three
                .check_comedy(&constraints, 3, true, "")
                .unwrap()
                .indices(),
            &[0, 2]
        );
        let too_many = ComedyOpenings::new(vec![
            sample_opening("a"),
            sample_opening("b"),
            sample_opening("c"),
            sample_opening("d"),
        ]);
        assert!(too_many.check_comedy(&constraints, 3, true, "").is_err());

        let mut blank = sample_opening("  ");
        assert!(!blank.validate(&constraints.foreground, &constraints.required));
        blank.buildup = "ok".into();
        blank.aftershock = Some(" ".into());
        assert!(!blank.validate(&constraints.foreground, &constraints.required));
        blank.aftershock = None;
        assert!(blank.validate(&constraints.foreground, &constraints.required));
    }

    #[test]
    fn comedy_beat_text_rejects_action_markers_and_player_speaker_prefix_while_allowing_beat_colons() {
        assert!(valid_comedy_beat_text(
            "香草补了一句：按时雨的蓝图得铺成全家大通铺。",
            "嘉祥"
        ));
        assert!(valid_comedy_beat_text(
            "香草宣布这是关乎全家生死存亡的紧急床铺危机",
            "嘉祥"
        ));
        assert!(!valid_comedy_beat_text("嘉祥：我才没有", "嘉祥"));
        assert!(!valid_comedy_beat_text("嘉祥: 我才没有", "嘉祥"));
        assert!(!valid_comedy_beat_text("*推了推眼镜* 这不科学", "嘉祥"));
        assert!(!valid_comedy_beat_text("   ", "嘉祥"));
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
        volley_without_premise.unresolved = Some("香草如何回应".into());
        let mut closing_with_premise = sample_opening("b");
        closing_with_premise.gag_premise = Some("连续梗".into());
        let mut valid_volley = sample_opening("c");
        valid_volley.mode = ComedyBeatMode::Volley;
        valid_volley.unresolved = Some("香草如何回应".into());
        valid_volley.gag_premise = Some("连续梗".into());

        let mixed = ComedyOpenings::new(vec![
            volley_without_premise,
            closing_with_premise,
            valid_volley,
        ]);
        assert_eq!(
            mixed
                .check_comedy(&constraints, 3, true, "")
                .unwrap()
                .indices(),
            &[2]
        );

        let mut reactive_closing = sample_opening("r1");
        reactive_closing.selection_actors.clear();
        let mut reactive_volley = sample_opening("r2");
        reactive_volley.selection_actors.clear();
        reactive_volley.mode = ComedyBeatMode::Volley;
        reactive_volley.unresolved = Some("香草怎么接招".into());
        reactive_volley.gag_premise = Some("续接梗".into());
        let mut reactive_bad_prefix = sample_opening("r3");
        reactive_bad_prefix.selection_actors.clear();
        reactive_bad_prefix.punch = "嘉祥：抢话了".into();
        let reactive =
            ComedyOpenings::new(vec![reactive_closing, reactive_volley, reactive_bad_prefix]);
        assert_eq!(
            reactive
                .check_reactive(&constraints.foreground, "嘉祥", 3)
                .unwrap()
                .indices(),
            &[0, 1]
        );
    }
}
