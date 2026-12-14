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
mod tests;
