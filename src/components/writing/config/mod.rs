//! Writer prompt and generation policies.
pub mod expression;
pub mod file;
use crate::config::{Error, Result};
#[derive(Debug, Clone)]
pub struct WritingConfig {
    pub instructions: String,
    pub expression_styles: Option<crate::components::writing::expression::ExpressionConfig>,
    pub suggested_options_enabled: bool,
    pub thinking_enabled: bool,
    pub revision_thought_signatures: bool,
    pub turn_reminder: Option<String>,
}
impl WritingConfig {
    pub fn validate(&self) -> Result<()> {
        if self.instructions.trim().is_empty() {
            return Err(Error::InvalidConfiguration(
                "writer instructions must not be empty".into(),
            ));
        }
        Ok(())
    }
}
