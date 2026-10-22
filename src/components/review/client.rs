//! Review request construction and wire decoding; provider transports remain business neutral.
use crate::{
    Result,
    components::review::types::{AuditResult, VerificationResult},
    inference::{
        LogicalContext,
        types::{CallOptions, ModelOutput, StructuredClient, StructuredRequest},
    },
};
use schemars::schema_for;
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub type CorrectorOutput<T> = ModelOutput<T>;
/// Business task, independent of tracing lanes and provider selection.
#[derive(strum::VariantArray, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditTask {
    General,
    Continuity,
    Character,
}
/// Build the task's business contract independently of the inference provider.
pub fn audit_schema(task: AuditTask) -> Result<Value> {
    use super::wire::{AuditWire, ContinuityAuditWire};
    Ok(match task {
        AuditTask::General | AuditTask::Character => serde_json::to_value(schema_for!(AuditWire))?,
        AuditTask::Continuity => serde_json::to_value(schema_for!(ContinuityAuditWire))?,
    })
}
/// Interpret an audit payload after the complete request schema has been checked.
/// Wire DTOs accept metadata and tool extensions that their request schema permits.
pub fn decode_audit(task: AuditTask, value: Value) -> Result<AuditResult> {
    use super::wire::{AuditWire, ContinuityAuditWire};
    Ok(match task {
        AuditTask::General | AuditTask::Character => {
            serde_json::from_value::<AuditWire>(value)?.into()
        }
        AuditTask::Continuity => serde_json::from_value::<ContinuityAuditWire>(value)?.into(),
    })
}
/// Execute an explicit audit task using its provider-independent wire contract.
pub async fn audit_task(
    client: &(impl StructuredClient + ?Sized),
    task_kind: AuditTask,
    instructions: &str,
    question: &str,
    context: &LogicalContext,
) -> Result<CorrectorOutput<AuditResult>> {
    let lane = context
        .authority
        .as_ref()
        .map_or("audit:generic", |a| a.lane.as_str());
    let schema = audit_schema(task_kind)?;
    let task = StructuredRequest {
        logical_context: Some(context.clone()),
        name: lane.into(),
        instructions: instructions.into(),
        developer_instructions: question.into(),
        input: context.input.clone(),
        schema,
        options: CallOptions::default(),
    };
    let out = crate::inference::types::execute_typed::<Value>(client, task)
        .await?
        .into_completion();
    out.try_map(|value| decode_audit(task_kind, value))
}
/// Execute verification independently of audit configuration.
pub async fn verify_context(
    client: &(impl StructuredClient + ?Sized),
    instructions: &str,
    question: &str,
    context: &LogicalContext,
) -> Result<CorrectorOutput<VerificationResult>> {
    let schema = serde_json::to_value(schema_for!(super::wire::VerificationWire))?;
    let task = StructuredRequest {
        logical_context: Some(context.clone()),
        name: "verification".into(),
        instructions: instructions.into(),
        developer_instructions: question.into(),
        input: context.input.clone(),
        schema,
        options: CallOptions::default(),
    };
    let out = crate::inference::types::execute_typed::<Value>(client, task)
        .await?
        .into_completion();
    out.try_map(|value| Ok(serde_json::from_value::<super::wire::VerificationWire>(value)?.into()))
}

