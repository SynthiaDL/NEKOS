//! Audit and verification response contracts with typestate tracking boundary validation.
use super::client::AuditTask;
use crate::components::error::{Error, Result};
use crate::components::planning::proposals::ProposalRejection;
use nekos_contracts::state::Unchecked;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AuditResultData {
    pub proposal_rejections: Vec<ProposalRejection>,
    pub requires_revision: bool,
    pub review: String,
    pub elapsed_minutes: Option<u32>,
}

/// Explicit task classification stamped at the review boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditOutcomeKind {
    Continuity { elapsed_minutes: u32 },
    Character,
    General,
}

impl AuditOutcomeKind {
    pub const fn task(self) -> AuditTask {
        match self {
            Self::Continuity { .. } => AuditTask::Continuity,
            Self::Character => AuditTask::Character,
            Self::General => AuditTask::General,
        }
    }
}

/// Marker proving an audit result passed task-specific boundary validation.
///
/// ```compile_fail
/// use nekos::components::review::types::{AuditChecked, AuditOutcomeKind};
/// let _ = AuditChecked { kind: AuditOutcomeKind::General };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuditChecked {
    kind: AuditOutcomeKind,
}

/// Marker proving a continuity audit result guarantees `elapsed_minutes` by construction.
///
/// ```compile_fail
/// use nekos::components::review::types::ContinuityAuditChecked;
/// let _ = ContinuityAuditChecked { elapsed_minutes: 1 };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContinuityAuditChecked {
    elapsed_minutes: u32,
}

/// Audit result with typestate tracking task-specific wire and `elapsed_minutes` validation.
///
/// ```compile_fail
/// use nekos::components::review::types::CheckedAuditResult;
/// fn mutate_checked(audit: &mut CheckedAuditResult) {
///     audit.review.clear();
/// }
/// ```
///
/// ```compile_fail
/// use nekos::components::review::types::CheckedAuditResult;
/// fn deserialize_checked(raw: &str) -> CheckedAuditResult {
///     serde_json::from_str(raw).unwrap()
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditResult<State = Unchecked> {
    data: AuditResultData,
    state: State,
}

pub type CheckedAuditResult = AuditResult<AuditChecked>;
pub type CheckedContinuityAuditResult = AuditResult<ContinuityAuditChecked>;

impl<'de> Deserialize<'de> for AuditResult<Unchecked> {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        Ok(Self::new(AuditResultData::deserialize(deserializer)?))
    }
}

impl<State> Serialize for AuditResult<State> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        self.data.serialize(serializer)
    }
}

impl AuditResult {
    pub fn new(data: AuditResultData) -> Self {
        Self {
            data,
            state: Unchecked,
        }
    }

    pub fn check(self, task: AuditTask) -> Result<CheckedAuditResult> {
        let kind = match (task, self.data.elapsed_minutes) {
            (AuditTask::Continuity, Some(elapsed_minutes)) => {
                AuditOutcomeKind::Continuity { elapsed_minutes }
            }
            (AuditTask::Continuity, None) => {
                return Err(Error::InvalidModelOutput(
                    "continuity audit did not return elapsed_minutes".into(),
                ));
            }
            (AuditTask::Character, None) => AuditOutcomeKind::Character,
            (AuditTask::General, None) => AuditOutcomeKind::General,
            (AuditTask::Character | AuditTask::General, Some(_)) => {
                return Err(Error::InvalidModelOutput(
                    "non-continuity audit must not return elapsed_minutes".into(),
                ));
            }
        };
        Ok(AuditResult {
            data: self.data,
            state: AuditChecked { kind },
        })
    }

    pub fn check_continuity(self) -> Result<CheckedContinuityAuditResult> {
        let Some(elapsed_minutes) = self.data.elapsed_minutes else {
            return Err(Error::InvalidModelOutput(
                "continuity audit did not return elapsed_minutes".into(),
            ));
        };
        Ok(AuditResult {
            data: self.data,
            state: ContinuityAuditChecked { elapsed_minutes },
        })
    }
}

impl std::ops::Deref for AuditResult {
    type Target = AuditResultData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl std::ops::DerefMut for AuditResult {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.data
    }
}

impl AuditResult<AuditChecked> {
    pub fn kind(&self) -> AuditOutcomeKind {
        self.state.kind
    }

    pub fn into_unchecked(self) -> AuditResult {
        AuditResult {
            data: self.data,
            state: Unchecked,
        }
    }

    pub(crate) fn into_data(self) -> AuditResultData {
        self.data
    }
}

impl std::ops::Deref for AuditResult<AuditChecked> {
    type Target = AuditResultData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl AuditResult<ContinuityAuditChecked> {
    pub fn elapsed_minutes(&self) -> u32 {
        self.state.elapsed_minutes
    }

    pub fn into_audit_checked(self) -> CheckedAuditResult {
        AuditResult {
            data: self.data,
            state: AuditChecked {
                kind: AuditOutcomeKind::Continuity {
                    elapsed_minutes: self.state.elapsed_minutes,
                },
            },
        }
    }

    pub fn into_unchecked(self) -> AuditResult {
        AuditResult {
            data: self.data,
            state: Unchecked,
        }
    }

    pub(crate) fn into_data(self) -> AuditResultData {
        self.data
    }
}

impl std::ops::Deref for AuditResult<ContinuityAuditChecked> {
    type Target = AuditResultData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct VerificationResultData {
    pub proposal_rejections: Vec<ProposalRejection>,
    pub passed: bool,
    pub review: String,
}

/// Marker proving a verification result passed boundary decoding.
///
/// ```compile_fail
/// use nekos::components::review::types::VerificationChecked;
/// let _ = VerificationChecked { _private: () };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerificationChecked {
    _private: (),
}

/// Verification result with typestate tracking boundary validation.
///
/// ```compile_fail
/// use nekos::components::review::types::CheckedVerificationResult;
/// fn mutate_checked(v: &mut CheckedVerificationResult) {
///     v.review.clear();
/// }
/// ```
///
/// ```compile_fail
/// use nekos::components::review::types::CheckedVerificationResult;
/// fn deserialize_checked(raw: &str) -> CheckedVerificationResult {
///     serde_json::from_str(raw).unwrap()
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerificationResult<State = Unchecked> {
    data: VerificationResultData,
    state: State,
}

pub type CheckedVerificationResult = VerificationResult<VerificationChecked>;

impl<'de> Deserialize<'de> for VerificationResult<Unchecked> {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        Ok(Self::new(VerificationResultData::deserialize(deserializer)?))
    }
}

impl<State> Serialize for VerificationResult<State> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        self.data.serialize(serializer)
    }
}

impl VerificationResult {
    pub fn new(data: VerificationResultData) -> Self {
        Self {
            data,
            state: Unchecked,
        }
    }

    pub fn check(self) -> CheckedVerificationResult {
        VerificationResult {
            data: self.data,
            state: VerificationChecked { _private: () },
        }
    }
}

impl std::ops::Deref for VerificationResult {
    type Target = VerificationResultData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl std::ops::DerefMut for VerificationResult {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.data
    }
}

impl VerificationResult<VerificationChecked> {
    pub fn into_unchecked(self) -> VerificationResult {
        VerificationResult {
            data: self.data,
            state: Unchecked,
        }
    }
}

impl std::ops::Deref for VerificationResult<VerificationChecked> {
    type Target = VerificationResultData;
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}
