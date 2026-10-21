//! Heterogeneous planning doubles share observations only within tests.
use nekos::inference::{
    BackendFuture, Runtime,
    types::{CallOptions, ModelOutput, NativeOutput, StructuredClient, StructuredRequest},
};
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone)]
pub struct TestPlanningClient(pub Arc<dyn StructuredClient>);

impl StructuredClient for TestPlanningClient {
    fn runtime(&self) -> Option<&Runtime> {
        self.0.runtime()
    }

    fn effective_options(&self, options: CallOptions) -> CallOptions {
        self.0.effective_options(options)
    }

    fn cache_identity(&self) -> Option<String> {
        self.0.cache_identity()
    }

    fn model_name(&self) -> &str {
        self.0.model_name()
    }

    fn backend_name(&self) -> &'static str {
        self.0.backend_name()
    }

    fn complete_native(
        &self,
        request: StructuredRequest,
    ) -> BackendFuture<'_, NativeOutput<Value>> {
        self.0.complete_native(request)
    }

    fn complete(&self, request: StructuredRequest) -> BackendFuture<'_, ModelOutput<Value>> {
        self.0.complete(request)
    }
}
