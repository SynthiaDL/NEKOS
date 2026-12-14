//! Audit contracts and the review workflow's explicitly configured capability collection.
pub mod file;
pub use super::repetition::RepetitionConfig;
use super::{AuditId, client::AuditTask};
pub use crate::components::context::{HistoryPolicy, PrefixScope};
use crate::{
    components::expression_tasks::config::{TaskChecked, TaskConfig},
    config::{Error, Result},
};
pub use file::REVIEW_CONFIG_VERSION;

use nekos_contracts::state::Unchecked;
use serde::Deserialize;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewPrompts {
    pub world_header_note: String,
    pub continuity_timing_note: String,
    pub proposal_feedback_note: String,
    pub verification_followup_intro: String,
    pub no_hard_requirements: String,
    pub findings_intro: String,
    pub soft_adjustments_intro: String,
    pub writer_rejection_requirements_intro: String,
    pub rejection_requirements_intro: String,
}

#[derive(Debug, Clone)]
pub struct ReviewConfigData {
    pub prompts: ReviewPrompts,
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
#[derive(Debug, Clone)]
pub struct AuditConfig {
    pub id: AuditId,
    pub task: AuditTask,
    pub instructions: String,
    pub task_instructions: String,
    pub history: HistoryPolicy,
    pub world: AuditWorldMode,
    pub prefix_scope: PrefixScope,
}

/// Read-only view of a single audit inside a validated `CheckedReviewConfig`.
///
/// ```compile_fail
/// use nekos::components::review::{
///     config::AuditConfig,
///     requests::{AuditInput, audit_request},
/// };
/// fn reject_raw(audit: &AuditConfig, input: AuditInput<'_>) {
///     let _ = audit_request(audit, input);
/// }
/// ```
///
/// ```compile_fail
/// use nekos::components::review::config::{AuditConfig, CheckedAuditConfig};
/// fn forge(audit: &AuditConfig) -> CheckedAuditConfig<'_> {
///     CheckedAuditConfig { config: audit }
/// }
/// ```
#[derive(Debug, Clone, Copy)]
pub struct CheckedAuditConfig<'a> {
    config: &'a AuditConfig,
}

impl std::ops::Deref for CheckedAuditConfig<'_> {
    type Target = AuditConfig;
    fn deref(&self) -> &Self::Target {
        self.config
    }
}

/// Read-only view of repetition settings inside a validated `CheckedReviewConfig`.
///
/// ```compile_fail
/// use nekos::components::review::repetition::{RepetitionConfig, RepetitionInput, prepare};
/// fn reject_raw(config: &RepetitionConfig, input: &RepetitionInput<'_>) {
///     let _ = prepare(config, input);
/// }
/// ```
///
/// ```compile_fail
/// use nekos::components::review::config::CheckedRepetitionConfig;
/// use nekos::components::review::repetition::RepetitionConfig;
/// fn forge(config: &RepetitionConfig) -> CheckedRepetitionConfig<'_> {
///     CheckedRepetitionConfig { config }
/// }
/// ```
#[derive(Debug, Clone, Copy)]
pub struct CheckedRepetitionConfig<'a> {
    config: &'a super::repetition::RepetitionConfig,
}

impl std::ops::Deref for CheckedRepetitionConfig<'_> {
    type Target = super::repetition::RepetitionConfig;
    fn deref(&self) -> &Self::Target {
        self.config
    }
}
#[derive(Debug, Clone)]
pub struct SingleReviewConfig {
    pub instructions: String,
    pub task_instructions: String,
    pub history: HistoryPolicy,
    pub prefix_scope: PrefixScope,
}
pub type VerificationConfig = SingleReviewConfig;
pub type RevisionContinuityConfig = SingleReviewConfig;
impl ReviewConfig {
    pub fn new(data: ReviewConfigData) -> Self {
        Self {
            data,
            state: Unchecked,
        }
    }

