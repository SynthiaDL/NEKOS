//! Narrative drafts and player-agency rules.
/// Text following a named speaker at the start of a dialogue line.
pub(crate) fn dialogue_text<'a>(line: &'a str, actor: &str) -> Option<&'a str> {
    let (speaker, utterance) = crate::components::prompt::split_dialogue_line(line)?;
    (speaker == actor.trim()).then_some(utterance)
}

use nekos_contracts::state::Unchecked;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TurnDraftData {
    pub elapsed_minutes: u32,
    pub narrative: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DraftChecked {
    _private: (),
}

/// Narrative draft with typestate tracking non-empty and player-agency validation.
///
/// ```compile_fail
/// use nekos::components::writing::CheckedTurnDraft;
/// fn mutate_checked(draft: &mut CheckedTurnDraft) {
///     draft.narrative.clear();
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnDraft<State = Unchecked> {
    data: TurnDraftData,
    _state: State,
}

pub type CheckedTurnDraft = TurnDraft<DraftChecked>;

impl<'de> Deserialize<'de> for TurnDraft<Unchecked> {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        Ok(Self::from_data(TurnDraftData::deserialize(deserializer)?))
    }
}

impl<State> Serialize for TurnDraft<State> {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        self.data.serialize(serializer)
    }
}

impl TurnDraft {
    pub fn new(elapsed_minutes: u32, narrative: String) -> Self {
        Self::from_data(TurnDraftData {
            elapsed_minutes,
            narrative,
        })
    }

    pub fn from_data(data: TurnDraftData) -> Self {
        Self {
            data,
            _state: Unchecked,
        }
    }

    pub fn check(self, player_character: &str) -> crate::components::error::Result<CheckedTurnDraft> {
        if self.data.narrative.trim().is_empty() {
            return Err(crate::components::error::Error::InvalidModelOutput(
                "writer narrative must not be empty".into(),
            ));
        }
        let forbidden = format!("{}：", player_character.trim());
        if self
            .data
            .narrative
            .lines()
            .any(|line| dialogue_text(line, player_character.trim()).is_some())
        {
            return Err(crate::components::error::Error::InvalidModelOutput(
                format!("writer generated a {forbidden} block"),
            ));
        }
        Ok(TurnDraft {
            data: self.data,
            _state: DraftChecked { _private: () },
        })
    }
}

impl std::ops::Deref for TurnDraft {
    type Target = TurnDraftData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl std::ops::DerefMut for TurnDraft {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.data
    }
}

impl TurnDraft<DraftChecked> {
    pub(crate) fn with_elapsed_minutes(mut self, elapsed_minutes: u32) -> Self {
        self.data.elapsed_minutes = elapsed_minutes;
        self
    }

    pub fn into_unchecked(self) -> TurnDraft {
        TurnDraft {
            data: self.data,
            _state: Unchecked,
        }
    }
}

impl std::ops::Deref for TurnDraft<DraftChecked> {
    type Target = TurnDraftData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

#[cfg(test)]
mod tests {
    use super::TurnDraft;

    #[test]
    fn player_dialogue_prefix_is_rejected_even_with_whitespace_before_colon() {
        for forbidden in ["嘉祥：我来说。", "  嘉祥 ：我来说。", "嘉祥 : 我来说。"]
        {
            let draft = TurnDraft::new(0, forbidden.into());
            assert!(draft.check("嘉祥").is_err(), "{forbidden}");
        }
        let allowed = TurnDraft::new(
            0,
            "巧克力：嘉祥，欢迎回来！\n嘉祥身边的空气暖烘烘的。".into(),
        );
        assert!(allowed.check("嘉祥").is_ok());
    }

    #[test]
    fn player_dialogue_rejects_both_colons_and_preserves_npc_blocks() {
        for narrative in [
            "嘉祥：代替玩家发言。",
            "  嘉祥:代替玩家发言。",
            "香草：正常。\n嘉祥:越界。",
        ] {
            let draft = TurnDraft::new(0, narrative.into());
            assert!(draft.check("嘉祥").is_err());
        }
        let draft = TurnDraft::new(0, "香草:正常。\n巧克力：正常。".into());
        draft.check("嘉祥").unwrap();
    }

    #[test]
    fn writer_rejects_player_blocks() {
        let mut result = TurnDraft::new(1, "巧克力：主人，欢迎回来！".into());
        result.clone().check("嘉祥").unwrap();
        result.narrative = "嘉祥：我回来了。".into();
        assert!(result.check("嘉祥").is_err());
    }
}
