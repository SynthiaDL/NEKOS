use super::{AuditTask, audit_schema, decode_audit};
use serde_json::{Value, json};
use strum::VariantArray;

#[test]
fn continuity_requires_non_null_nonnegative_integer_time() {
    let schema = audit_schema(AuditTask::Continuity).unwrap();
    let base = json!({"requires_revision":false,"review":"ok"});
    assert!(jsonschema::validate(&schema, &base).is_err());
    assert!(decode_audit(AuditTask::Continuity, base.clone()).is_err());
    for invalid in [Value::Null, json!(-1), json!(1.5)] {
        let mut payload = base.clone();
        payload["elapsed_minutes"] = invalid;
        assert!(
            jsonschema::validate(&schema, &payload).is_err(),
            "{payload}"
        );
        assert!(decode_audit(AuditTask::Continuity, payload).is_err());
    }
    // The generated uint32 format does not impose a JSON Schema maximum;
    // the typed decoder enforces the Rust integer range at the wire boundary.
    let mut overflow = base.clone();
    overflow["elapsed_minutes"] = json!(4_294_967_296_u64);
    assert!(decode_audit(AuditTask::Continuity, overflow).is_err());
    for minutes in [0, 3, u32::MAX] {
        let mut payload = base.clone();
        payload["elapsed_minutes"] = json!(minutes);
        jsonschema::validate(&schema, &payload).unwrap();
        let result = decode_audit(AuditTask::Continuity, payload).unwrap();
        assert_eq!(result.elapsed_minutes, Some(minutes));
    }
}

#[test]
fn audit_schemas_expose_only_task_fields() {
    for &task in AuditTask::VARIANTS {
        let schema = audit_schema(task).unwrap();
        let props = schema["properties"].as_object().unwrap();
        assert_eq!(
            props.contains_key("elapsed_minutes"),
            task == AuditTask::Continuity
        );
        for key in ["proposal_rejections", "requires_revision", "review"] {
            assert!(props.contains_key(key));
        }
        assert_eq!(
            props.len(),
            if task == AuditTask::Continuity { 4 } else { 3 }
        );
        if task != AuditTask::Continuity {
            let result =
                decode_audit(task, json!({"requires_revision":false,"review":"ok"})).unwrap();
            assert_eq!(result.elapsed_minutes, None);
        }
    }
}

#[test]
fn validated_tool_extensions_and_provider_metadata_decode_without_losing_feedback() {
    let rejection = json!({"proposal_ref":"payoff:h:turn-3","scope":"current_proposal", "faulty_premise":"approval refutes complaint", "basis":"distinct claims", "future_impact":null});
    for &task in AuditTask::VARIANTS {
        let mut schema = audit_schema(task).unwrap();
        schema["properties"]["claims"] = json!({"type":"array","items":{"type":"string"}});
        let mut payload = json!({"requires_revision":true,"review":"repair","proposal_rejections":[rejection],"claims":["evidence"],"provider_metadata":"ignored"});
        if task == AuditTask::Continuity {
            payload["elapsed_minutes"] = json!(2);
        }
        jsonschema::validate(&schema, &payload).unwrap();
        let result = decode_audit(task, payload).unwrap();
        assert!(result.requires_revision);
        assert_eq!(result.review, "repair");
        assert_eq!(result.proposal_rejections.len(), 1);
        assert_eq!(
            result.elapsed_minutes,
            (task == AuditTask::Continuity).then_some(2)
        );
    }
}

#[test]
fn unified_contract_rejects_outcome_payloads() {
    for &task in AuditTask::VARIANTS {
        let payload = json!({"outcome":"pass","content":"ok","elapsed_minutes":2});
        assert!(jsonschema::validate(&audit_schema(task).unwrap(), &payload).is_err());
        assert!(decode_audit(task, payload).is_err());
    }
}
