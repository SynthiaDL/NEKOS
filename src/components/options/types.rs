//! Advisory option contracts and strict player-agency / single-line validation.
use crate::components::{
    error::{Error, Result},
    prompt::split_dialogue_line,
};
use nekos_contracts::state::Unchecked;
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
pub struct OptionSetData {
    pub options: Vec<SuggestedOption>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionsChecked {
    player: String,
}

/// Advisory option set with typestate tracking player-agency and formatting validation.
///
/// ```compile_fail
/// use nekos::components::options::types::CheckedOptionSet;
/// fn mutate_checked(set: &mut CheckedOptionSet) {
///     set.options.clear();
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionSet<State = Unchecked> {
    data: OptionSetData,
    _state: State,
}

pub type CheckedOptionSet = OptionSet<OptionsChecked>;

impl<'de> Deserialize<'de> for OptionSet<Unchecked> {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        Ok(Self::new(OptionSetData::deserialize(deserializer)?.options))
    }
}

impl JsonSchema for OptionSet<Unchecked> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        std::borrow::Cow::Borrowed("OptionSet")
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        OptionSetData::json_schema(generator)
    }
}

impl OptionSet {
    pub fn new(options: Vec<SuggestedOption>) -> Self {
        Self {
            data: OptionSetData { options },
            _state: Unchecked,
        }
    }

    pub fn check(
        mut self,
        option_count: usize,
        player_character: &str,
    ) -> Result<CheckedOptionSet> {
        let player = player_character.trim();
        if player.is_empty() {
            return Err(Error::MissingPlayerCharacter);
        }
        if self.data.options.len() != option_count {
            return Err(Error::InvalidModelOutput(format!(
                "options count mismatch: expected {option_count}, got {}",
                self.data.options.len()
            )));
        }

        let player_prefix = format!("{player}：");
        let mut seen = BTreeSet::new();

        for (index, option) in self.data.options.iter().enumerate() {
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

            let is_pure_action =
                if let Some(inner) = input.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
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

        for option in &mut self.data.options {
            option.input = option.input.trim().to_owned();
            option.note = option.note.take().map(|n| n.trim().to_owned());
        }

        Ok(OptionSet {
            data: self.data,
            _state: OptionsChecked {
                player: player.to_owned(),
            },
        })
    }
}

impl std::ops::Deref for OptionSet {
    type Target = OptionSetData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl std::ops::Deref for OptionSet<OptionsChecked> {
    type Target = OptionSetData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl OptionSet<OptionsChecked> {
    pub(super) fn player(&self) -> &str {
        &self._state.player
    }

    pub fn into_options(self) -> Vec<SuggestedOption> {
        self.data.options
    }
}

#[cfg(test)]
#[path = "types_tests.rs"]
mod tests;
