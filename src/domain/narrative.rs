//! Narrative drafts, suggested player actions and player-agency rules.
/// Text following a named speaker at the start of a dialogue line.
pub(crate) fn dialogue_text<'a>(line: &'a str, actor: &str) -> Option<&'a str> {
    line.trim_start()
        .strip_prefix(actor)?
        .strip_prefix(['：', ':'])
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
    pub fn validate(
        &self,
        options_enabled: bool,
        player_character: &str,
    ) -> crate::domain::Result<()> {
        if self.narrative.trim().is_empty() {
            return Err(crate::domain::Error::InvalidModelOutput(
                "writer narrative must not be empty".into(),
            ));
        }
        let forbidden = format!("{}：", player_character.trim());
        if self
            .narrative
            .lines()
            .any(|line| dialogue_text(line, player_character.trim()).is_some())
        {
            return Err(crate::domain::Error::InvalidModelOutput(format!(
                "writer generated a {forbidden} block"
            )));
        }
        if !options_enabled && !self.options.is_empty() {
            return Err(crate::domain::Error::InvalidModelOutput(
                "writer returned options while suggestions are disabled".into(),
            ));
        }
        if self
            .options
            .iter()
            .any(|option| option.label.trim().is_empty() || option.input.trim().is_empty())
        {
            return Err(crate::domain::Error::InvalidModelOutput(
                "option labels and inputs must not be empty".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NarrativeOutput {
    pub turn_id: String,
    pub narrative: String,
    pub options: Vec<SuggestedOption>,
}
