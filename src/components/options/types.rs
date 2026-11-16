//! Advisory option contracts and strict player-agency / single-line validation.
use crate::components::{
    error::{Error, Result},
    prompt::split_dialogue_line,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SuggestedOption {
    pub input: String,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct OptionSet {
    pub options: Vec<SuggestedOption>,
}

impl OptionSet {
    pub fn validate(&self, option_count: usize, player_character: &str) -> Result<()> {
        let player = player_character.trim();
        if player.is_empty() {
            return Err(Error::MissingPlayerCharacter);
        }
        if self.options.len() != option_count {
            return Err(Error::InvalidModelOutput(format!(
                "options count mismatch: expected {option_count}, got {}",
                self.options.len()
            )));
        }

        let player_prefix = format!("{player}：");
        let mut seen = BTreeSet::new();

        for (index, option) in self.options.iter().enumerate() {
            if option.input.contains(['\r', '\n']) {
                return Err(Error::InvalidModelOutput(format!(
                    "options[{index}].input must be a single line without \\r or \\n"
                )));
            }
            let input = option.input.trim();
            if input.is_empty() {
                return Err(Error::InvalidModelOutput(format!(
                    "options[{index}].input must not be empty"
                )));
            }
            if input.starts_with(':') {
                return Err(Error::InvalidModelOutput(format!(
                    "options[{index}].input must not start with ':'"
                )));
            }
            if !seen.insert(input) {
                return Err(Error::InvalidModelOutput(format!(
                    "options[{index}].input duplicates another option"
                )));
            }

            if let Some((speaker, _)) = split_dialogue_line(input)
                && speaker != player
            {
                return Err(Error::InvalidModelOutput(format!(
                    "options[{index}].input speaks as {speaker:?} instead of player {player:?}"
                )));
            }

            let is_pure_action = if let Some(inner) =
                input.strip_prefix('[').and_then(|s| s.strip_suffix(']'))
            {
                !inner.trim().is_empty()
                    && !inner.contains(['[', ']'])
                    && split_dialogue_line(inner).is_none()
                    && split_dialogue_line(input).is_none()
            } else {
                false
            };

            let is_player_dialogue = input
                .strip_prefix(&player_prefix)
                .is_some_and(|utterance| !utterance.trim().is_empty());

            if !is_pure_action && !is_player_dialogue {
                return Err(Error::InvalidModelOutput(format!(
                    "options[{index}].input must be either `[action]` or `{player}：...`"
                )));
            }

            if let Some(note) = &option.note {
                if note.contains(['\r', '\n']) {
                    return Err(Error::InvalidModelOutput(format!(
                        "options[{index}].note must be a single line without \\r or \\n"
                    )));
                }
                if note.trim().is_empty() {
                    return Err(Error::InvalidModelOutput(format!(
                        "options[{index}].note must be null or non-empty"
                    )));
                }
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opt(input: &str, note: Option<&str>) -> SuggestedOption {
        SuggestedOption {
            input: input.into(),
            note: note.map(str::to_owned),
        }
    }

    #[test]
    fn accepts_valid_player_dialogue_action_block_and_optional_note() {
        let set = OptionSet {
            options: vec![
                opt(
                    "嘉祥：*伸手探了探烤盘边沿的热度*先把炉温降十度，免得外层提前上色。",
                    Some("海绵蛋糕烤制初期炉温过高会导致表面结皮而内部未熟。"),
                ),
                opt("嘉祥：香草，帮我拿一下温度计。", None),
                opt("[走进厨房查看发酵箱湿度表]", None),
            ],
        };
        set.validate(3, "嘉祥").unwrap();
        set.validate(3, "  嘉祥  ").unwrap();
    }

    #[test]
    fn rejects_wrong_count_duplicates_multiline_command_prefix_and_blank_notes() {
        let valid = vec![
            opt("嘉祥：第一句。", None),
            opt("嘉祥：第二句。", Some("说明")),
        ];
        assert!(
            OptionSet {
                options: valid.clone()
            }
            .validate(3, "嘉祥")
            .is_err()
        );

        let dup = OptionSet {
            options: vec![
                opt("嘉祥：第一句。", None),
                opt("  嘉祥：第一句。  ", None),
            ],
        };
        assert!(dup.validate(2, "嘉祥").is_err());

        for bad_input in [
            "",
            "   ",
            ":choose 1",
            "  :help",
            "嘉祥：第一行\n第二行",
            "嘉祥：第一行\r第二行",
            "嘉祥：单行\n",
            "巧克力：主人早安！",
            "  巧克力 ：主人早安！",
            "嘉祥:用半角冒号",
            "嘉祥 ：冒号前有空格",
            "嘉祥：",
            "嘉祥：   ",
            "随便说句话",
            "[]",
            "[   ]",
            "[嘉祥：括在方括号里的对白]",
            "[巧克力：对白]",
            "[动作一] 巧克力：你好 [动作二]",
            "[第一个动作][第二个动作]",
        ] {
            let set = OptionSet {
                options: vec![opt(bad_input, None)],
            };
            assert!(
                set.validate(1, "嘉祥").is_err(),
                "expected rejection for input {bad_input:?}"
            );
        }

        for bad_note in ["", "   ", "第一行\n第二行", "第一行\r\n第二行"] {
            let set = OptionSet {
                options: vec![opt("嘉祥：你好。", Some(bad_note))],
            };
            assert!(
                set.validate(1, "嘉祥").is_err(),
                "expected rejection for note {bad_note:?}"
            );
        }
    }

    #[test]
    fn wire_rejects_unknown_fields() {
        for extra in ["label", "situation", "kind"] {
            assert!(
                serde_json::from_value::<SuggestedOption>(serde_json::json!({
                    extra: "旧字段",
                    "input": "嘉祥：你好。",
                    "note": null
                }))
                .is_err(),
                "expected rejection for unknown field {extra}"
            );
        }
    }
}
