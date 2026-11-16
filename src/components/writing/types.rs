//! Writer response contracts and decoding into narrative drafts.
use crate::components::writing::TurnDraft;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WriterResult {
    pub narrative: String,
}

impl From<WriterResult> for TurnDraft {
    fn from(value: WriterResult) -> Self {
        Self {
            elapsed_minutes: 0,
            narrative: normalize_writer_text(value.narrative),
        }
    }
}

fn normalize_writer_text(value: String) -> String {
    let value = if value.contains("\\r\\n") {
        value.replace("\\r\\n", "\n")
    } else {
        value
    };
    if value.contains("\\n") {
        value.replace("\\n", "\n")
    } else {
        value
    }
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
            };
            assert!(draft.validate("嘉祥").is_err());
        }
        let draft = TurnDraft {
            elapsed_minutes: 0,
            narrative: "香草:正常。\n巧克力：正常。".into(),
        };
        draft.validate("嘉祥").unwrap();
    }

    #[test]
    fn writer_schema_leaves_story_time_to_corrector() {
        let schema = serde_json::to_value(schemars::schema_for!(WriterResult)).unwrap();
        assert!(schema["properties"].get("elapsed_minutes").is_none());
        assert!(schema["properties"].get("options").is_none());
    }

    #[test]
    fn writer_rejects_player_blocks() {
        let mut result = TurnDraft {
            elapsed_minutes: 1,
            narrative: "巧克力：主人，欢迎回来！".into(),
        };
        result.validate("嘉祥").unwrap();
        result.narrative = "嘉祥：我回来了。".into();
        assert!(result.validate("嘉祥").is_err());
    }

    #[test]
    fn writer_keeps_owned_text_when_no_escaped_newlines_need_normalizing() {
        let narrative = String::from("香草：真实换行。\n巧克力：保留文字 \\r 与引号。");
        let narrative_buffer = narrative.as_ptr();
        let draft: TurnDraft = WriterResult { narrative }.into();
        assert_eq!(draft.narrative.as_ptr(), narrative_buffer);
    }

    #[test]
    fn writer_normalization_preserves_sequential_replacement_semantics() {
        for (text, expected) in [
            ("", ""),
            ("\\r\\n", "\n"),
            ("\\n", "\n"),
            ("\\r\\r\\n", "\\r\n"),
            ("\\\\r\\n", "\\\n"),
            ("\\r\n\\n", "\\r\n\n"),
            ("真实\n换行\r\n与\\n转义", "真实\n换行\r\n与\n转义"),
        ] {
            assert_eq!(normalize_writer_text(text.into()), expected);
        }
    }

    #[test]
    fn writer_decodes_double_escaped_line_breaks() {
        let draft: TurnDraft = WriterResult {
            narrative: "巧克力：第一句。\\n\\n香草：第二句。".into(),
        }
        .into();
        assert_eq!(draft.narrative, "巧克力：第一句。\n\n香草：第二句。");

        let draft: TurnDraft = WriterResult {
            narrative: "巧克力：第一句。\\r\\n香草：第二句。".into(),
        }
        .into();
        assert_eq!(draft.narrative, "巧克力：第一句。\n香草：第二句。");
    }
}
