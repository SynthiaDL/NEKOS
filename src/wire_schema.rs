//! Provider-facing audit contract adjustments.
use serde_json::Value;

pub fn specialize_audit(schema: &mut Value, lane: &str) {
    let name = lane
        .strip_prefix("audit:")
        .and_then(|value| value.split(':').next())
        .or_else(|| lane.strip_prefix("audit_"));
    let Some(name) = name else {
        return;
    };
    if name != "continuity_reality" {
        if let Some(props) = schema.get_mut("properties").and_then(Value::as_object_mut) {
            props.remove("elapsed_minutes");
        }
        if let Some(required) = schema.get_mut("required").and_then(Value::as_array_mut) {
            required.retain(|value| value.as_str() != Some("elapsed_minutes"));
        }
    }
    if name != "balance" {
        if let Some(props) = schema.get_mut("properties").and_then(Value::as_object_mut) {
            props.remove("balance");
        }
        if let Some(required) = schema.get_mut("required").and_then(Value::as_array_mut) {
            required.retain(|value| value.as_str() != Some("balance"));
        }
    }
    if name != "stable_character" {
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
    pub passed: bool,
    pub review: String,
}
impl From<AuditWire> for crate::runtime_types::AuditResult {
    fn from(value: AuditWire) -> Self {
        Self {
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
