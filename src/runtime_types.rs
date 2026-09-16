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
    #[serde(default)]
    pub elapsed_minutes: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct VerificationResult {
    pub passed: bool,
    pub review: String,
    #[serde(default)]
    pub elapsed_minutes: u32,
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
    ExternalContingency,
    RelationshipInitiative,
    // Legacy values retained so existing session records remain readable.
    #[schemars(skip)]
    BehaviorChoice,
    #[schemars(skip)]
    AmbientEvent,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DirectorResolution {
    None,
    WeightedChoice,
    UniformPermutation,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DirectorVisibility {
    None,
    PublicImmediately,
    HiddenUntilReveal,
    Progressive,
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
pub struct DirectorPermutationItem {
    pub id: String,
    pub fact: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DirectorResult {
    pub outcome: DirectorOutcome,
    pub kind: DirectorKind,
    #[serde(default = "default_director_resolution")]
    #[schemars(required)]
    pub resolution: DirectorResolution,
    pub question: String,
    pub surface_fact: String,
    pub reveal_condition: String,
    pub visibility: DirectorVisibility,
    #[serde(default)]
    #[schemars(required)]
    pub known_by: Vec<String>,
    pub policy_basis: Vec<String>,
    pub reason: String,
    pub options: Vec<DirectorOption>,
    #[serde(default)]
    #[schemars(required)]
    pub permutation_items: Vec<DirectorPermutationItem>,
    #[serde(default)]
    #[schemars(required)]
    pub permutation_length: u32,
}

fn default_director_resolution() -> DirectorResolution {
    DirectorResolution::WeightedChoice
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DirectorPlan {
    pub contingency: DirectorResult,
    pub relationship_initiative: DirectorResult,
}

impl DirectorResult {
    pub fn no_roll(reason: impl Into<String>) -> Self {
        Self {
            outcome: DirectorOutcome::NoRoll,
            kind: DirectorKind::None,
            resolution: DirectorResolution::None,
            question: String::new(),
            surface_fact: String::new(),
            reveal_condition: String::new(),
            visibility: DirectorVisibility::None,
            known_by: Vec::new(),
            policy_basis: Vec::new(),
            reason: reason.into(),
            options: Vec::new(),
            permutation_items: Vec::new(),
            permutation_length: 0,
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
            self.resolution = DirectorResolution::None;
            self.question.clear();
            self.surface_fact.clear();
            self.reveal_condition.clear();
            self.visibility = DirectorVisibility::None;
            self.known_by.clear();
            self.policy_basis.clear();
            self.options.clear();
            self.permutation_items.clear();
            self.permutation_length = 0;
            if self.reason.trim().is_empty() {
                self.reason = "No independent random variable was selected.".into();
            }
        }
        self
    }

    pub fn validate(&self, max_options: usize) -> crate::Result<()> {
        match self.outcome {
            DirectorOutcome::NoRoll => {
                if self.kind != DirectorKind::None
                    || self.visibility != DirectorVisibility::None
                    || self.resolution != DirectorResolution::None
                    || !self.question.is_empty()
                    || !self.surface_fact.is_empty()
                    || !self.reveal_condition.is_empty()
                    || !self.policy_basis.is_empty()
                    || !self.options.is_empty()
                    || !self.known_by.is_empty()
                    || !self.permutation_items.is_empty()
                    || self.permutation_length != 0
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
        if self.resolution == DirectorResolution::None {
            return Err(crate::Error::InvalidModelOutput(
                "director roll must have a concrete resolution".into(),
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
        if self.visibility == DirectorVisibility::PublicImmediately
            && self.reveal_condition != "immediate"
        {
            return Err(crate::Error::InvalidModelOutput(
                "an immediately public director result requires reveal_condition=immediate".into(),
            ));
        }
        if matches!(
            self.visibility,
            DirectorVisibility::HiddenUntilReveal | DirectorVisibility::Progressive
        ) && (self.surface_fact.trim().is_empty() || self.reveal_condition.trim().is_empty())
        {
            return Err(crate::Error::InvalidModelOutput(
                "a hidden or progressive director result requires surface_fact and reveal_condition"
                    .into(),
            ));
        }
        match self.resolution {
            DirectorResolution::None => unreachable!(),
            DirectorResolution::WeightedChoice => self.validate_weighted(max_options)?,
            DirectorResolution::UniformPermutation => self.validate_permutation(max_options)?,
        }
        Ok(())
    }

    fn validate_weighted(&self, max_options: usize) -> crate::Result<()> {
        if !(2..=max_options).contains(&self.options.len())
            || !self.permutation_items.is_empty()
            || self.permutation_length != 0
        {
            return Err(crate::Error::InvalidModelOutput(format!(
                "weighted director roll requires 2 to {max_options} options and no permutation fields"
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
        Ok(())
    }

    fn validate_permutation(&self, max_options: usize) -> crate::Result<()> {
        if !self.options.is_empty()
            || !(2..=max_options).contains(&self.permutation_items.len())
            || self.permutation_length < 2
            || usize::try_from(self.permutation_length).unwrap_or(usize::MAX)
                > self.permutation_items.len()
        {
            return Err(crate::Error::InvalidModelOutput(
                "uniform permutation requires 2..=max items, a length within the item count, and no weighted options"
                    .into(),
            ));
        }
        let mut ids = std::collections::HashSet::new();
        if self.permutation_items.iter().any(|item| {
            item.id.trim().is_empty()
                || item.fact.trim().is_empty()
                || !ids.insert(item.id.as_str())
        }) {
            return Err(crate::Error::InvalidModelOutput(
                "director permutation items require unique nonempty ids and facts".into(),
            ));
        }
        Ok(())
    }
}

impl DirectorPlan {
    #[must_use]
    pub fn no_roll(reason: impl Into<String>) -> Self {
        let reason = reason.into();
        Self {
            contingency: DirectorResult::no_roll(reason.clone()),
            relationship_initiative: DirectorResult::no_roll(reason),
        }
    }

    #[must_use]
    pub fn normalized(mut self) -> Self {
        self.contingency = self.contingency.normalized();
        self.relationship_initiative = self.relationship_initiative.normalized();
        self
    }

    pub fn validate(&self, max_options: usize) -> crate::Result<()> {
        self.contingency.validate(max_options)?;
        self.relationship_initiative.validate(max_options)?;
        if self.contingency.outcome == DirectorOutcome::Roll
            && !matches!(
                self.contingency.kind,
                DirectorKind::RandomMechanism
                    | DirectorKind::ActionResolution
                    | DirectorKind::HiddenFact
                    | DirectorKind::ExternalContingency
            )
        {
            return Err(crate::Error::InvalidModelOutput(
                "contingency lane used a non-contingency kind".into(),
            ));
        }
        if self.relationship_initiative.outcome == DirectorOutcome::Roll
            && (self.relationship_initiative.kind != DirectorKind::RelationshipInitiative
                || self.relationship_initiative.resolution != DirectorResolution::WeightedChoice
                || self.relationship_initiative.visibility != DirectorVisibility::PublicImmediately
                || !self.relationship_initiative.surface_fact.is_empty()
                || !self.relationship_initiative.known_by.is_empty()
                || !self
                    .relationship_initiative
                    .options
                    .iter()
                    .any(|option| option.id == "no_new_intent")
                || self
                    .relationship_initiative
                    .options
                    .iter()
                    .filter(|option| option.id != "no_new_intent")
                    .count()
                    < 2)
        {
            return Err(crate::Error::InvalidModelOutput(
                "relationship initiative requires an immediate weighted choice containing no_new_intent and at least two actual intents"
                    .into(),
            ));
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
    #[serde(default)]
    pub known_by: Vec<String>,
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
    fn director_validates_weighted_relationship_lane() {
        let mut result = DirectorResult {
            outcome: DirectorOutcome::Roll,
            kind: DirectorKind::RelationshipInitiative,
            resolution: DirectorResolution::WeightedChoice,
            question: "是否形成新的关系意图".into(),
            surface_fact: String::new(),
            reveal_condition: "immediate".into(),
            visibility: DirectorVisibility::PublicImmediately,
            known_by: Vec::new(),
            policy_basis: Vec::new(),
            reason: "当前存在具体关系机会".into(),
            options: vec![
                DirectorOption {
                    id: "no_new_intent".into(),
                    fact: "本轮不额外注入新关系意图".into(),
                    family: DirectorOptionFamily::Ordinary,
                    weight: 35,
                },
                DirectorOption {
                    id: "maple_tea".into(),
                    fact: "枫决定邀请嘉祥稍后一起品茶".into(),
                    family: DirectorOptionFamily::Ordinary,
                    weight: 35,
                },
                DirectorOption {
                    id: "azuki_talk".into(),
                    fact: "红豆决定稍后单独找嘉祥谈床铺安排".into(),
                    family: DirectorOptionFamily::Ordinary,
                    weight: 30,
                },
            ],
            permutation_items: Vec::new(),
            permutation_length: 0,
        };
        let plan = DirectorPlan {
            contingency: DirectorResult::no_roll("没有未定外部结果"),
            relationship_initiative: result.clone(),
        };
        assert!(plan.validate(5).is_ok());
        result.options[1].weight = 34;
        assert!(result.validate(5).is_err());
    }

    #[test]
    fn director_normalizes_inert_no_roll_metadata() {
        let result = DirectorResult {
            outcome: DirectorOutcome::NoRoll,
            kind: DirectorKind::AmbientEvent,
            resolution: DirectorResolution::WeightedChoice,
            question: "是否发生环境事件".into(),
            surface_fact: "雨仍在下".into(),
            reveal_condition: "immediate".into(),
            visibility: DirectorVisibility::PublicImmediately,
            known_by: vec!["时雨".into()],
            policy_basis: vec!["D5".into()],
            reason: String::new(),
            options: vec![DirectorOption {
                id: "unused".into(),
                fact: "不会采用".into(),
                family: DirectorOptionFamily::Ordinary,
                weight: 100,
            }],
            permutation_items: vec![DirectorPermutationItem {
                id: "unused".into(),
                fact: "不会采用".into(),
            }],
            permutation_length: 1,
        }
        .normalized();

        assert_eq!(
            result,
            DirectorResult::no_roll("No independent random variable was selected.")
        );
        assert!(result.validate(5).is_ok());
    }

    #[test]
    fn director_accepts_fixed_length_uniform_permutation() {
        let result = DirectorResult {
            outcome: DirectorOutcome::Roll,
            kind: DirectorKind::RandomMechanism,
            resolution: DirectorResolution::UniformPermutation,
            question: "三人的抽签顺序是什么？".into(),
            surface_fact: "三支外观相同的签已经混合。".into(),
            reveal_condition: "每抽出一支签便揭晓排列中的下一项".into(),
            visibility: DirectorVisibility::Progressive,
            known_by: Vec::new(),
            policy_basis: Vec::new(),
            reason: "完整顺序应一次固定".into(),
            options: Vec::new(),
            permutation_items: vec![
                DirectorPermutationItem {
                    id: "azuki".into(),
                    fact: "红豆".into(),
                },
                DirectorPermutationItem {
                    id: "maple".into(),
                    fact: "枫".into(),
                },
                DirectorPermutationItem {
                    id: "coconut".into(),
                    fact: "椰子".into(),
                },
            ],
            permutation_length: 2,
        };
        let plan = DirectorPlan {
            contingency: result,
            relationship_initiative: DirectorResult::no_roll("没有关系机会"),
        };
        assert!(plan.validate(5).is_ok());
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
