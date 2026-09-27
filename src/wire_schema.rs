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
}
