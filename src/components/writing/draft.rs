//! Narrative drafts and player-agency rules.
/// Text following a named speaker at the start of a dialogue line.
pub(crate) fn dialogue_text<'a>(line: &'a str, actor: &str) -> Option<&'a str> {
    let (speaker, utterance) = crate::components::prompt::split_dialogue_line(line)?;
    (speaker == actor.trim()).then_some(utterance)
}

use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TurnDraft {
    #[serde(default, skip_serializing_if = "is_zero")]
    pub elapsed_minutes: u32,
    pub narrative: String,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's skip_serializing_if requires a reference.
fn is_zero(value: &u32) -> bool {
    *value == 0
}

impl TurnDraft {
    pub fn to_prompt_json(&self) -> String {
        serde_json::to_string_pretty(&serde_json::json!({
            "narrative": self.narrative,
        }))
        .expect("turn draft is serializable")
    }

    pub fn validate(&self, player_character: &str) -> crate::components::error::Result<()> {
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
            };
            assert!(draft.validate("嘉祥").is_err(), "{forbidden}");
        }
        let allowed = TurnDraft {
            elapsed_minutes: 0,
            narrative: "巧克力：嘉祥，欢迎回来！\n嘉祥身边的空气暖烘烘的。".into(),
        };
        assert!(allowed.validate("嘉祥").is_ok());
    }
}