    fn validate(&self) -> Result<usize> {
        for (field, value) in [
            ("world_header_note", &self.data.prompts.world_header_note),
            (
                "continuity_timing_note",
                &self.data.prompts.continuity_timing_note,
            ),
            (
                "proposal_feedback_note",
                &self.data.prompts.proposal_feedback_note,
            ),
            (
                "verification_followup_intro",
                &self.data.prompts.verification_followup_intro,
            ),
            (
                "no_hard_requirements",
                &self.data.prompts.no_hard_requirements,
            ),
            ("findings_intro", &self.data.prompts.findings_intro),
            (
                "soft_adjustments_intro",
                &self.data.prompts.soft_adjustments_intro,
            ),
            (
                "writer_rejection_requirements_intro",
                &self.data.prompts.writer_rejection_requirements_intro,
            ),
            (
                "rejection_requirements_intro",
                &self.data.prompts.rejection_requirements_intro,
            ),
        ] {
            if value.trim().is_empty() || value.trim() != value {
                return Err(Error::InvalidConfiguration(format!(
                    "review prompts.{field} must be a non-empty trimmed string"
                )));
            }
        }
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
            if a.instructions.trim().is_empty() {
                return Err(Error::InvalidConfiguration(
                    "audit requires non-empty instructions".into(),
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
            if stage.instructions.trim().is_empty() {
                return Err(Error::InvalidConfiguration(
                    "review functions require non-empty instructions".into(),
                ));
            }
        }
        let mut shared_scopes = std::collections::BTreeMap::<&str, (String, HistoryPolicy)>::new();
        let stages = [
            (
                "verification".to_owned(),
                &self.data.verification.prefix_scope,
                self.data.verification.history,
            ),
            (
                "revision_continuity".to_owned(),
                &self.data.revision_continuity.prefix_scope,
                self.data.revision_continuity.history,
            ),
        ]
        .into_iter()
        .chain(self.data.audits.iter().map(|a| {
            (
                format!("audits.{}", a.id),
                &a.prefix_scope,
                a.history,
            )
        }));
        for (stage, prefix_scope, history) in stages {
            let PrefixScope::Shared(scope) = prefix_scope else {
                continue;
            };
            if scope.trim().is_empty() || scope.trim() != scope || scope == "none" {
                return Err(Error::InvalidConfiguration(format!(
                    "{stage}: prefix_scope must be \"none\" or a non-empty trimmed scope name"
                )));
            }
            if let Some((first_stage, first_history)) = shared_scopes.get(scope.as_str()) {
                if *first_history != history {
                    return Err(Error::InvalidConfiguration(format!(
                        "shared prefix_scope {scope:?} has mismatched history policies between {first_stage} ({}) and {stage} ({})",
                        first_history.summary(),
                        history.summary()
                    )));
                }
            } else {
                shared_scopes.insert(scope.as_str(), (stage, history));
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
    pub fn audits(&self) -> impl ExactSizeIterator<Item = CheckedAuditConfig<'_>> {
        self.data
            .audits
            .iter()
            .map(|config| CheckedAuditConfig { config })
    }
    pub fn audit(&self, id: &AuditId) -> Option<CheckedAuditConfig<'_>> {
        self.data
            .audits
            .iter()
            .find(|audit| &audit.id == id)
            .map(|config| CheckedAuditConfig { config })
    }
    pub fn continuity(&self) -> CheckedAuditConfig<'_> {
        CheckedAuditConfig {
            config: &self.data.audits[self.state.continuity_index],
        }
    }
    pub fn repetition(&self) -> CheckedRepetitionConfig<'_> {
        CheckedRepetitionConfig {
            config: &self.data.repetition,
        }
    }
    pub fn continuity_index(&self) -> usize {
        self.state.continuity_index
    }
    pub fn all_history_policies(&self) -> Vec<(String, HistoryPolicy)> {
        let mut policies = Vec::with_capacity(
            3 + self.data.audits.len() + self.data.expression_tasks.len(),
        );
        policies.push(("verification".into(), self.data.verification.history));
        policies.push((
            "revision_continuity".into(),
            self.data.revision_continuity.history,
        ));
        for audit in &self.data.audits {
            policies.push((format!("audits.{}", audit.id), audit.history));
        }
        policies.push(("repetition".into(), self.data.repetition.history));
        for task in &self.data.expression_tasks {
            policies.push((format!("expression_tasks.{}", task.id), task.history));
        }
        policies
    }
    pub fn into_unchecked(self) -> ReviewConfig {
        ReviewConfig {
            data: self.data,
            state: Unchecked,
        }
    }
}

#[cfg(test)]
mod tests;
