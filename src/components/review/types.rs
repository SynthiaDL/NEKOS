//! Audit and verification response contracts.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AuditResult {
    #[serde(default)]
    pub proposal_rejections: Vec<crate::components::planning::proposals::ProposalRejection>,
    pub requires_revision: bool,
    pub review: String,
    #[serde(default)]
    pub elapsed_minutes: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct VerificationResult {
    #[serde(default)]
    pub proposal_rejections: Vec<crate::components::planning::proposals::ProposalRejection>,
    pub passed: bool,
    pub review: String,
}
