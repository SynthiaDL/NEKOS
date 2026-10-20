//! Writer and reviewer response contracts and decoding into narrative drafts.
use crate::domain::narrative::{SuggestedOption, TurnDraft};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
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

fn normalize_writer_text(value: &str) -> String {
    value.replace("\\r\\n", "\n").replace("\\n", "\n")
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AuditResult {
    #[serde(default)]
    pub proposal_rejections: Vec<crate::domain::proposal_feedback::ProposalRejection>,
    pub requires_revision: bool,
    pub review: String,
    #[serde(default)]
    pub elapsed_minutes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_style: Option<crate::domain::voice_monitor::Assessment>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct VerificationResult {
    #[serde(default)]
    pub proposal_rejections: Vec<crate::domain::proposal_feedback::ProposalRejection>,
    pub passed: bool,
    pub review: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::Usage;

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
