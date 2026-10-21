//! Workflow scheduling policy.
use serde::Deserialize;
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowConfig {
    pub max_revision_rounds: usize,
}

impl WorkflowConfig {
    pub fn validate(&self) -> crate::config::Result<()> {
        if self.max_revision_rounds == 0 || self.max_revision_rounds > 10 {
            return Err(crate::config::Error::InvalidConfiguration(
                "max_revision_rounds must be in 1..10".into(),
            ));
        }
        Ok(())
    }
}
