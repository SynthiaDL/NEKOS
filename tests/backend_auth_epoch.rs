use nekos_inference::{
    Backend, BackendFuture, BackendResponse, Delivery, Error, InferenceClient, LogicalContext,
    SessionEvents,
    types::{
        CallOptions, Invocation, ModelMetrics, ModelOutput, OptionsChecked, StructuredClient,
        StructuredRequest,
    },
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

struct ChangingBackend {
    valid: AtomicBool,
    calls: AtomicUsize,
    invalidations: AtomicUsize,
}
impl Backend for ChangingBackend {
    fn name(&self) -> &'static str {
        "epoch-fixture"
    }
    fn model(&self) -> &'static str {
        "fixture"
    }
    fn identity(&self) -> String {
        "epoch-fixture-v1".into()
    }
    fn policy(&self) -> nekos_inference::SessionPolicy {
        nekos_inference::SessionPolicy::new(
            false,
            nekos_inference::ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap(),
            None,
        )
    }
    fn supports_sessions(&self) -> bool {
        false
    }
    fn check_configuration(&self) -> nekos_inference::Result<()> {
        if self.valid.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(Error::InvalidConfiguration("authentication changed".into()))
        }
    }
    fn invalidate_configuration(&self) -> BackendFuture<'_, ()> {
        Box::pin(async {
            self.invalidations.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
    }
    fn generate<'a>(
        &'a self,
        _request: &'a Invocation<OptionsChecked>,
        _context: &'a LogicalContext,
        _handle: Option<&'a str>,
        _events: &'a mut dyn SessionEvents,
        _delivery: &'a Delivery<'a>,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.valid.store(false, Ordering::SeqCst);
            Ok(BackendResponse {
                physical_input_tokens: Some(1),
                handle: None,
                response: None,
                output: ModelOutput {
                    value: serde_json::json!({"ok":true}),
                    usage: nekos_contracts::Usage::ZERO,
                    metrics: ModelMetrics::default(),
                    input: Some("test".into()),
                    context: (),
                },
            })
        })
    }
}

#[tokio::test]
async fn authentication_change_discards_in_flight_result_and_disables_cache_replay() {
    let backend = Arc::new(ChangingBackend {
        valid: AtomicBool::new(true),
        calls: AtomicUsize::new(0),
        invalidations: AtomicUsize::new(0),
    });
    let storage = nekos_storage::Storage::open_in_memory().await.unwrap();
    let client = InferenceClient::new(backend.clone(), storage);
    let request = StructuredRequest {
        name: "epoch".into(),
        instructions: "test".into(),
        input: "test".into(),
        logical_context: None,
        schema: serde_json::json!({"type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"],"additionalProperties":false}),
        options: CallOptions::default(),
    };
    assert!(client.cache_identity().is_some());
    assert!(client.complete(request.clone()).await.is_err());
    assert!(client.cache_identity().is_none());
    assert!(client.complete(request).await.is_err());
    assert_eq!(backend.calls.load(Ordering::SeqCst), 1);
    assert_eq!(backend.invalidations.load(Ordering::SeqCst), 2);
}
