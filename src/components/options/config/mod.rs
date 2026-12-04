//! Advisory options prompt and generation policies.
pub mod file;
pub use file::OPTIONS_CONFIG_VERSION;

use crate::{
    components::context::HistoryPolicy,
    config::{Error, Result},
};

use nekos_contracts::state::Unchecked;

#[derive(Debug, Clone)]
pub struct OptionsConfigData {
    pub enabled: bool,
    pub option_count: usize,
    pub history: HistoryPolicy,
    pub thinking_enabled: bool,
    pub protocol_repair_attempts: usize,
    pub instructions: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfigChecked {
    _private: (),
}

/// Options settings with typestate tracking component-owned invariant validation.
/// The inner settings are readable once checked, and cannot be changed without checking again.
///
/// ```compile_fail
/// use nekos::components::options::config::CheckedOptionsConfig;
/// fn change_checked(config: &mut CheckedOptionsConfig) {
///     config.instructions.clear();
/// }
/// ```
#[derive(Debug, Clone)]
pub struct OptionsConfig<State = Unchecked> {
    data: OptionsConfigData,
    _state: State,
}

pub type CheckedOptionsConfig = OptionsConfig<ConfigChecked>;

impl OptionsConfig {
    pub fn new(data: OptionsConfigData) -> Self {
        Self {
            data,
            _state: Unchecked,
        }
    }

    fn validate(&self) -> Result<()> {
        if !(1..=8).contains(&self.data.option_count) {
            return Err(Error::InvalidConfiguration(
                "options.option_count must be in 1..=8".into(),
            ));
        }
        if !self.data.history.is_valid() {
            return Err(Error::InvalidConfiguration(
                "options.history must be \"full\" or { compaction_limit >= 1024, retain_turns in 1..=1000 }"
                    .into(),
            ));
        }
        if self.data.protocol_repair_attempts > 3 {
            return Err(Error::InvalidConfiguration(
                "options.protocol_repair_attempts must be in 0..=3".into(),
            ));
        }
        if self.data.enabled {
            if self.data.instructions.trim().is_empty() {
                return Err(Error::InvalidConfiguration(
                    "options instructions must not be empty".into(),
                ));
            }
            if !self.data.instructions.contains("{{OPTION_COUNT}}") {
                return Err(Error::InvalidConfiguration(
                    "options instructions must contain {{OPTION_COUNT}} placeholder".into(),
                ));
            }
        }
        Ok(())
    }

