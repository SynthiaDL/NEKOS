//! Audit contracts and the review workflow's explicitly configured capability collection.
pub mod file;
pub use super::repetition::RepetitionConfig;
use super::{AuditId, client::AuditTask};
use crate::{
    components::{
        context::HistorySelection,
        expression_tasks::config::{TaskChecked, TaskConfig},
    },
    config::{Error, Result},
};

use nekos_contracts::state::Unchecked;
use serde::Deserialize;
#[derive(Debug, Clone)]
pub struct ReviewConfigData {
    pub repetition: super::repetition::RepetitionConfig,
    pub expression_tasks: Vec<TaskConfig<TaskChecked>>,
    pub audits: Vec<AuditConfig>,
    pub verification: VerificationConfig,
    pub revision_continuity: SingleReviewConfig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfigChecked {
    continuity_index: usize,
}

/// Review policy with typestate tracking validation and unique continuity task binding.
///
/// ```compile_fail
/// use nekos::components::review::config::CheckedReviewConfig;
/// fn change_checked(config: &mut CheckedReviewConfig) {
///     config.audits.clear();
/// }
/// ```
#[derive(Debug, Clone)]
pub struct ReviewConfig<State = Unchecked> {
    data: ReviewConfigData,
    state: State,
}

pub type CheckedReviewConfig = ReviewConfig<ConfigChecked>;
#[derive(Debug, Clone, Copy, serde::Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AuditWorldMode {
    None,
    Review,
}
impl AuditWorldMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Review => "review",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EphemeralBaseScope {
    None,
    Shared(String),
}
impl EphemeralBaseScope {
    pub fn as_option(&self) -> Option<&str> {
        match self {
            Self::None => None,
            Self::Shared(scope) => Some(scope.as_str()),
        }
    }
    pub fn as_str(&self) -> &str {
        match self {
            Self::None => "none",
            Self::Shared(scope) => scope.as_str(),
        }
    }
}
impl serde::Serialize for EphemeralBaseScope {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}
impl<'de> serde::Deserialize<'de> for EphemeralBaseScope {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        if raw == "none" {
            return Ok(Self::None);
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed != raw {
            return Err(serde::de::Error::custom(
                "ephemeral_base_scope must be \"none\" or a non-empty trimmed scope name",
            ));
        }
        Ok(Self::Shared(raw))
    }
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditConfig {
    pub id: AuditId,
    pub task: AuditTask,
    pub instructions: String,
    pub task_instructions: String,
    pub history: HistorySelection,
    pub world: AuditWorldMode,
    pub ephemeral_base_scope: EphemeralBaseScope,
}
#[derive(Debug, Clone)]
pub struct SingleReviewConfig {
    pub instructions: String,
    pub task_instructions: String,
    pub history: HistorySelection,
    pub ephemeral_base_scope: EphemeralBaseScope,
}
pub type VerificationConfig = SingleReviewConfig;
impl ReviewConfig {
    pub fn new(data: ReviewConfigData) -> Self {
        Self {
            data,
            state: Unchecked,
        }
    }

    fn validate(&self) -> Result<usize> {
        let mut continuity = self
            .data
            .audits
            .iter()
            .enumerate()
            .filter(|(_, audit)| audit.task == AuditTask::Continuity);
        let (continuity_index, _) = continuity
            .next()
            .ok_or_else(|| Error::InvalidConfiguration("missing continuity audit task".into()))?;
        if continuity.next().is_some() {
            return Err(Error::InvalidConfiguration(
                "duplicate continuity audit task".into(),
            ));
        }
        let mut ids = std::collections::BTreeSet::new();
        for a in &self.data.audits {
            if a.instructions.trim().is_empty() || !a.history.is_valid() {
                return Err(Error::InvalidConfiguration(
                    "audit requires instructions and positive history_window".into(),
                ));
            }
            if matches!(a.id.as_str(), "revision_continuity" | "verification") {
                return Err(Error::InvalidConfiguration(format!(
                    "audit id {} is reserved for post-revision review stages",
                    a.id
                )));
            }
            if !ids.insert(&a.id) {
                return Err(Error::InvalidConfiguration(format!(
                    "duplicate audit id {}",
                    a.id
                )));
            }
        }
        self.data.repetition.validate()?;
        let mut task_ids = std::collections::BTreeSet::new();
        for task in &self.data.expression_tasks {
            if !task_ids.insert(&task.id) {
                return Err(Error::InvalidConfiguration(format!(
                    "duplicate expression task {}",
                    task.id
                )));
            }
        }
        for stage in [&self.data.verification, &self.data.revision_continuity] {
            if stage.instructions.trim().is_empty() || !stage.history.is_valid() {
                return Err(Error::InvalidConfiguration(
                    "review functions require instructions and positive windows".into(),
                ));
            }
        }
        Ok(continuity_index)
    }

    pub fn check(self) -> Result<CheckedReviewConfig> {
        let continuity_index = self.validate()?;
        Ok(ReviewConfig {
            data: self.data,
            state: ConfigChecked { continuity_index },
        })
    }
}

impl std::ops::Deref for ReviewConfig {
    type Target = ReviewConfigData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl std::ops::DerefMut for ReviewConfig {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.data
    }
}

impl std::ops::Deref for ReviewConfig<ConfigChecked> {
    type Target = ReviewConfigData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl ReviewConfig<ConfigChecked> {
    pub fn continuity(&self) -> &AuditConfig {
        &self.data.audits[self.state.continuity_index]
    }
    pub fn continuity_index(&self) -> usize {
        self.state.continuity_index
    }
    pub fn into_unchecked(self) -> ReviewConfig {
        ReviewConfig {
            data: self.data,
            state: Unchecked,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> ReviewConfig {
        file::ReviewConfigFile::parse(include_str!("../../../../review.toml"))
            .unwrap()
            .resolve(std::path::Path::new("."))
            .unwrap()
            .into_unchecked()
    }

    #[test]
    fn continuity_binding_follows_task_when_audits_are_reordered() {
        let mut raw = config();
        let original_id = raw
            .audits
            .iter()
            .find(|audit| audit.task == AuditTask::Continuity)
            .unwrap()
            .id
            .clone();
        raw.audits.reverse();
        let checked = raw.check().unwrap();
        assert_eq!(checked.continuity().id, original_id);
        assert_eq!(checked.audits[checked.continuity_index()].id, original_id);
    }

    #[test]
    fn invalid_continuity_cardinality_is_rejected_before_execution() {
        let mut missing = config();
        missing
            .audits
            .retain(|audit| audit.task != AuditTask::Continuity);
        assert!(
            missing
                .check()
                .unwrap_err()
                .to_string()
                .contains("missing continuity")
        );
        let mut duplicate = config();
        let other = duplicate
            .audits
            .iter_mut()
            .find(|audit| audit.task != AuditTask::Continuity)
            .unwrap();
        other.task = AuditTask::Continuity;
        assert!(
            duplicate
                .check()
                .unwrap_err()
                .to_string()
                .contains("duplicate continuity")
        );
    }

    #[test]
    fn audits_cannot_reuse_reserved_post_revision_source_ids() {
        for reserved in ["revision_continuity", "verification"] {
            let mut raw = config();
            raw.audits[0].id = AuditId::new(reserved).unwrap();
            let err = raw.check().unwrap_err();
            assert!(err.to_string().contains("reserved"), "{reserved}: {err}");
        }
    }
}
