//! Workflow scheduling policy.
use serde::Deserialize;
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowConfig {
    pub max_revision_rounds: usize,
}

impl WorkflowConfig {
    fn validate(&self) -> crate::config::Result<()> {
        if self.max_revision_rounds == 0 || self.max_revision_rounds > 10 {
            return Err(crate::config::Error::InvalidConfiguration(
                "max_revision_rounds must be in 1..10".into(),
            ));
        }
        Ok(())
    }
}

/// Workflow policy checked before constructing an execution pipeline.
///
/// ```compile_fail
/// use nekos::orchestrator::config::CheckedWorkflowConfig;
/// fn change_checked(config: &mut CheckedWorkflowConfig) {
///     config.max_revision_rounds = 0;
/// }
/// ```
#[derive(Debug, Clone)]
pub struct CheckedWorkflowConfig(WorkflowConfig);
impl WorkflowConfig {
    pub fn check(self) -> crate::config::Result<CheckedWorkflowConfig> {
        self.validate()?;
        Ok(CheckedWorkflowConfig(self))
    }
}
impl std::ops::Deref for CheckedWorkflowConfig {
    type Target = WorkflowConfig;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl CheckedWorkflowConfig {
    pub fn into_unchecked(self) -> WorkflowConfig {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn execution_policy_requires_a_positive_bounded_revision_budget() {
        for max_revision_rounds in [0, 11, usize::MAX] {
            assert!(
                WorkflowConfig {
                    max_revision_rounds
                }
                .check()
                .is_err()
            );
        }
        for max_revision_rounds in [1, 10] {
            assert_eq!(
                WorkflowConfig {
                    max_revision_rounds
                }
                .check()
                .unwrap()
                .max_revision_rounds,
                max_revision_rounds
            );
        }
    }
}
