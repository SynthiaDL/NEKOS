//! Deterministic, business-neutral minimal valid JSON generator for JSON Schema.

use serde_json::{Map, Number, Value};

const MAX_DEPTH: usize = 32;

/// Generate a deterministic minimal JSON value that satisfies `schema`.
pub fn minimal_valid_value(schema: &Value) -> Value {
    generate(schema, schema, 0)
}

fn generate(root: &Value, node: &Value, depth: usize) -> Value {
    if depth > MAX_DEPTH {
        return Value::Null;
    }
    let Some(object) = node.as_object() else {
        return Value::Null;
    };

    if let Some(reference) = object.get("$ref").and_then(Value::as_str)
        && let Some(target) = resolve_pointer(root, reference)
    {
        return generate(root, target, depth + 1);
    }

    if let Some(constant) = object.get("const") {
        return constant.clone();
    }

    if let Some(variants) = object.get("enum").and_then(Value::as_array)
        && let Some(first) = variants.first()
    {
        return first.clone();
    }

    for combinator in ["anyOf", "oneOf"] {
        if let Some(branches) = object.get(combinator).and_then(Value::as_array)
            && !branches.is_empty()
        {
            if branches.iter().any(is_null_branch) {
                return Value::Null;
            }
            return generate(root, &branches[0], depth + 1);
        }
    }

    if let Some(all_of) = object.get("allOf").and_then(Value::as_array)
        && !all_of.is_empty()
    {
        let mut merged = Map::new();
        for branch in all_of {
            if let Value::Object(map) = generate(root, branch, depth + 1) {
                merged.extend(map);
            }
        }
        if !merged.is_empty() {
            return Value::Object(merged);
        }
        return generate(root, &all_of[0], depth + 1);
    }

    match object.get("type") {
        Some(Value::String(kind)) => generate_for_type(root, object, kind, depth),
        Some(Value::Array(kinds)) => {
            if kinds.iter().any(|k| k.as_str() == Some("null")) {
                return Value::Null;
            }
            kinds
                .iter()
                .find_map(Value::as_str)
                .map_or(Value::Null, |kind| {
                    generate_for_type(root, object, kind, depth)
                })
        }
        _ => {
            if object.contains_key("properties") || object.contains_key("required") {
                generate_object(root, object, depth)
            } else if object.contains_key("items") {
                generate_array(root, object, depth)
            } else {
                Value::Null
            }
        }
    }
}

fn is_null_branch(branch: &Value) -> bool {
    branch.get("type").and_then(Value::as_str) == Some("null")
        || branch.get("const").is_some_and(Value::is_null)
}

fn generate_for_type(
    root: &Value,
    object: &Map<String, Value>,
    kind: &str,
    depth: usize,
) -> Value {
    match kind {
        "boolean" => Value::Bool(false),
        "integer" => Value::Number(minimal_integer(object)),
        "number" => Value::Number(minimal_number(object)),
        "string" => Value::String(minimal_string(object)),
        "array" => generate_array(root, object, depth),
        "object" => generate_object(root, object, depth),
        _ => Value::Null,
    }
}

fn minimal_integer(object: &Map<String, Value>) -> Number {
    if let Some(min) = object.get("minimum").and_then(Value::as_i64) {
        return Number::from(min);
    }
    if let Some(min) = object.get("minimum").and_then(Value::as_u64) {
        return Number::from(min);
    }
    if let Some(excl) = object.get("exclusiveMinimum").and_then(Value::as_i64) {
        return Number::from(excl.saturating_add(1));
    }
    if let Some(max) = object.get("maximum").and_then(Value::as_i64)
        && max < 0
    {
        return Number::from(max);
    }
    Number::from(0)
}

