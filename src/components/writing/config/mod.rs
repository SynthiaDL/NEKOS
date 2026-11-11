//! Writer prompt and generation policies.
pub mod file;
use crate::config::{Error, Result};
#[derive(Debug, Clone)]
pub struct WritingConfig {
    pub instructions: String,
    pub suggested_options_enabled: bool,
    pub thinking_enabled: bool,
    pub retain_attempt_thought_signatures: bool,
    pub turn_reminder: Option<String>,
}
impl WritingConfig {
    fn validate(&self) -> Result<()> {
        if self.instructions.trim().is_empty() {
            return Err(Error::InvalidConfiguration(
                "writer instructions must not be empty".into(),
            ));
        }
        if let Some(reminder) = &self.turn_reminder
            && reminder.trim().is_empty()
        {
            return Err(Error::InvalidConfiguration(
                "writer turn reminder must not be empty".into(),
            ));
        }
        Ok(())
    }
}

/// Writer settings whose component-owned invariants have been checked.
/// The inner settings are readable, but cannot be changed without checking again.
///
/// ```compile_fail
/// use nekos::components::writing::config::CheckedWritingConfig;
/// fn change_checked(config: &mut CheckedWritingConfig) {
///     config.instructions.clear();
/// }
/// ```
#[derive(Debug, Clone)]
pub struct CheckedWritingConfig(WritingConfig);

impl WritingConfig {
    pub fn check(self) -> Result<CheckedWritingConfig> {
        self.validate()?;
        Ok(CheckedWritingConfig(self))
    }
}
impl std::ops::Deref for CheckedWritingConfig {
    type Target = WritingConfig;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl CheckedWritingConfig {
    pub fn into_unchecked(self) -> WritingConfig {
        self.0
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
}