#[cfg(test)]
mod wire_contract_tests {
    use super::{AuditTask, audit_schema, decode_audit};
    use crate::inference::backends::http::normalize_strict_schema_for_provider;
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
    fn audit_schemas_expose_only_task_fields_on_all_providers() {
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
            let mut strict = schema;
            normalize_strict_schema_for_provider(&mut strict);
            assert_eq!(strict["additionalProperties"], false);
            let required = strict["required"].as_array().unwrap();
            assert!(
                strict["properties"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .all(|key| required.contains(&json!(key)))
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
}

#[cfg(test)]
mod task_contract_tests {
    use super::*;
    use crate::components::{
        expression_frequency::client::recognize_expression_frequency,
        expression_style::client::recognize_expression_style,
    };
    use crate::{
        contracts::Usage,
        inference::{
            Authority, Backend, BackendFuture, BackendResponse, InferenceClient, LogicalContext,
            SessionEvents,
            types::{ModelMetrics, ModelOutput},
        },
    };
    use std::sync::{Arc, Mutex};
    struct SchemaProbe {
        schemas: Arc<Mutex<Vec<Value>>>,
    }
    impl Backend for SchemaProbe {
        fn name(&self) -> &'static str {
            "schema-probe"
        }
        fn model(&self) -> &'static str {
            "probe"
        }
        fn identity(&self) -> String {
            "schema-probe".into()
        }
        fn supports_sessions(&self) -> bool {
            false
        }
        fn generate<'a>(
            &'a self,
            request: &'a crate::inference::types::Invocation<
                crate::inference::types::OptionsChecked,
            >,
            _: &'a LogicalContext,
            _: Option<&'a str>,
            _: &'a dyn SessionEvents,
            _delivery: &'a crate::inference::Delivery<'a>,
        ) -> BackendFuture<'a, BackendResponse> {
            let request = request.request();
            Box::pin(async move {
                self.schemas.lock().unwrap().push(request.schema.clone());
                let props = &request.schema["properties"];
                let mut value = if props.get("requires_revision").is_some() {
                    serde_json::json!({"requires_revision":false,"review":"ok"})
                } else if props.get("expression_style").is_some() {
                    serde_json::json!({"expression_style":{"history":[],"candidate":{"technical":false,"evidence":""}}})
                } else {
                    serde_json::json!({"expression_frequency":{"items":[]}})
                };
                if props.get("elapsed_minutes").is_some() {
                    value["elapsed_minutes"] = 3.into();
                }
                Ok(BackendResponse {
                    output: ModelOutput {
                        value,
                        usage: Usage::ZERO,
                        metrics: ModelMetrics::default(),
                        context: (),
                    },
                    response: None,
                    handle: None,
                    physical_input_tokens: None,
                })
            })
        }
    }
    #[tokio::test]
    async fn explicit_tasks_select_schema_despite_conflicting_lane_labels() {
        let schemas = Arc::new(Mutex::new(Vec::new()));
        let client = InferenceClient::new(
            Arc::new(SchemaProbe {
                schemas: schemas.clone(),
            }),
            None,
        );
        let mut context = LogicalContext::snapshot(
            "input".into(),
            Some(Authority {
                session_id: "s".into(),
                lane: "audit:expression_frequency".into(),
                context_revision: 0,
                parent_turn_id: None,
                attempt_id: None,
                request_id: "r".into(),
                committed_turn_ids: vec![],
            }),
        );
        let continuity = audit_task(
            &client,
            AuditTask::Continuity,
            "instructions",
            "question",
            &context,
        )
        .await
        .unwrap();
        assert_eq!(continuity.value.elapsed_minutes, Some(3));
        context.authority.as_mut().unwrap().lane = "audit:continuity_reality".into();
        audit_task(
            &client,
            AuditTask::Character,
            "instructions",
            "question",
            &context,
        )
        .await
        .unwrap();
        let labels = recognize_expression_frequency(&client, "instructions", "question", &context)
            .await
            .unwrap();
        assert!(labels.value.items.is_empty());
        let expression_style =
            recognize_expression_style(&client, "instructions", "question", &context)
                .await
                .unwrap();
        assert!(expression_style.value.history.is_empty());
        let schemas = schemas.lock().unwrap();
        let continuity = &schemas[0]["properties"];
        assert!(continuity.get("elapsed_minutes").is_some());
        assert!(continuity.get("expression_frequency").is_none());
        let character = &schemas[1]["properties"];
        assert!(character.get("expression_style").is_none());
        assert!(character.get("elapsed_minutes").is_none());
        let recognition = schemas[2]["properties"].as_object().unwrap();
        assert_eq!(recognition.len(), 1);
        assert!(recognition.contains_key("expression_frequency"));
        let expression_style = schemas[3]["properties"].as_object().unwrap();
        assert_eq!(expression_style.len(), 1);
        assert!(expression_style.contains_key("expression_style"));
    }
}
