//! Narrative drafts, suggested player actions and player-agency rules.
/// Text following a named speaker at the start of a dialogue line.
pub(crate) fn dialogue_text<'a>(line: &'a str, actor: &str) -> Option<&'a str> {
    let (speaker, utterance) = crate::components::prompt::split_dialogue_line(line)?;
    (speaker == actor.trim()).then_some(utterance)
}

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SuggestedOption {
    pub label: String,
    pub input: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TurnDraft {
    #[serde(default, skip_serializing_if = "is_zero")]
    pub elapsed_minutes: u32,
    pub narrative: String,
    #[serde(default)]
    pub options: Vec<SuggestedOption>,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's skip_serializing_if requires a reference.
fn is_zero(value: &u32) -> bool {
    *value == 0
}

impl TurnDraft {
    pub fn to_prompt_json(&self) -> String {
        serde_json::to_string_pretty(&serde_json::json!({
            "narrative": self.narrative,
            "options": self.options,
        }))
        .expect("turn draft is serializable")
    }

    pub fn validate(
        &self,
        suggested_options_enabled: bool,
        player_character: &str,
    ) -> crate::components::error::Result<()> {
        if self.narrative.trim().is_empty() {
            return Err(crate::components::error::Error::InvalidModelOutput(
                "writer narrative must not be empty".into(),
            ));
        }
        let forbidden = format!("{}：", player_character.trim());
        if self
            .narrative
            .lines()
            .any(|line| dialogue_text(line, player_character.trim()).is_some())
        {
            return Err(crate::components::error::Error::InvalidModelOutput(
                format!("writer generated a {forbidden} block"),
            ));
        }
        if !suggested_options_enabled && !self.options.is_empty() {
            return Err(crate::components::error::Error::InvalidModelOutput(
                "writer returned options while suggestions are disabled".into(),
            ));
        }
        if self
            .options
            .iter()
            .any(|option| option.label.trim().is_empty() || option.input.trim().is_empty())
        {
            return Err(crate::components::error::Error::InvalidModelOutput(
                "option labels and inputs must not be empty".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::TurnDraft;

    #[test]
    fn player_dialogue_prefix_is_rejected_even_with_whitespace_before_colon() {
        for forbidden in ["嘉祥：我来说。", "  嘉祥 ：我来说。", "嘉祥 : 我来说。"]
        {
            let draft = TurnDraft {
                elapsed_minutes: 0,
                narrative: forbidden.into(),
                options: vec![],
            };
            assert!(draft.validate(false, "嘉祥").is_err(), "{forbidden}");
        }
        let allowed = TurnDraft {
            elapsed_minutes: 0,
            narrative: "巧克力：嘉祥，欢迎回来！\n嘉祥身边的空气暖烘烘的。".into(),
            options: vec![],
        };
        assert!(allowed.validate(false, "嘉祥").is_ok());
    }
}
