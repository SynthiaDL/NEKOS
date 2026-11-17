//! Provider-compatible JSON Schema normalization.
use serde_json::Value;

pub(crate) fn normalize_schema_for_provider(value: &mut Value) {
    match value {
        Value::Object(object) => {
            object.remove("$schema");
            if let Some(variants) = object.remove("oneOf") {
                object.insert("anyOf".into(), variants);
            }
            for child in object.values_mut() {
                normalize_schema_for_provider(child);
            }
        }
        Value::Array(items) => {
            for item in items {
                normalize_schema_for_provider(item);
            }
        }
        _ => {}
    }
}

pub(crate) fn normalize_strict_schema_for_provider(value: &mut Value) {
    normalize_schema_for_provider(value);
    close_object_schemas(value);
}

fn close_object_schemas(value: &mut Value) {
    match value {
        Value::Object(object) => {
            for child in object.values_mut() {
                close_object_schemas(child);
            }
            if object.get("type").and_then(Value::as_str) == Some("object") {
                object.insert("additionalProperties".into(), Value::Bool(false));
                if let Some(properties) = object.get("properties").and_then(Value::as_object) {
                    let required = properties.keys().cloned().map(Value::String).collect();
                    object.insert("required".into(), Value::Array(required));
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                close_object_schemas(item);
            }
        }
        _ => {}
    }
}
