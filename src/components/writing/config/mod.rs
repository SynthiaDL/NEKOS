//! Writer prompt and generation policies.
pub mod file;
pub use file::WRITING_CONFIG_VERSION;
use crate::{
    components::context::HistoryPolicy,
    config::{Error, Result},
};
use nekos_contracts::state::Unchecked;

#[derive(Debug, Clone)]
pub struct WritingConfigData {
    pub instructions: String,
    pub history: HistoryPolicy,
    pub thinking_enabled: bool,
    pub retain_attempt_thought_signatures: bool,
    pub turn_reminder: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfigChecked {
    _private: (),
}

/// Writer settings with typestate tracking component-owned invariant validation.
/// The inner settings are readable once checked, and cannot be changed without checking again.
///
/// ```compile_fail
/// use nekos::components::writing::config::CheckedWritingConfig;
/// fn change_checked(config: &mut CheckedWritingConfig) {
///     config.instructions.clear();
/// }
/// ```
#[derive(Debug, Clone)]
pub struct WritingConfig<State = Unchecked> {
    data: WritingConfigData,
    _state: State,
}

pub type CheckedWritingConfig = WritingConfig<ConfigChecked>;

impl WritingConfig {
    pub fn new(data: WritingConfigData) -> Self {
        Self {
            data,
            _state: Unchecked,
        }
    }

    fn validate(&self) -> Result<()> {
        if self.data.instructions.trim().is_empty() {
            return Err(Error::InvalidConfiguration(
                "writer instructions must not be empty".into(),
            ));
        }
        if !self.data.history.is_valid() {
            return Err(Error::InvalidConfiguration(
                "writer history must be \"full\" or { compaction_limit >= 1024, retain_turns in 1..=1000 }"
                    .into(),
            ));
        }
        if let Some(reminder) = &self.data.turn_reminder
            && reminder.trim().is_empty()
        {
            return Err(Error::InvalidConfiguration(
                "writer turn reminder must not be empty".into(),
            ));
        }
        Ok(())
    }

    pub fn check(self) -> Result<CheckedWritingConfig> {
        self.validate()?;
        Ok(WritingConfig {
            data: self.data,
            _state: ConfigChecked { _private: () },
        })
    }
}

impl std::ops::Deref for WritingConfig {
    type Target = WritingConfigData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl std::ops::DerefMut for WritingConfig {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.data
    }
}

impl std::ops::Deref for WritingConfig<ConfigChecked> {
    type Target = WritingConfigData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl WritingConfig<ConfigChecked> {
    pub fn into_unchecked(self) -> WritingConfig {
        WritingConfig {
            data: self.data,
            _state: Unchecked,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removed_expression_draw_configuration_is_rejected() {
        let source = format!(
            "{}\n[draft.expression_styles]\nenabled = false\nshared_catalog_file = \"missing.json\"\ncharacter_catalog_files = []\n",
            include_str!("../../../../writing.toml")
        );
        let error = file::WritingConfigFile::parse(&source).err().unwrap();
        assert!(error.to_string().contains("expression_styles"));
    }

    #[test]
    fn changing_checked_instructions_requires_validation_again() {
        let checked = file::WritingConfigFile::parse(include_str!("../../../../writing.toml"))
            .unwrap()
            .draft(std::path::Path::new("."))
            .unwrap();
        let mut raw = checked.into_unchecked();
        raw.instructions = " \t\n".into();
        assert!(raw.check().is_err());
    }

    #[test]
    fn tracked_writing_toml_v4_validates_history_policy_and_rejects_old_or_invalid() {
        let parsed = file::WritingConfigFile::parse(include_str!("../../../../writing.toml"))
            .unwrap();
        let draft = parsed.draft(std::path::Path::new(".")).unwrap();
        let revision = parsed.revision(std::path::Path::new(".")).unwrap();
        assert_eq!(draft.history, HistoryPolicy::Full);
        assert_eq!(revision.history, HistoryPolicy::Full);

        let old_version =
            include_str!("../../../../writing.toml").replace("version = 4", "version = 3");
        let err = file::WritingConfigFile::parse(&old_version).err().unwrap();
        assert!(err.to_string().contains("unsupported writing config version"));

        let missing_history =
            include_str!("../../../../writing.toml").replacen("history = \"full\"\n", "", 1);
        assert!(file::WritingConfigFile::parse(&missing_history).is_err());

        let compact = include_str!("../../../../writing.toml").replace(
            "history = \"full\"",
            "history = { compaction_limit = 60000, retain_turns = 8 }",
        );
        let compact_draft = file::WritingConfigFile::parse(&compact)
            .unwrap()
            .draft(std::path::Path::new("."))
            .unwrap();
        assert_eq!(
            compact_draft.history,
            HistoryPolicy::Compact {
                compaction_limit: 60000,
                retain_turns: 8,
            }
        );

        for bad in [
            HistoryPolicy::Compact {
                compaction_limit: 512,
                retain_turns: 8,
            },
            HistoryPolicy::Compact {
                compaction_limit: 60000,
                retain_turns: 0,
            },
            HistoryPolicy::Compact {
                compaction_limit: 60000,
                retain_turns: 1001,
            },
        ] {
            let mut raw = draft.clone().into_unchecked();
            raw.history = bad;
            assert!(raw.check().is_err(), "expected rejection for {bad:?}");
        }
    }
}
