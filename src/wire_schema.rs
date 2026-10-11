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
