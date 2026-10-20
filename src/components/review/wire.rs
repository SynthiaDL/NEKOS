//! Provider-facing audit contract adjustments.
use serde_json::Value;

pub fn specialize_audit_task(
    schema: &mut Value,
    task: crate::components::review::client::AuditTask,
) {
    use crate::components::review::client::AuditTask;
    if task != AuditTask::Continuity {
        if let Some(props) = schema.get_mut("properties").and_then(Value::as_object_mut) {
            props.remove("elapsed_minutes");
        }
        if let Some(required) = schema.get_mut("required").and_then(Value::as_array_mut) {
            required.retain(|value| value.as_str() != Some("elapsed_minutes"));
        }
    }
    if task != AuditTask::Character {
        if let Some(props) = schema.get_mut("properties").and_then(Value::as_object_mut) {
            props.remove("voice_style");
        }
        if let Some(required) = schema.get_mut("required").and_then(Value::as_array_mut) {
            required.retain(|value| value.as_str() != Some("voice_style"));
        }
    }
}

/// Shared process-backend wire shape; provider strictness is enforced on its schema.
#[derive(Debug, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub(crate) struct AuditWire {
    #[serde(default)]
    pub proposal_rejections: Vec<crate::domain::proposal_feedback::ProposalRejection>,
    pub requires_revision: bool,
    pub review: String,
    #[serde(default)]
    pub elapsed_minutes: Option<u32>,
    #[serde(default)]
    pub voice_style: Option<crate::domain::voice_monitor::Assessment>,
}
#[derive(Debug, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub(crate) struct VerificationWire {
    #[serde(default)]
    pub proposal_rejections: Vec<crate::domain::proposal_feedback::ProposalRejection>,
    pub passed: bool,
    pub review: String,
}
impl From<AuditWire> for crate::components::review::types::AuditResult {
    fn from(value: AuditWire) -> Self {
        Self {
            proposal_rejections: value.proposal_rejections,
            requires_revision: value.requires_revision,
            review: value.review,
            elapsed_minutes: value.elapsed_minutes,
            voice_style: value.voice_style,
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
mod tests {
    use crate::inference::backends::http::normalize_strict_schema_for_provider;
    #[test]
    fn audit_lane_schemas_keep_only_meaningful_fields() {
        use crate::components::review::client::AuditTask;
        for task in [
            AuditTask::Continuity,
            AuditTask::Character,
            AuditTask::General,
        ] {
            let mut schema = serde_json::to_value(schemars::schema_for!(
                crate::components::review::wire::AuditWire
            ))
            .unwrap();
            crate::components::review::wire::specialize_audit_task(&mut schema, task);
            normalize_strict_schema_for_provider(&mut schema);
            let props = schema["properties"].as_object().unwrap();
            assert_eq!(
                props.contains_key("elapsed_minutes"),
                task == AuditTask::Continuity
            );
            assert_eq!(
                props.contains_key("voice_style"),
                task == AuditTask::Character
            );
            assert!(!props.contains_key("balance"));
            assert!(props.contains_key("requires_revision") && props.contains_key("review"));
            assert!(props.contains_key("proposal_rejections"));
            let required = schema["required"].as_array().unwrap();
            assert_eq!(required.len(), props.len());
            assert!(
                props
                    .keys()
                    .all(|key| required.contains(&serde_json::json!(key)))
            );
            assert_eq!(schema["additionalProperties"], false);
            let mut payload = serde_json::json!({"requires_revision": false, "review": "pass"});
            if task == AuditTask::Continuity {
                payload["elapsed_minutes"] = 2.into();
            }
            let decoded: crate::components::review::wire::AuditWire =
                serde_json::from_value(payload).unwrap();
            assert_eq!(
                decoded.elapsed_minutes,
                (task == AuditTask::Continuity).then_some(2)
            );
        }
    }
}

#[cfg(test)]
mod proposal_tests {
    #[test]
    fn shared_wires_preserve_rejection_feedback() {
        let rejection = serde_json::json!({"proposal_ref":"payoff:h:turn-3","scope":"current_proposal", "faulty_premise":"approval refutes complaint", "basis":"distinct claims", "future_impact":null});
        let audit: super::AuditWire = serde_json::from_value(serde_json::json!({"requires_revision":true,"review":"repair", "proposal_rejections":[rejection.clone()]})).unwrap();
        let audit: crate::components::review::types::AuditResult = audit.into();
        assert_eq!(audit.proposal_rejections.len(), 1);
        let verification: super::VerificationWire = serde_json::from_value(serde_json::json!({"passed":false,"review":"repair", "proposal_rejections":[rejection]})).unwrap();
        let verification: crate::components::review::types::VerificationResult =
            verification.into();
        assert_eq!(audit.proposal_rejections, verification.proposal_rejections);
    }
}