    pub fn check(self) -> Result<CheckedOptionsConfig> {
        self.validate()?;
        Ok(OptionsConfig {
            data: self.data,
            _state: ConfigChecked { _private: () },
        })
    }
}

impl std::ops::Deref for OptionsConfig {
    type Target = OptionsConfigData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl std::ops::DerefMut for OptionsConfig {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.data
    }
}

impl std::ops::Deref for OptionsConfig<ConfigChecked> {
    type Target = OptionsConfigData;

    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl OptionsConfig<ConfigChecked> {
    pub fn into_unchecked(self) -> OptionsConfig {
        OptionsConfig {
            data: self.data,
            _state: Unchecked,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_config() -> OptionsConfig {
        file::OptionsConfigFile::parse(include_str!("../../../../options.toml"))
            .unwrap()
            .resolve(std::path::Path::new("."))
            .unwrap()
            .into_unchecked()
    }

    #[test]
    fn tracked_options_toml_loads_and_checks_with_expected_values() {
        let checked = file::OptionsConfigFile::load(std::path::Path::new("options.toml"))
            .unwrap()
            .resolve(std::path::Path::new("."))
            .unwrap();
        assert!(checked.enabled);
        assert_eq!(checked.option_count, 3);
        assert_eq!(checked.history, HistoryPolicy::Full);
        assert!(checked.thinking_enabled);
        assert_eq!(checked.protocol_repair_attempts, 1);
        assert!(checked.instructions.contains("{{PLAYER_CHARACTER}}"));
        assert!(checked.instructions.contains("{{OPTION_COUNT}}"));
    }

    #[test]
    fn rejects_unknown_fields_wrong_version_and_missing_fields() {
        let with_unknown = format!(
            "{}\nextra_field = true\n",
            include_str!("../../../../options.toml")
        );
        let err = file::OptionsConfigFile::parse(&with_unknown).err().unwrap();
        assert!(err.to_string().contains("extra_field"));

        let with_legacy_recent_events = format!(
            "{}\nrecent_events = 8\n",
            include_str!("../../../../options.toml")
        );
        let err = file::OptionsConfigFile::parse(&with_legacy_recent_events)
            .err()
            .unwrap();
        assert!(err.to_string().contains("recent_events"));

        let wrong_version =
            include_str!("../../../../options.toml").replace("version = 3", "version = 2");
        let err = file::OptionsConfigFile::parse(&wrong_version)
            .err()
            .unwrap();
        assert!(
            err.to_string()
                .contains("unsupported options config version")
        );

        let with_legacy_history_window = include_str!("../../../../options.toml")
            .replace("history = \"full\"", "history_window = \"full\"");
        assert!(file::OptionsConfigFile::parse(&with_legacy_history_window).is_err());

        let missing_enabled =
            include_str!("../../../../options.toml").replace("enabled = true\n", "");
        assert!(file::OptionsConfigFile::parse(&missing_enabled).is_err());
    }

    #[test]
    fn enforces_option_count_repair_budget_history_and_instructions_bounds() {
        for bad_count in [0, 9, 100] {
            let mut raw = valid_config();
            raw.option_count = bad_count;
            assert!(raw.check().is_err(), "count={bad_count}");
        }
        for good_count in 1..=8 {
            let mut raw = valid_config();
            raw.option_count = good_count;
            assert_eq!(raw.check().unwrap().option_count, good_count);
        }

        for bad_repair in [4, 10] {
            let mut raw = valid_config();
            raw.protocol_repair_attempts = bad_repair;
            assert!(raw.check().is_err(), "repair={bad_repair}");
        }
        for good_repair in 0..=3 {
            let mut raw = valid_config();
            raw.protocol_repair_attempts = good_repair;
            assert_eq!(raw.check().unwrap().protocol_repair_attempts, good_repair);
        }

        for bad_policy in [
            HistoryPolicy::Compact {
                compaction_limit: 512,
                retain_turns: 4,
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
            let mut bad_history = valid_config();
            bad_history.history = bad_policy;
            assert!(bad_history.check().is_err(), "history={bad_policy:?}");
        }

        let mut compact_history = valid_config();
        compact_history.history = HistoryPolicy::Compact {
            compaction_limit: 60000,
            retain_turns: 8,
        };
        assert_eq!(
            compact_history.check().unwrap().history,
            HistoryPolicy::Compact {
                compaction_limit: 60000,
                retain_turns: 8,
            }
        );

        let mut empty_instructions = valid_config();
        empty_instructions.instructions = " \t\n".into();
        assert!(empty_instructions.check().is_err());

        let empty_files = include_str!("../../../../options.toml").replace(
            "instructions_files = [\"prompts/nekopara-shared-sequence-guide.md\", \"prompts/nekopara-expression-style-guide.md\", \"prompts/nekopara-options.md\"]",
            "instructions_files = []",
        );
        assert!(
            file::OptionsConfigFile::parse(&empty_files)
                .unwrap()
                .resolve(std::path::Path::new("."))
                .is_err()
        );
    }

    #[test]
    fn disabled_options_config_skips_instruction_files_but_validates_static_fields() {
        let disabled = include_str!("../../../../options.toml")
            .replace("enabled = true", "enabled = false")
            .replace(
                "instructions_files = [\"prompts/nekopara-shared-sequence-guide.md\", \"prompts/nekopara-options.md\"]",
                "instructions_files = [\"missing-options-prompt.md\"]",
            );
        let checked = file::OptionsConfigFile::parse(&disabled)
            .unwrap()
            .resolve(std::path::Path::new("."))
            .unwrap();
        assert!(!checked.enabled);
        assert_eq!(checked.option_count, 3);
        assert!(checked.instructions.is_empty());

        let bad_count = disabled.replace("option_count = 3", "option_count = 0");
        assert!(
            file::OptionsConfigFile::parse(&bad_count)
                .unwrap()
                .resolve(std::path::Path::new("."))
                .is_err()
        );
    }

    #[test]
    fn enabled_options_requires_option_count_placeholder_while_disabled_skips_it() {
        let mut missing_placeholder = valid_config();
        missing_placeholder.instructions = "扮演 {{PLAYER_CHARACTER}} 的参谋。".into();
        let err = missing_placeholder.check().err().unwrap();
        assert!(
            err.to_string()
                .contains("options instructions must contain {{OPTION_COUNT}} placeholder")
        );

        let mut disabled_without_placeholder = valid_config();
        disabled_without_placeholder.enabled = false;
        disabled_without_placeholder.instructions = "扮演 {{PLAYER_CHARACTER}} 的参谋。".into();
        let checked = disabled_without_placeholder.check().unwrap();
        assert!(!checked.enabled);
    }
}
