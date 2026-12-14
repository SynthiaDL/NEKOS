use super::*;
use crate::components::expression_tasks::client::recognize;

use nekos_contracts::Usage;
use nekos_inference::{
    Authority, Backend, BackendFuture, BackendResponse, CacheStrategy, InferenceClient,
    LogicalContext, SessionEvents, SessionSyncInput, SingleSessionTransport,
    types::{ModelMetrics, ModelOutput},
};
use std::sync::{Arc, Mutex};
struct SchemaProbe {
    schemas: Mutex<Vec<Value>>,
}
impl SingleSessionTransport for SchemaProbe {
    fn generate_session<'a>(
        &'a self,
        request: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        _: &'a LogicalContext,
        _: Option<&'a str>,
        _: SessionSyncInput<'a>,
        _: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse> {
        let request = request.request();
        Box::pin(async move {
            self.schemas.lock().unwrap().push(request.schema.clone());
            let props = &request.schema["properties"];
            let mut value = if props.get("requires_revision").is_some() {
                serde_json::json!({"requires_revision":false,"review":"ok"})
            } else {
                serde_json::json!({"rules":[]})
            };
            if props.get("elapsed_minutes").is_some() {
                value["elapsed_minutes"] = 3.into();
            }
            Ok(BackendResponse {
                output: ModelOutput {
                    value,
                    usage: Usage::ZERO,
                    metrics: ModelMetrics::default(),
                    input: None,
                    context: (),
                },
                response: None,
                handle: None,
                physical_input_tokens: None,
            })
        })
    }

    fn prewarm_session<'a>(
        &'a self,
        _: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        _: &'a LogicalContext,
        _: SessionSyncInput<'a>,
        _: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async { unreachable!("prewarm not used") })
    }
}
impl Backend for SchemaProbe {
    fn cache_strategy(&self) -> CacheStrategy<'_> {
        CacheStrategy::SingleSessionOnly(self)
    }
    fn name(&self) -> &'static str {
        "schema-probe"
    }
    fn model(&self) -> &'static str {
        "probe"
    }
    fn identity(&self) -> String {
        "schema-probe".into()
    }
    fn policy(&self) -> nekos_inference::SessionPolicy {
        nekos_inference::SessionPolicy::new(
            nekos_inference::ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap(),
        )
    }
}
#[tokio::test]
async fn explicit_tasks_select_schema_despite_conflicting_lane_labels() {
    let probe = Arc::new(SchemaProbe {
        schemas: Mutex::default(),
    });
    let storage = nekos_storage::Storage::open_in_memory().await.unwrap();
    let client = InferenceClient::new(probe.clone(), storage);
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
    let continuity = audit_task(&client, AuditTask::Continuity, "instructions", &context)
        .await
        .unwrap();
    assert_eq!(continuity.value.elapsed_minutes, Some(3));
    context.authority.as_mut().unwrap().lane = "audit:continuity_provenance".into();
    audit_task(&client, AuditTask::Character, "instructions", &context)
        .await
        .unwrap();
    let labels = recognize(&client, "instructions", context.clone())
        .await
        .unwrap();
    assert!(labels.value.is_empty());
    let schemas = probe.schemas.lock().unwrap();
    let continuity = &schemas[0]["properties"];
    assert!(continuity.get("elapsed_minutes").is_some());
    assert!(continuity.get("expression_frequency").is_none());
    let character = &schemas[1]["properties"];
    assert!(character.get("expression_style").is_none());
    assert!(character.get("elapsed_minutes").is_none());
    let recognition = schemas[2]["properties"].as_object().unwrap();
    assert_eq!(recognition.len(), 1);
    assert!(recognition.contains_key("rules"));
}
