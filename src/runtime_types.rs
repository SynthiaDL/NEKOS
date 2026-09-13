use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SuggestedOption {
    pub label: String,
    pub input: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WriterResult {
    /// 从本轮提供的“当前时间”到本轮正文结尾，在故事世界中真实经过的分钟数。
    /// 按正文实际完成的整个过程估算，而不是按对白数量估算；用户以旁白概括的
    /// 吃完、做完、到达、等待或“过了一会儿”等过程也计入。
    pub elapsed_minutes: u32,
    pub narrative: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WriterResultWithOptions {
    /// 从本轮提供的“当前时间”到本轮正文结尾，在故事世界中真实经过的分钟数。
    /// 按正文实际完成的整个过程估算，而不是按对白数量估算；用户以旁白概括的
    /// 吃完、做完、到达、等待或“过了一会儿”等过程也计入。
    pub elapsed_minutes: u32,
    pub narrative: String,
    pub options: Vec<SuggestedOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TurnDraft {
    pub elapsed_minutes: u32,
    pub narrative: String,
    #[serde(default)]
    pub options: Vec<SuggestedOption>,
}

impl From<WriterResult> for TurnDraft {
    fn from(value: WriterResult) -> Self {
        Self {
            elapsed_minutes: value.elapsed_minutes,
            narrative: normalize_writer_text(&value.narrative),
            options: Vec::new(),
        }
    }
}

impl From<WriterResultWithOptions> for TurnDraft {
    fn from(value: WriterResultWithOptions) -> Self {
        Self {
            elapsed_minutes: value.elapsed_minutes,
            narrative: normalize_writer_text(&value.narrative),
            options: value
                .options
                .into_iter()
                .map(|option| SuggestedOption {
                    label: option.label,
                    input: normalize_writer_text(&option.input),
                })
                .collect(),
        }
    }
}

fn normalize_writer_text(value: &str) -> String {
    value.replace("\\r\\n", "\n").replace("\\n", "\n")
}

impl TurnDraft {
    pub fn validate(&self, options_enabled: bool, player_character: &str) -> crate::Result<()> {
        if self.narrative.trim().is_empty() {
            return Err(crate::Error::InvalidModelOutput(
                "writer narrative must not be empty".into(),
            ));
        }
        let forbidden = format!("{}：", player_character.trim());
        if self
            .narrative
            .lines()
            .any(|line| line.trim_start().starts_with(&forbidden))
        {
            return Err(crate::Error::InvalidModelOutput(format!(
                "writer generated a {forbidden} block"
            )));
        }
        if !options_enabled && !self.options.is_empty() {
            return Err(crate::Error::InvalidModelOutput(
                "writer returned options while suggestions are disabled".into(),
            ));
        }
        if self
            .options
            .iter()
            .any(|option| option.label.trim().is_empty() || option.input.trim().is_empty())
        {
            return Err(crate::Error::InvalidModelOutput(
                "option labels and inputs must not be empty".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AuditResult {
    pub requires_revision: bool,
    pub review: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct VerificationResult {
    pub passed: bool,
    pub review: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DirectorOutcome {
    NoRoll,
    Roll,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DirectorKind {
    None,
    RandomMechanism,
    ActionResolution,
    HiddenFact,
    BehaviorChoice,
    AmbientEvent,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DirectorVisibility {
    None,
    PublicImmediately,
    HiddenUntilReveal,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DirectorOptionFamily {
    Ordinary,
    CanonException,
    NewExtraordinary,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DirectorOption {
    pub id: String,
    pub fact: String,
    pub family: DirectorOptionFamily,
    pub weight: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DirectorResult {
    pub outcome: DirectorOutcome,
    pub kind: DirectorKind,
    pub question: String,
    pub surface_fact: String,
    pub reveal_condition: String,
    pub visibility: DirectorVisibility,
    pub policy_basis: Vec<String>,
    pub reason: String,
    pub options: Vec<DirectorOption>,
}

impl DirectorResult {
    pub fn no_roll(reason: impl Into<String>) -> Self {
        Self {
            outcome: DirectorOutcome::NoRoll,
            kind: DirectorKind::None,
            question: String::new(),
            surface_fact: String::new(),
            reveal_condition: String::new(),
            visibility: DirectorVisibility::None,
            policy_basis: Vec::new(),
            reason: reason.into(),
            options: Vec::new(),
        }
    }

    /// Treat `outcome` as the discriminator. Structured-output schemas cannot
    /// express all of the cross-field constraints in this type, so a model may
    /// correctly choose `no_roll` while leaving speculative roll metadata in
    /// the other fields. None of that metadata has gameplay meaning unless a
    /// roll is requested; discard it instead of failing the whole turn.
    #[must_use]
    pub fn normalized(mut self) -> Self {
        if self.outcome == DirectorOutcome::NoRoll {
            self.kind = DirectorKind::None;
            self.question.clear();
            self.surface_fact.clear();
            self.reveal_condition.clear();
            self.visibility = DirectorVisibility::None;
            self.policy_basis.clear();
            self.options.clear();
            if self.reason.trim().is_empty() {
                self.reason = "No independent random variable was selected.".into();
            }
        }
        self
    }

    #[allow(clippy::too_many_lines)]
    pub fn validate(&self, max_options: usize, ambient_check_due: bool) -> crate::Result<()> {
        match self.outcome {
            DirectorOutcome::NoRoll => {
                if self.kind != DirectorKind::None
                    || self.visibility != DirectorVisibility::None
                    || !self.question.is_empty()
                    || !self.surface_fact.is_empty()
                    || !self.reveal_condition.is_empty()
                    || !self.policy_basis.is_empty()
                    || !self.options.is_empty()
                {
                    return Err(crate::Error::InvalidModelOutput(
                        "director no_roll must use kind/visibility none and no options".into(),
                    ));
                }
                if self.reason.trim().is_empty() {
                    return Err(crate::Error::InvalidModelOutput(
                        "director no_roll requires a reason".into(),
                    ));
                }
                return Ok(());
            }
            DirectorOutcome::Roll => {}
        }
        if self.kind == DirectorKind::None {
            return Err(crate::Error::InvalidModelOutput(
                "director roll must have a concrete kind".into(),
            ));
        }
        if self.visibility == DirectorVisibility::None {
            return Err(crate::Error::InvalidModelOutput(
                "director roll must declare result visibility".into(),
            ));
        }
        if self.question.trim().is_empty() || self.reason.trim().is_empty() {
            return Err(crate::Error::InvalidModelOutput(
                "director roll requires a question and reason".into(),
            ));
        }
        if !(2..=max_options).contains(&self.options.len()) {
            return Err(crate::Error::InvalidModelOutput(format!(
                "director roll must contain 2 to {max_options} options"
            )));
        }
        let mut ids = std::collections::HashSet::new();
        let mut total = 0_u32;
        let mut extraordinary = 0_u32;
        for option in &self.options {
            if option.id.trim().is_empty()
                || option.fact.trim().is_empty()
                || option.weight == 0
                || !ids.insert(option.id.as_str())
            {
                return Err(crate::Error::InvalidModelOutput(
                    "director options require unique nonempty ids/facts and positive weights"
                        .into(),
                ));
            }
            total = total.checked_add(option.weight).ok_or_else(|| {
                crate::Error::InvalidModelOutput("director option weights overflow".into())
            })?;
            if option.family == DirectorOptionFamily::NewExtraordinary {
                extraordinary += option.weight;
            }
        }
        if total != 100 {
            return Err(crate::Error::InvalidModelOutput(format!(
                "director option weights must total 100, got {total}"
            )));
        }
        if extraordinary > 5 {
            return Err(crate::Error::InvalidModelOutput(format!(
                "director new_extraordinary weight must not exceed 5, got {extraordinary}"
            )));
        }
        if self.kind == DirectorKind::HiddenFact
            && (self.surface_fact.trim().is_empty()
                || self.reveal_condition.trim().is_empty()
                || self.visibility != DirectorVisibility::HiddenUntilReveal)
        {
            return Err(crate::Error::InvalidModelOutput(
                "director hidden_fact requires surface_fact, reveal_condition, and hidden visibility"
                    .into(),
            ));
        }
        if self.kind == DirectorKind::BehaviorChoice {
            let valid_visibility = match self.visibility {
                DirectorVisibility::PublicImmediately => self.reveal_condition == "immediate",
                DirectorVisibility::HiddenUntilReveal => {
                    !self.surface_fact.trim().is_empty()
                        && !self.reveal_condition.trim().is_empty()
                        && self.reveal_condition != "immediate"
                }
                DirectorVisibility::None => false,
            };
            if !valid_visibility {
                return Err(crate::Error::InvalidModelOutput(
                    "director behavior_choice requires immediate public visibility or a concrete hidden reveal condition"
                        .into(),
                ));
            }
        }
        if self.kind == DirectorKind::AmbientEvent {
            if !ambient_check_due {
                return Err(crate::Error::InvalidModelOutput(
                    "director proposed ambient_event before the runtime gate was due".into(),
                ));
            }
            let no_change = self
                .options
                .iter()
                .find(|option| option.id == "no_material_change")
                .ok_or_else(|| {
                    crate::Error::InvalidModelOutput(
                        "director ambient_event requires no_material_change option".into(),
                    )
                })?;
            let actual_weight = 100_u32.saturating_sub(no_change.weight);
            if !(55..=75).contains(&actual_weight) {
                return Err(crate::Error::InvalidModelOutput(format!(
                    "director ambient event weight must be 55 to 75, got {actual_weight}"
                )));
            }
            if self
                .options
                .iter()
                .filter(|option| option.id != "no_material_change")
                .count()
                < 2
            {
                return Err(crate::Error::InvalidModelOutput(
                    "director ambient_event requires at least two actual event options".into(),
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DirectorDecision {
    pub id: String,
    pub session_id: String,
    pub request_id: String,
    pub attempt_id: String,
    pub linked_turn_id: Option<String>,
    pub result: DirectorResult,
    pub raw_roll: Option<u32>,
    pub selected_option_id: Option<String>,
    pub selected_fact: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DirectorFact {
    pub decision_id: String,
    pub turn_id: String,
    pub kind: DirectorKind,
    pub question: String,
    pub fact: String,
    pub visibility: DirectorVisibility,
    pub reveal_condition: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    /// Provider-reported total output, including hidden reasoning tokens.
    pub output_tokens: u64,
    /// Output tokens represented by the returned candidate/text rather than hidden reasoning.
    #[serde(default)]
    pub visible_output_tokens: u64,
    /// Hidden reasoning/thinking tokens reported by the provider.
    #[serde(default)]
    pub reasoning_tokens: u64,
    pub total_tokens: u64,
}

impl Usage {
    pub const ZERO: Self = Self {
        input_tokens: 0,
        cached_input_tokens: 0,
        output_tokens: 0,
        visible_output_tokens: 0,
        reasoning_tokens: 0,
        total_tokens: 0,
    };
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub player_character: String,
    pub scene_id: Option<String>,
    pub parent_session_id: Option<String>,
    pub parent_session_last_turn_id: Option<String>,
    pub last_turn_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Scene {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArchivedTurn {
    pub id: String,
    pub session_id: String,
    pub parent_turn_id: Option<String>,
    pub request_id: String,
    pub turn_sequence: u64,
    pub user_input: String,
    pub end_time: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NarrativeOutput {
    pub turn_id: String,
    pub narrative: String,
    pub options: Vec<SuggestedOption>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptTurn {
    pub turn: ArchivedTurn,
    pub narrative: String,
}

#[derive(Debug, Clone)]
pub struct ContextDraft {
    pub session: Session,
    pub current_time: String,
    pub scene_context: String,
    pub transcript: Vec<TranscriptTurn>,
    pub character_canon: String,
    pub director_facts: Vec<DirectorFact>,
}

#[derive(Debug, Clone)]
pub struct PendingTurn {
    pub turn_id: String,
    pub request_id: String,
    pub session_id: String,
    pub parent_turn_id: Option<String>,
    pub turn_sequence: u64,
    pub user_input: String,
    pub end_time: String,
    pub result: TurnDraft,
    pub usage: Vec<Usage>,
    pub attempt_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletedTurn {
    pub turn_id: String,
    pub request_id: String,
    pub narrative: String,
    pub options: Vec<SuggestedOption>,
    pub end_time: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GenerationAttempt {
    pub id: String,
    pub session_id: String,
    pub request_id: String,
    pub parent_turn_id: Option<String>,
    pub status: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GenerationStage {
    pub attempt_id: String,
    pub stage_index: u32,
    pub stage: String,
    pub provider: String,
    pub model: String,
    pub output: String,
    pub usage: Usage,
    pub duration_ms: u64,
    pub request_attempts: u32,
    pub retry_wait_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WriterCache {
    pub session_id: String,
    pub model: String,
    pub fingerprint: String,
    pub anchor_turn_id: Option<String>,
    pub cache_name: String,
    pub expires_at: String,
    pub cached_tokens: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_from_old_records_defaults_new_output_details() {
        let usage: Usage = serde_json::from_str(
            r#"{
                "input_tokens": 10,
                "cached_input_tokens": 5,
                "output_tokens": 4,
                "total_tokens": 14
            }"#,
        )
        .unwrap();

        assert_eq!(usage.output_tokens, 4);
        assert_eq!(usage.visible_output_tokens, 0);
        assert_eq!(usage.reasoning_tokens, 0);
    }

    #[test]
    fn writer_schema_explains_story_time_elapsed() {
        let schema = serde_json::to_value(schemars::schema_for!(WriterResult)).unwrap();
        let description = schema["properties"]["elapsed_minutes"]["description"]
            .as_str()
            .unwrap();
        assert!(description.contains("真实经过的分钟数"));
        assert!(description.contains("不是按对白数量估算"));
        assert!(description.contains("吃完"));
    }

    #[test]
    fn writer_rejects_player_blocks_and_disabled_options() {
        let mut result = TurnDraft {
            elapsed_minutes: 1,
            narrative: "巧克力：主人，欢迎回来！".into(),
            options: Vec::new(),
        };
        result.validate(false, "嘉祥").unwrap();
        result.narrative = "嘉祥：我回来了。".into();
        assert!(result.validate(false, "嘉祥").is_err());
        result.narrative = "巧克力：主人。".into();
        result.options.push(SuggestedOption {
            label: "回应".into(),
            input: "嘉祥：我回来了。".into(),
        });
        assert!(result.validate(false, "嘉祥").is_err());
        result.validate(true, "嘉祥").unwrap();
    }

    #[test]
    fn director_validates_weights_and_ambient_gate() {
        let mut result = DirectorResult {
            outcome: DirectorOutcome::Roll,
            kind: DirectorKind::AmbientEvent,
            question: "环境是否变化".into(),
            surface_fact: "众人在露天休息区".into(),
            reveal_condition: "immediate".into(),
            visibility: DirectorVisibility::PublicImmediately,
            policy_basis: vec!["D5".into()],
            reason: "环境检查到期".into(),
            options: vec![
                DirectorOption {
                    id: "no_material_change".into(),
                    fact: "环境没有实质变化".into(),
                    family: DirectorOptionFamily::Ordinary,
                    weight: 35,
                },
                DirectorOption {
                    id: "coin".into(),
                    fact: "退币口滚出一枚硬币".into(),
                    family: DirectorOptionFamily::Ordinary,
                    weight: 35,
                },
                DirectorOption {
                    id: "balloon".into(),
                    fact: "一只气球飘进休息区".into(),
                    family: DirectorOptionFamily::Ordinary,
                    weight: 30,
                },
            ],
        };
        assert!(result.validate(5, true).is_ok());
        assert!(result.validate(5, false).is_err());
        result.options[2].weight = 29;
        assert!(result.validate(5, true).is_err());
    }

    #[test]
    fn director_normalizes_inert_no_roll_metadata() {
        let result = DirectorResult {
            outcome: DirectorOutcome::NoRoll,
            kind: DirectorKind::AmbientEvent,
            question: "是否发生环境事件".into(),
            surface_fact: "雨仍在下".into(),
            reveal_condition: "immediate".into(),
            visibility: DirectorVisibility::PublicImmediately,
            policy_basis: vec!["D5".into()],
            reason: String::new(),
            options: vec![DirectorOption {
                id: "unused".into(),
                fact: "不会采用".into(),
                family: DirectorOptionFamily::Ordinary,
                weight: 100,
            }],
        }
        .normalized();

        assert_eq!(
            result,
            DirectorResult::no_roll("No independent random variable was selected.")
        );
        assert!(result.validate(5, true).is_ok());
    }

    #[test]
    fn director_behavior_choice_accepts_public_or_deferred_visibility() {
        let mut result = DirectorResult {
            outcome: DirectorOutcome::Roll,
            kind: DirectorKind::BehaviorChoice,
            question: "时雨在跳过的夜间为早餐做了哪种准备？".into(),
            surface_fact: "剧情从夜间直接跳到次日清晨。".into(),
            reveal_condition: "immediate".into(),
            visibility: DirectorVisibility::PublicImmediately,
            policy_basis: vec!["D6".into()],
            reason: "多种局部行为都符合时雨的人格，且会改变早餐状态。".into(),
            options: vec![
                DirectorOption {
                    id: "full_breakfast".into(),
                    fact: "时雨昨晚准备了需要冷藏发酵的早餐面团。".into(),
                    family: DirectorOptionFamily::Ordinary,
                    weight: 45,
                },
                DirectorOption {
                    id: "simple_breakfast".into(),
                    fact: "时雨昨晚没有额外备餐，今早准备简单早餐。".into(),
                    family: DirectorOptionFamily::Ordinary,
                    weight: 55,
                },
            ],
        };
        assert!(result.validate(5, false).is_ok());
        result.reveal_condition = "当时雨把早餐端上桌时".into();
        result.visibility = DirectorVisibility::HiddenUntilReveal;
        assert!(result.validate(5, false).is_ok());
        result.reveal_condition = "immediate".into();
        assert!(result.validate(5, false).is_err());
    }

    #[test]
    fn writer_decodes_double_escaped_line_breaks() {
        let draft: TurnDraft = WriterResult {
            elapsed_minutes: 1,
            narrative: "巧克力：第一句。\\n\\n香草：第二句。".into(),
        }
        .into();
        assert_eq!(draft.narrative, "巧克力：第一句。\n\n香草：第二句。");

        let draft: TurnDraft = WriterResultWithOptions {
            elapsed_minutes: 1,
            narrative: "巧克力：第一句。\\r\\n香草：第二句。".into(),
            options: vec![SuggestedOption {
                label: "回应".into(),
                input: "嘉祥：第一句。\\n嘉祥：第二句。".into(),
            }],
        }
        .into();
        assert_eq!(draft.narrative, "巧克力：第一句。\n香草：第二句。");
        assert_eq!(draft.options[0].input, "嘉祥：第一句。\n嘉祥：第二句。");
    }
}
