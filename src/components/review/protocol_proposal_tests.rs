use super::{AuditTask, decode_audit, decode_verification};

#[test]
fn shared_wires_preserve_rejection_feedback() {
    let rejection = serde_json::json!({"proposal_ref":"payoff:h:turn-3","scope":"current_proposal", "faulty_premise":"approval refutes complaint", "basis":"distinct claims", "future_impact":null});
    let payload = serde_json::json!({"requires_revision":true,"review":"repair", "proposal_rejections":[rejection]});
    let audit = decode_audit(AuditTask::General, payload.clone()).unwrap();
    assert_eq!(audit.proposal_rejections.len(), 1);
    let verification = decode_verification(payload).unwrap();
    assert!(!verification.passed);
    assert_eq!(audit.proposal_rejections, verification.proposal_rejections);
}