fn minimal_number(object: &Map<String, Value>) -> Number {
    if let Some(min) = object.get("minimum").and_then(Value::as_f64)
        && let Some(number) = Number::from_f64(min)
    {
        return number;
    }
    if let Some(excl) = object.get("exclusiveMinimum").and_then(Value::as_f64)
        && let Some(number) = Number::from_f64(excl + 1.0)
    {
        return number;
    }
    if let Some(max) = object.get("maximum").and_then(Value::as_f64)
        && max < 0.0
        && let Some(number) = Number::from_f64(max)
    {
        return number;
    }
    Number::from(0)
}

fn minimal_string(object: &Map<String, Value>) -> String {
    let min_length = object
        .get("minLength")
        .and_then(Value::as_u64)
        .and_then(|v| usize::try_from(v).ok())
        .unwrap_or(0);
    "a".repeat(min_length)
}

fn generate_array(root: &Value, object: &Map<String, Value>, depth: usize) -> Value {
    let min_items = object
        .get("minItems")
        .and_then(Value::as_u64)
        .and_then(|v| usize::try_from(v).ok())
        .unwrap_or(0);
    if min_items == 0 {
        return Value::Array(Vec::new());
    }
    let item_schema = object.get("items").unwrap_or(&Value::Null);
    let items = (0..min_items)
        .map(|_| generate(root, item_schema, depth + 1))
        .collect();
    Value::Array(items)
}

fn generate_object(root: &Value, object: &Map<String, Value>, depth: usize) -> Value {
    let properties = object.get("properties").and_then(Value::as_object);
    let mut result = Map::new();
    if let Some(required) = object.get("required").and_then(Value::as_array) {
        for key in required.iter().filter_map(Value::as_str) {
            let value = properties
                .and_then(|props| props.get(key))
                .map_or(Value::Null, |prop_schema| {
                    generate(root, prop_schema, depth + 1)
                });
            result.insert(key.to_owned(), value);
        }
    }
    Value::Object(result)
}

fn resolve_pointer<'a>(root: &'a Value, reference: &str) -> Option<&'a Value> {
    let pointer = reference.strip_prefix('#')?;
    if pointer.is_empty() {
        return Some(root);
    }
    root.pointer(pointer)
}

#[cfg(test)]
mod tests {
    use super::minimal_valid_value;
    use serde_json::json;

    #[test]
    fn generates_valid_values_for_strict_nested_schemas() {
        let schemas = [
            json!({
                "type": "object",
                "properties": {
                    "narrative": { "type": "string", "minLength": 1 }
                },
                "required": ["narrative"],
                "additionalProperties": false
            }),
            json!({
                "type": "object",
                "properties": {
                    "requires_revision": { "type": "boolean" },
                    "review": { "type": "string" },
                    "elapsed_minutes": { "type": ["integer", "null"], "minimum": 0 },
                    "proposal_rejections": {
                        "type": "array",
                        "items": { "$ref": "#/$defs/Rejection" }
                    },
                    "kind": { "enum": ["alpha", "beta"] }
                },
                "required": ["requires_revision", "review", "elapsed_minutes", "proposal_rejections", "kind"],
                "additionalProperties": false,
                "$defs": {
                    "Rejection": {
                        "type": "object",
                        "properties": {
                            "id": { "type": "string", "minLength": 2 },
                            "count": { "type": "integer", "minimum": 1 }
                        },
                        "required": ["id", "count"],
                        "additionalProperties": false
                    }
                }
            }),
            json!({
                "type": "object",
                "properties": {
                    "items": {
                        "type": "array",
                        "minItems": 2,
                        "items": { "type": "integer", "minimum": 5 }
                    },
                    "optional_note": {
                        "anyOf": [
                            { "type": "string" },
                            { "type": "null" }
                        ]
                    }
                },
                "required": ["items", "optional_note"],
                "additionalProperties": false
            }),
        ];

        for schema in schemas {
            let value = minimal_valid_value(&schema);
            let validator = jsonschema::validator_for(&schema).unwrap();
            assert!(
                validator.is_valid(&value),
                "generated value {value} did not satisfy schema {schema}"
            );
        }
    }
}
