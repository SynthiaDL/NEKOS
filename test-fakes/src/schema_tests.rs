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
