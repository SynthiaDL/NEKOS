//! Provider-facing audit contract adjustments.
use serde_json::Value;

pub fn specialize_audit(schema: &mut Value, lane: &str) {
    specialize_audit_task(
        schema,
        crate::role_client::AuditTask::from_legacy_lane(lane),
    );
}

pub fn specialize_audit_task(schema: &mut Value, task: crate::role_client::AuditTask) {
    use crate::role_client::AuditTask;
    if task == AuditTask::Generic {
        return;
    }
    if task != AuditTask::Continuity {
        if let Some(props) = schema.get_mut("properties").and_then(Value::as_object_mut) {
            props.remove("elapsed_minutes");
        }
        if let Some(required) = schema.get_mut("required").and_then(Value::as_array_mut) {
            required.retain(|value| value.as_str() != Some("elapsed_minutes"));
        }
    }
    if task != AuditTask::Balance {
        if let Some(props) = schema.get_mut("properties").and_then(Value::as_object_mut) {
            props.remove("balance");
        }
        if let Some(required) = schema.get_mut("required").and_then(Value::as_array_mut) {
            required.retain(|value| value.as_str() != Some("balance"));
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
    pub proposal_rejections: Vec<crate::proposal_feedback::ProposalRejection>,
    pub requires_revision: bool,
    pub review: String,
    #[serde(default)]
    pub elapsed_minutes: Option<u32>,
    #[serde(default)]
    pub voice_style: Option<crate::voice_monitor::Assessment>,
    #[serde(default)]
    pub balance: Option<crate::balance::Recognition>,
}
#[derive(Debug, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub(crate) struct VerificationWire {
    #[serde(default)]
    pub proposal_rejections: Vec<crate::proposal_feedback::ProposalRejection>,
    pub passed: bool,
    pub review: String,
}
impl From<AuditWire> for crate::runtime_types::AuditResult {
    fn from(value: AuditWire) -> Self {
        Self {
            proposal_rejections: value.proposal_rejections,
            requires_revision: value.requires_revision,
            review: value.review,
            elapsed_minutes: value.elapsed_minutes,
            voice_style: value.voice_style,
            balance: value.balance,
        }
    }
}
impl From<VerificationWire> for crate::runtime_types::VerificationResult {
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
    use crate::model_client::normalize_strict_schema_for_provider;
    #[test]
    fn audit_lane_schemas_keep_only_meaningful_fields() {
        for lane in [
            "continuity_reality",
            "provenance_authority",
            "stable_character",
            "response_selection_drift",
            "conditional_performance",
            "interaction_continuity",
        ] {
            let mut schema =
                serde_json::to_value(schemars::schema_for!(crate::wire_schema::AuditWire)).unwrap();
            crate::wire_schema::specialize_audit(&mut schema, &format!("audit:{lane}:plan1"));
            normalize_strict_schema_for_provider(&mut schema);
            let props = schema["properties"].as_object().unwrap();
            assert_eq!(
                props.contains_key("elapsed_minutes"),
                lane == "continuity_reality"
            );
            assert_eq!(
                props.contains_key("voice_style"),
                lane == "stable_character"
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
            if lane == "continuity_reality" {
                payload["elapsed_minutes"] = 2.into();
            }
            let decoded: crate::wire_schema::AuditWire = serde_json::from_value(payload).unwrap();
            assert_eq!(
                decoded.elapsed_minutes,
                (lane == "continuity_reality").then_some(2)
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
        let audit: crate::runtime_types::AuditResult = audit.into();
        assert_eq!(audit.proposal_rejections.len(), 1);
        let verification: super::VerificationWire = serde_json::from_value(serde_json::json!({"passed":false,"review":"repair", "proposal_rejections":[rejection]})).unwrap();
        let verification: crate::runtime_types::VerificationResult = verification.into();
        assert_eq!(audit.proposal_rejections, verification.proposal_rejections);
    }
}
