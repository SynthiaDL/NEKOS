//! Local transport fixtures exercise experimental schemas without external backend calls.
use nekos::components::review::{client::AuditTask, requests::AuditRequest};
use nekos_contracts::Usage;
use nekos_inference::{
    Backend, BackendFuture, BackendResponse, CacheStrategy, ContextLimitPolicy, InferenceClient,
    LogicalContext, SessionEvents, SessionPolicy, SessionSyncInput, SingleSessionTransport,
    types::{CallOptions, ConfiguredClient, Invocation, ModelMetrics, ModelOutput, OptionsChecked},
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

struct RecordedRequest {
    schema: Value,
    options: CallOptions,
    input: String,
}

struct MockTransport {
    response: Value,
    recorded: Mutex<Option<RecordedRequest>>,
}

impl SingleSessionTransport for MockTransport {
    fn generate_session<'a>(
        &'a self,
        request: &'a Invocation<OptionsChecked>,
        context: &'a LogicalContext,
        _: Option<&'a str>,
        _: SessionSyncInput<'a>,
        _: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse> {
        let req = request.request();
        *self.recorded.lock().unwrap() = Some(RecordedRequest {
            schema: req.schema.clone(),
            options: req.options.clone(),
            input: context.input.text().into_owned(),
        });
        let value = self.response.clone();
        Box::pin(async move {
            Ok(BackendResponse {
                sealed_prefix_count: None,
                output: ModelOutput {
                    value,
                    usage: Usage {
                        input_tokens: 100,
                        cached_input_tokens: 80,
                        cache_write_input_tokens: 15,
                        output_tokens: 30,
                        reasoning_tokens: 20,
                        total_tokens: 130,
                        ..Usage::ZERO
                    },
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
        _: &'a Invocation<OptionsChecked>,
        _: &'a LogicalContext,
        _: SessionSyncInput<'a>,
        _: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async { unreachable!("prewarm not used") })
    }
}

impl Backend for MockTransport {
    fn cache_strategy(&self) -> CacheStrategy<'_> {
        CacheStrategy::SingleSessionOnly(self)
    }

    fn name(&self) -> &'static str {
        "claude-code"
    }

    fn model(&self) -> &'static str {
        "model"
    }

    fn identity(&self) -> String {
        "mock-claim-ledger".into()
    }

    fn policy(&self) -> SessionPolicy {
        SessionPolicy::new(ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap())
    }
}

#[tokio::test]
async fn experimental_schema_keeps_task_contract_and_configured_options() {
    for (task, valid_claims) in [
        (AuditTask::General, true),
        (AuditTask::Continuity, true),
        (AuditTask::Character, false),
    ] {
        let mut value = json!({"requires_revision":false,"review":"ok","proposal_rejections":[]});
        if task == AuditTask::Continuity {
            value["elapsed_minutes"] = 7.into();
        }
        value["claims"] = if valid_claims {
            json!([])
        } else {
            json!([{"quote":"claim", "basis":"evidence", "literal":"invalid"}])
        };
        let transport = Arc::new(MockTransport {
            response: value,
            recorded: Mutex::new(None),
        });
        let storage = nekos_storage::Storage::open_in_memory().await.unwrap();
        let client = ConfiguredClient::new(
            InferenceClient::new(transport.clone(), storage),
            CallOptions {
                thinking_enabled: Some(true),
                reasoning_effort: Some("medium".into()),
            },
        );
        let input = AuditRequest {
            task,
            instructions: "audit".into(),
            context: LogicalContext::snapshot("frozen input".into(), None),
        };
        let result = nekos_tools::claim_ledger::audit(&client, &input).await;
        assert_eq!(result.is_ok(), valid_claims);
        if let Ok(output) = result {
            assert!(!output.value.requires_revision);
            assert_eq!(
                output.value.elapsed_minutes,
                (task == AuditTask::Continuity).then_some(7)
            );
            assert_eq!(output.usage.input_tokens, 100);
        }
        let recorded = transport.recorded.lock().unwrap().take().unwrap();
        assert!(recorded.schema["properties"].get("claims").is_some());
        assert_eq!(
            recorded.schema["properties"]
                .get("elapsed_minutes")
                .is_some(),
            task == AuditTask::Continuity
        );
        assert_eq!(recorded.input, "frozen input");
        assert_eq!(recorded.options.thinking_enabled, Some(true));
        assert_eq!(recorded.options.reasoning_effort.as_deref(), Some("medium"));
    }
}
