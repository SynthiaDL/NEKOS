/// Text following a named speaker at the start of a dialogue line.
pub(crate) fn dialogue_text<'a>(line: &'a str, actor: &str) -> Option<&'a str> {
    line.trim_start()
        .strip_prefix(actor)?
        .strip_prefix(['：', ':'])
}

use crate::llm::ModelContent;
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
    pub narrative: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WriterResultWithOptions {
    pub narrative: String,
    pub options: Vec<SuggestedOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TurnDraft {
    #[serde(default, skip_serializing_if = "is_zero")]
    pub elapsed_minutes: u32,
    pub narrative: String,
    #[serde(default)]
    pub options: Vec<SuggestedOption>,
}

impl From<WriterResult> for TurnDraft {
    fn from(value: WriterResult) -> Self {
        Self {
            elapsed_minutes: 0,
            narrative: normalize_writer_text(&value.narrative),
            options: Vec::new(),
        }
    }
}

impl From<WriterResultWithOptions> for TurnDraft {
    fn from(value: WriterResultWithOptions) -> Self {
        Self {
            elapsed_minutes: 0,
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

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's skip_serializing_if requires a reference.
fn is_zero(value: &u32) -> bool {
    *value == 0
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
            .any(|line| dialogue_text(line, player_character.trim()).is_some())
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
    #[serde(default)]
    pub proposal_rejections: Vec<crate::proposal_feedback::ProposalRejection>,
    pub requires_revision: bool,
    pub review: String,
    #[serde(default)]
    pub elapsed_minutes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_style: Option<crate::voice_monitor::Assessment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balance: Option<crate::balance::Recognition>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct VerificationResult {
    #[serde(default)]
    pub proposal_rejections: Vec<crate::proposal_feedback::ProposalRejection>,
    pub passed: bool,
    pub review: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    #[serde(default)]
    pub cache_write_input_tokens: u64,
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
        cache_write_input_tokens: 0,
        output_tokens: 0,
        visible_output_tokens: 0,
        reasoning_tokens: 0,
        total_tokens: 0,
    };
}

impl std::ops::AddAssign<&Self> for Usage {
    fn add_assign(&mut self, other: &Self) {
        self.input_tokens += other.input_tokens;
        self.cached_input_tokens += other.cached_input_tokens;
        self.cache_write_input_tokens += other.cache_write_input_tokens;
        self.output_tokens += other.output_tokens;
        self.visible_output_tokens += other.visible_output_tokens;
        self.reasoning_tokens += other.reasoning_tokens;
        self.total_tokens += other.total_tokens;
    }
}
impl<'a> std::iter::Sum<&'a Self> for Usage {
    fn sum<I: Iterator<Item = &'a Self>>(values: I) -> Self {
        values.fold(Self::ZERO, |mut total, value| {
            total += value;
            total
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub player_character: String,
    pub scene_id: Option<String>,
    pub parent_session_id: Option<String>,
    pub parent_session_last_turn_id: Option<String>,
    pub last_turn_id: Option<String>,
    pub context_revision: u64,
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
}

#[derive(Debug, Clone)]
pub struct PendingTurn {
    pub world_snapshot: Option<crate::world::WorldState>,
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
    pub writer_model: String,
    pub writer_response: ModelContent,
    pub context_revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CorrectorThread {
    pub id: i64,
    pub session_id: String,
    pub lane: String,
    pub thread_id: String,
    pub fingerprint: String,
    pub full_context: bool,
    pub last_synced_turn_id: Option<String>,
    pub state: String,
    pub pending_attempt_id: Option<String>,
    pub pending_turn_id: Option<String>,
    pub cold_seed_tokens: u64,
    pub last_input_tokens: u64,
    pub last_cached_input_tokens: u64,
    pub last_cache_write_input_tokens: u64,
    pub ewma_new_tokens: u64,
    pub usage_calls: u64,
    pub seed_input_chars: u64,
    pub ewma_growth_tokens: u64,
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
    fn player_dialogue_rejects_both_colons_and_preserves_npc_blocks() {
        for narrative in [
            "嘉祥：代替玩家发言。",
            "  嘉祥:代替玩家发言。",
            "香草：正常。\n嘉祥:越界。",
        ] {
            let draft = TurnDraft {
                elapsed_minutes: 0,
                narrative: narrative.into(),
                options: vec![],
            };
            assert!(draft.validate(false, "嘉祥").is_err());
        }
        let draft = TurnDraft {
            elapsed_minutes: 0,
            narrative: "香草:正常。\n巧克力：正常。".into(),
            options: vec![],
        };
        draft.validate(false, "嘉祥").unwrap();
    }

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
    fn writer_schema_leaves_story_time_to_corrector() {
        let schema = serde_json::to_value(schemars::schema_for!(WriterResult)).unwrap();
        assert!(schema["properties"].get("elapsed_minutes").is_none());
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
    fn writer_decodes_double_escaped_line_breaks() {
        let draft: TurnDraft = WriterResult {
            narrative: "巧克力：第一句。\\n\\n香草：第二句。".into(),
        }
        .into();
        assert_eq!(draft.narrative, "巧克力：第一句。\n\n香草：第二句。");

        let draft: TurnDraft = WriterResultWithOptions {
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
