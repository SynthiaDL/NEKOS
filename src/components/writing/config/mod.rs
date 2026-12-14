//! Writer prompt and generation policies.
pub mod file;
pub use file::WRITING_CONFIG_VERSION;
use crate::{
    components::context::HistoryPolicy,
    config::{Error, Result},
};
use nekos_contracts::state::Unchecked;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionPrompts {
    pub section_intro: String,
    pub continuation_intro: String,
    pub rules: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WritingStagePrompts {
    Draft { task: String },
    Revision(RevisionPrompts),
}

#[derive(Debug, Clone)]
pub struct WritingConfigData {
    pub instructions: String,
    pub history: HistoryPolicy,
    pub turn_reminder: Option<String>,
    pub world_boundary: String,
    pub stage_prompts: WritingStagePrompts,
}

impl WritingConfigData {
    pub fn draft_task(&self) -> Option<&str> {
        match &self.stage_prompts {
            WritingStagePrompts::Draft { task } => Some(task.as_str()),
            WritingStagePrompts::Revision(_) => None,
        }
    }

    pub fn revision_prompts(&self) -> Option<&RevisionPrompts> {
        match &self.stage_prompts {
            WritingStagePrompts::Draft { .. } => None,
            WritingStagePrompts::Revision(prompts) => Some(prompts),
        }
    }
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
        if let Some(reminder) = &self.data.turn_reminder
            && reminder.trim().is_empty()
        {
            return Err(Error::InvalidConfiguration(
                "writer turn reminder must not be empty".into(),
            ));
        }
        if self.data.world_boundary.trim().is_empty() {
            return Err(Error::InvalidConfiguration(
                "writer world boundary must not be empty".into(),
            ));
        }
        match &self.data.stage_prompts {
            WritingStagePrompts::Draft { task } => {
                if task.trim().is_empty() {
                    return Err(Error::InvalidConfiguration(
                        "writer draft task must not be empty".into(),
                    ));
                }
            }
            WritingStagePrompts::Revision(prompts) => {
                if prompts.section_intro.trim().is_empty() {
                    return Err(Error::InvalidConfiguration(
                        "writer revision section_intro must not be empty".into(),
                    ));
                }
                if prompts.continuation_intro.trim().is_empty() {
                    return Err(Error::InvalidConfiguration(
                        "writer revision continuation_intro must not be empty".into(),
                    ));
                }
                if prompts.rules.trim().is_empty() {
                    return Err(Error::InvalidConfiguration(
                        "writer revision rules must not be empty".into(),
                    ));
                }
            }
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
mod tests;
