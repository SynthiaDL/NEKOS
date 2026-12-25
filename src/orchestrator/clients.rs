//! Explicit per-function clients. Similar defaults never imply a runtime fallback.
use crate::components::planning::PlanningTask;
use crate::components::review::AuditId;
use crate::config::BackendKind;
use nekos_inference::ContextLimitPolicy;
use nekos_inference::backends::codex_app_server::images::ImageClient;
use nekos_inference::types::StructuredClient;
use std::collections::BTreeMap;

pub struct Clients<W, R, P> {
    pub catalog: std::sync::Arc<crate::components::adv::Catalog>,
    pub draft: W,
    pub revision: W,
    pub audits: BTreeMap<AuditId, R>,
    pub verification: R,
    pub revision_continuity: R,
    pub expression_tasks: BTreeMap<String, Box<dyn StructuredClient>>,
    pub repetition: Option<Box<dyn StructuredClient>>,
    pub adv: Option<crate::components::adv::Binding<Box<dyn StructuredClient>>>,
    pub options: Option<Box<dyn StructuredClient>>,
    pub planning: BTreeMap<PlanningTask, P>,
}
impl<W: StructuredClient, R: StructuredClient, P: StructuredClient> Clients<W, R, P> {
    pub(super) fn image_client(&self) -> Option<&ImageClient> {
        self.adv.as_ref()?.image_client()
    }

    pub(super) fn context_policies(&self) -> BTreeMap<(&str, &str), ContextLimitPolicy> {
        let mut policies = BTreeMap::new();
        for runtime in self.runtimes() {
            let backend = runtime.backend();
            policies.insert(
                (backend.name(), backend.model()),
                runtime.policy().context_limit,
            );
        }
        if let Some(image) = self.image_client() {
            policies.insert(
                (BackendKind::CodexAppServer.wire_id(), image.model_name()),
                image.context_limit(),
            );
        }
        policies
    }

    pub(crate) fn runtimes(&self) -> Vec<&nekos_inference::Runtime> {
        let mut runtimes = Vec::new();
        for c in [&self.draft, &self.revision] {
            if let Some(r) = c.runtime() {
                runtimes.push(r);
            }
        }
        for c in self
            .audits
            .values()
            .chain([&self.verification, &self.revision_continuity])
        {
            if let Some(r) = c.runtime() {
                runtimes.push(r);
            }
        }
        for client in self.expression_tasks.values() {
            if let Some(r) = client.runtime() {
                runtimes.push(r);
            }
        }
        if let Some(c) = &self.repetition
            && let Some(r) = c.runtime()
        {
            runtimes.push(r);
        }
        if let Some(selection) = &self.adv
            && let Some(r) = selection.client.runtime()
        {
            runtimes.push(r);
        }
        if let Some(director) = self.adv.as_ref().and_then(|b| b.director.as_ref())
            && let Some(r) = director.client.runtime()
        {
            runtimes.push(r);
        }
        if let Some(c) = &self.options
            && let Some(r) = c.runtime()
        {
            runtimes.push(r);
        }
        for c in self.planning.values() {
            if let Some(r) = c.runtime() {
                runtimes.push(r);
            }
        }
        runtimes
    }
}

/// Bind a component's configured request to the session that owns the physical lane.
pub(super) struct BoundClient<'a, C: ?Sized> {
    client: &'a C,
    runtime: Option<nekos_inference::Runtime>,
}
impl<'a, C: StructuredClient + ?Sized> BoundClient<'a, C> {
    pub(super) fn new(client: &'a C, lanes: &nekos_inference::SessionLanes) -> Self {
        Self {
            client,
            runtime: client.runtime().map(|r| r.with_session(lanes)),
        }
    }
}
impl<C: StructuredClient + ?Sized> StructuredClient for BoundClient<'_, C> {
    fn runtime(&self) -> Option<&nekos_inference::Runtime> {
        self.runtime.as_ref()
    }
    fn model_name(&self) -> &str {
        self.client.model_name()
    }
    fn backend_name(&self) -> &'static str {
        self.client.backend_name()
    }
    fn cache_identity(&self) -> Option<String> {
        self.client.cache_identity()
    }
    fn effective_options(
        &self,
        options: nekos_inference::types::CallOptions,
    ) -> nekos_inference::types::CallOptions {
        self.client.effective_options(options)
    }
    fn complete_native(
        &self,
        mut request: nekos_inference::types::StructuredRequest,
    ) -> nekos_inference::types::CacheFuture<
        '_,
        nekos_inference::types::NativeOutput<serde_json::Value>,
    > {
        Box::pin(async move {
            if let Some(rt) = &self.runtime {
                request.options = self.client.effective_options(request.options);
                let context = request.take_logical_context()?;
                return Ok(rt.execute(request, &context).await?.into_native());
            }
            self.client.complete_native(request).await
        })
    }
    fn complete(
        &self,
        request: nekos_inference::types::StructuredRequest,
    ) -> nekos_inference::types::CacheFuture<
        '_,
        nekos_inference::types::ModelOutput<serde_json::Value>,
    > {
        if self.runtime.is_none() {
            return self.client.complete(request);
        }
        Box::pin(async move { Ok(self.complete_native(request).await?.into_completion()) })
    }
}

/// Wrap a session-bound client with a shared prefix group when explicit cross-session caching applies.
pub(super) struct PrefixClient<'a, C: ?Sized>(
    pub(super) &'a C,
    pub(super) Option<&'a nekos_inference::PrefixGroup>,
);

impl<C: StructuredClient + ?Sized> StructuredClient for PrefixClient<'_, C> {
    fn effective_options(
        &self,
        options: nekos_inference::types::CallOptions,
    ) -> nekos_inference::types::CallOptions {
        self.0.effective_options(options)
    }
    fn runtime(&self) -> Option<&nekos_inference::Runtime> {
        self.0.runtime()
    }
    fn cache_identity(&self) -> Option<String> {
        self.0.cache_identity()
    }
    fn backend_name(&self) -> &'static str {
        self.0.backend_name()
    }
    fn model_name(&self) -> &str {
        self.0.model_name()
    }
    fn complete_native(
        &self,
        mut request: nekos_inference::types::StructuredRequest,
    ) -> nekos_inference::types::CacheFuture<
        '_,
        nekos_inference::types::NativeOutput<serde_json::Value>,
    > {
        Box::pin(async move {
            if let Some(group) = self.1 {
                request.options = self.0.effective_options(request.options);
                let context = request.take_logical_context()?;
                return Ok(group
                    .execute(
                        self.0.runtime().expect("bound prefix runtime"),
                        request,
                        &context,
                    )
                    .await?
                    .into_native());
            }
            self.0.complete_native(request).await
        })
    }
    fn complete(
        &self,
        request: nekos_inference::types::StructuredRequest,
    ) -> nekos_inference::types::CacheFuture<
        '_,
        nekos_inference::types::ModelOutput<serde_json::Value>,
    > {
        Box::pin(async move { Ok(self.complete_native(request).await?.into_completion()) })
    }
}
