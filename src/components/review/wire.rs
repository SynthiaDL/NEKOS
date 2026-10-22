//! Provider-independent audit and verification wire contracts.
/// Common audit response; provider strictness is enforced on its schema.
#[derive(Debug, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub(crate) struct AuditWire {
    #[serde(default)]
    pub proposal_rejections: Vec<crate::components::planning::proposals::ProposalRejection>,
    pub requires_revision: bool,
    pub review: String,
}
/// Continuity audits must provide the narrative's elapsed time as a non-null integer.
#[derive(Debug, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub(crate) struct ContinuityAuditWire {
    #[serde(default)]
    pub proposal_rejections: Vec<crate::components::planning::proposals::ProposalRejection>,
    pub requires_revision: bool,
    pub review: String,
    pub elapsed_minutes: u32,
}
#[derive(Debug, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub(crate) struct VerificationWire {
    #[serde(default)]
    pub proposal_rejections: Vec<crate::components::planning::proposals::ProposalRejection>,
    pub passed: bool,
    pub review: String,
}
impl From<AuditWire> for crate::components::review::types::AuditResult {
    fn from(value: AuditWire) -> Self {
        Self {
            proposal_rejections: value.proposal_rejections,
            requires_revision: value.requires_revision,
            review: value.review,
            elapsed_minutes: None,
        }
    }
}
impl From<ContinuityAuditWire> for crate::components::review::types::AuditResult {
    fn from(value: ContinuityAuditWire) -> Self {
        Self {
            proposal_rejections: value.proposal_rejections,
            requires_revision: value.requires_revision,
            review: value.review,
            elapsed_minutes: Some(value.elapsed_minutes),
        }
    }
}
impl From<VerificationWire> for crate::components::review::types::VerificationResult {
    fn from(value: VerificationWire) -> Self {
        Self {
            proposal_rejections: value.proposal_rejections,
            passed: value.passed,
            review: value.review,
        }
    }
}

#[cfg(test)]
mod proposal_tests {
    #[test]
    fn shared_wires_preserve_rejection_feedback() {
        let rejection = serde_json::json!({"proposal_ref":"payoff:h:turn-3","scope":"current_proposal", "faulty_premise":"approval refutes complaint", "basis":"distinct claims", "future_impact":null});
        let audit: super::AuditWire = serde_json::from_value(serde_json::json!({"requires_revision":true,"review":"repair", "proposal_rejections":[rejection]})).unwrap();
        let audit: crate::components::review::types::AuditResult = audit.into();
        assert_eq!(audit.proposal_rejections.len(), 1);
        let verification: super::VerificationWire = serde_json::from_value(serde_json::json!({"passed":false,"review":"repair", "proposal_rejections":[rejection]})).unwrap();
        let verification: crate::components::review::types::VerificationResult =
            verification.into();
        assert_eq!(audit.proposal_rejections, verification.proposal_rejections);
    }
}
