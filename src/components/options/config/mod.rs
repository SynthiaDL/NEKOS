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

    use crate::components::test_config::{base, source};
    use file::OptionsConfigFile;

    fn valid_config() -> OptionsConfig {
        OptionsConfig::new(OptionsConfigData {
            enabled: true,
            option_count: 3,
            history: HistoryPolicy::full(),
            protocol_repair_attempts: 1,
            instructions: "fixture {{PLAYER_CHARACTER}} {{OPTION_COUNT}}".into(),
        })
    }

    fn parse(value: &toml::Value) -> Result<OptionsConfigFile> {
        OptionsConfigFile::parse(&toml::to_string(value).unwrap())
    }

    #[test]
    fn loads_option_limits_and_instructions_relative_to_config() {
        let checked = OptionsConfigFile::load_checked(&base().join("options.toml")).unwrap();
        assert!(checked.enabled);
        assert_eq!(checked.option_count, 3);
        assert_eq!(checked.history, HistoryPolicy::full());
        assert_eq!(checked.protocol_repair_attempts, 1);
        assert!(checked.instructions.contains("{{PLAYER_CHARACTER}}"));
        assert!(checked.instructions.contains("{{OPTION_COUNT}}"));
    }

    #[test]
    fn rejects_unknown_fields_wrong_version_and_missing_fields() {
        let sample = source("options.toml");
        for key in [
            "extra_field",
            "recent_events",
            "thinking_enabled",
            "history_window",
        ] {
            let mut value = sample.clone();
            assert!(
                value
                    .as_table_mut()
                    .unwrap()
                    .insert(key.into(), true.into())
                    .is_none()
            );
            let err = parse(&value).err().unwrap();
            assert!(err.to_string().contains(key), "{err}");
        }
        for stale in [2, 3] {
            let mut value = sample.clone();
            value["version"] = stale.into();
            let err = parse(&value).err().unwrap();
            assert!(
                err.to_string()
                    .contains("unsupported options config version")
            );
        }
        for key in ["enabled", "history"] {
            let mut value = sample.clone();
            value.as_table_mut().unwrap().remove(key).unwrap();
            let err = parse(&value).err().unwrap();
            assert!(err.to_string().contains(key), "{err}");
        }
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

        for (limit, retain) in [(512, 4), (60000, 0), (60000, 1001)] {
            assert!(
                HistoryPolicy::compact(limit, retain).is_err(),
                "limit={limit}, retain={retain}"
            );
            let mut invalid = source("options.toml");
            invalid["history"] = toml::Value::Table(toml::Table::from_iter([
                (
                    "compaction_limit".into(),
                    i64::try_from(limit).unwrap().into(),
                ),
                ("retain_turns".into(), i64::try_from(retain).unwrap().into()),
            ]));
            assert!(parse(&invalid).is_err(), "limit={limit}, retain={retain}");
        }

        let mut compact_history = valid_config();
        compact_history.history = HistoryPolicy::compact(60000, 8).unwrap();
        assert_eq!(
            compact_history.check().unwrap().history,
            HistoryPolicy::compact(60000, 8).unwrap()
        );

        let mut empty_instructions = valid_config();
        empty_instructions.instructions = " \t\n".into();
        assert!(empty_instructions.check().is_err());

        let mut empty_files = source("options.toml");
        empty_files["instructions_files"] = toml::Value::Array(vec![]);
        let err = parse(&empty_files).unwrap().resolve(base()).unwrap_err();
        assert!(err.to_string().contains("instructions_files"), "{err}");
    }

    #[test]
    fn disabled_options_config_skips_instruction_files_but_validates_static_fields() {
        let dir = tempfile::tempdir().unwrap();
        let mut value = source("options.toml");
        value["instructions_files"] = toml::Value::Array(vec!["missing-options.md".into()]);
        value["enabled"] = true.into();
        let err = parse(&value).unwrap().resolve(dir.path()).unwrap_err();
        assert!(err.to_string().contains("missing-options.md"), "{err}");

        value["enabled"] = false.into();
        let checked = parse(&value).unwrap().resolve(dir.path()).unwrap();
        assert!(!checked.enabled);
        assert_eq!(checked.option_count, 3);
        assert!(checked.instructions.is_empty());

        value["option_count"] = 0.into();
        let err = parse(&value).unwrap().resolve(dir.path()).unwrap_err();
        assert!(err.to_string().contains("options.option_count"), "{err}");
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
