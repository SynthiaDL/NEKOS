//! Workflow scheduling policy.
use nekos_contracts::state::Unchecked;
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowConfigData {
    pub max_revision_rounds: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfigChecked {
    _private: (),
}

/// Workflow policy with typestate tracking validation before constructing an execution pipeline.
///
/// ```compile_fail
/// use nekos::orchestrator::config::CheckedWorkflowConfig;
/// fn change_checked(config: &mut CheckedWorkflowConfig) {
///     config.max_revision_rounds = 0;
/// }
/// ```
#[derive(Debug, Clone)]
pub struct WorkflowConfig<State = Unchecked> {
    data: WorkflowConfigData,
    _state: State,
}

pub type CheckedWorkflowConfig = WorkflowConfig<ConfigChecked>;

impl<'de> Deserialize<'de> for WorkflowConfig<Unchecked> {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        Ok(Self::new(WorkflowConfigData::deserialize(deserializer)?))
    }
}

impl WorkflowConfig {
    pub fn new(data: WorkflowConfigData) -> Self {
        Self {
            data,
            _state: Unchecked,
        }
    }

    fn validate(&self) -> crate::config::Result<()> {
        if self.data.max_revision_rounds == 0 || self.data.max_revision_rounds > 10 {
            return Err(crate::config::Error::InvalidConfiguration(
                "max_revision_rounds must be in 1..10".into(),
            ));
        }
        Ok(())
    }

    pub fn check(self) -> crate::config::Result<CheckedWorkflowConfig> {
        self.validate()?;
        Ok(WorkflowConfig {
            data: self.data,
            _state: ConfigChecked { _private: () },
        })
    }
}

impl std::ops::Deref for WorkflowConfig {
    type Target = WorkflowConfigData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl std::ops::DerefMut for WorkflowConfig {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.data
    }
}

impl std::ops::Deref for WorkflowConfig<ConfigChecked> {
    type Target = WorkflowConfigData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl WorkflowConfig<ConfigChecked> {
    pub fn into_unchecked(self) -> WorkflowConfig {
        WorkflowConfig {
            data: self.data,
            _state: Unchecked,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn execution_policy_requires_a_positive_bounded_revision_budget() {
        for max_revision_rounds in [0, 11, usize::MAX] {
            assert!(
                WorkflowConfig::new(WorkflowConfigData {
                    max_revision_rounds
                })
                .check()
                .is_err()
            );
        }
        for max_revision_rounds in [1, 10] {
            assert_eq!(
                WorkflowConfig::new(WorkflowConfigData {
                    max_revision_rounds
                })
                .check()
                .unwrap()
                .max_revision_rounds,
                max_revision_rounds
            );
        }
    }
}
