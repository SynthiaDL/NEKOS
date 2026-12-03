use nekos_inference::{
    Backend, BackendFuture, BackendResponse, CacheStrategy, Error, InferenceClient,
    LogicalContext, SessionEvents, SessionSyncInput, SingleSessionTransport,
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
impl SingleSessionTransport for ChangingBackend {
    fn generate_session<'a>(
        &'a self,
        _request: &'a Invocation<OptionsChecked>,
        _context: &'a LogicalContext,
        _handle: Option<&'a str>,
        _sync: SessionSyncInput<'a>,
        _events: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.valid.store(false, Ordering::SeqCst);
            Ok(BackendResponse {
                sealed_prefix_count: None,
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

    fn prewarm_session<'a>(
        &'a self,
        _request: &'a Invocation<OptionsChecked>,
        _context: &'a LogicalContext,
        _sync: SessionSyncInput<'a>,
        _events: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async { unreachable!("prewarm not used") })
    }
}
impl Backend for ChangingBackend {
    fn cache_strategy(&self) -> CacheStrategy<'_> {
        CacheStrategy::SingleSessionOnly(self)
    }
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
            nekos_inference::ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap(),
        )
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
