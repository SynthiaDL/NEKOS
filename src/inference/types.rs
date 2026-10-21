//! Provider-independent structured requests and completion metadata.
use crate::contracts::Usage;
use crate::inference::{Error, Result};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{borrow::Cow, future::Future, pin::Pin, sync::Arc};
#[derive(Debug, Clone)]
pub struct ModelOutput<T, C = ()> {
    pub value: T,
    pub usage: Usage,
    pub metrics: ModelMetrics,
    pub context: C,
}
impl<T, C> ModelOutput<T, C> {
    pub fn try_map<U, E>(
        self,
        f: impl FnOnce(T) -> std::result::Result<U, E>,
    ) -> std::result::Result<ModelOutput<U, C>, E> {
        Ok(ModelOutput {
            value: f(self.value)?,
            usage: self.usage,
            metrics: self.metrics,
            context: self.context,
        })
    }
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> ModelOutput<U, C> {
        ModelOutput {
            value: f(self.value),
            usage: self.usage,
            metrics: self.metrics,
            context: self.context,
        }
    }
    pub fn with_context<D>(self, context: D) -> ModelOutput<T, D> {
        ModelOutput {
            value: self.value,
            usage: self.usage,
            metrics: self.metrics,
            context,
        }
    }
    pub fn into_completion(self) -> ModelOutput<T> {
        self.with_context(())
    }
}
pub type NativeOutput<T> = ModelOutput<T, Option<ModelContent>>;
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModelMetrics {
    pub duration_ms: u64,
    pub request_attempts: u32,
    pub retry_wait_ms: u64,
}
#[derive(Debug, Clone, Default, Serialize)]
pub struct CallOptions {
    pub thinking_enabled: Option<bool>,
    pub reasoning_effort: Option<String>,
    pub max_output_tokens: Option<u32>,
    pub cache_key: Option<String>,
}
impl CallOptions {
    pub fn validate(&self) -> Result<()> {
        if self.max_output_tokens == Some(0) {
            return Err(Error::InvalidCallOptions(
                "max_output_tokens must be positive".into(),
            ));
        }
        if self
            .reasoning_effort
            .as_ref()
            .is_some_and(|s| s.trim().is_empty())
        {
            return Err(Error::InvalidCallOptions(
                "reasoning_effort must not be empty".into(),
            ));
        }
        if self.thinking_enabled == Some(false)
            && self.reasoning_effort.as_ref().is_some_and(|s| s != "none")
        {
            return Err(Error::InvalidCallOptions(
                "disabled thinking conflicts with reasoning effort".into(),
            ));
        }
        Ok(())
    }
    pub(crate) fn unsupported(backend: &str, field: &str) -> Error {
        Error::UnsupportedCallOption {
            backend: backend.into(),
            option: field.into(),
        }
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct InputPart {
    pub text: String,
    pub cache_boundary: bool,
}
impl InputPart {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            cache_boundary: false,
        }
    }
    pub fn cached(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            cache_boundary: true,
        }
    }
}
#[derive(Debug, Clone, Serialize)]
pub enum CallInput {
    Text(String),
    Parts(Vec<InputPart>),
}
impl CallInput {
    pub fn text(&self) -> Cow<'_, str> {
        match self {
            Self::Text(s) => Cow::Borrowed(s),
            Self::Parts(parts) => Cow::Owned(
                parts
                    .iter()
                    .map(|p| p.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n\n"),
            ),
        }
    }
}
impl From<String> for CallInput {
    fn from(s: String) -> Self {
        Self::Text(s)
    }
}
impl From<&str> for CallInput {
    fn from(s: &str) -> Self {
        Self::Text(s.into())
    }
}
impl From<Cow<'_, str>> for CallInput {
    fn from(text: Cow<'_, str>) -> Self {
        Self::Text(text.into_owned())
    }
}
#[derive(Debug, Clone)]
pub struct StructuredRequest {
    pub logical_context: Option<crate::inference::LogicalContext>,
    pub name: String,
    pub instructions: String,
    pub developer_instructions: String,
    pub input: CallInput,
    pub schema: Value,
    pub options: CallOptions,
}
/// An immutable invocation after resolving and checking effective call options.
///
/// ```compile_fail
/// use nekos::inference::types::Invocation;
/// fn read_unchecked(invocation: Invocation) { invocation.request(); }
/// ```
///
/// ```compile_fail
/// use nekos::inference::types::{Invocation, OptionsChecked};
/// fn edit_checked(invocation: Invocation<OptionsChecked>) {
///     invocation.request().options.max_output_tokens = Some(1);
/// }
/// ```
#[derive(Debug, Clone)]
pub struct Invocation<State = crate::contracts::state::Unchecked> {
    request: StructuredRequest,
    _state: State,
}
#[derive(Debug, Clone)]
pub struct OptionsChecked;
impl Invocation {
    pub fn new(request: StructuredRequest) -> Self {
        Self {
            request,
            _state: crate::contracts::state::Unchecked,
        }
    }
    pub fn check(self) -> Result<Invocation<OptionsChecked>> {
        self.request.options.validate()?;
        Ok(Invocation {
            request: self.request,
            _state: OptionsChecked,
        })
    }
}
impl Invocation<OptionsChecked> {
    pub fn request(&self) -> &StructuredRequest {
        &self.request
    }

    pub(crate) fn with_input(mut self, input: CallInput) -> Self {
        self.request.input = input;
        self
    }
    pub(crate) fn with_cache_key(mut self, key: String) -> Self {
        self.request.options.cache_key = Some(key);
        self
    }
}
impl StructuredRequest {
    /// Persistent preparations require an explicit, non-secret transport identity.
    pub fn preparation_key(&self, client: &dyn StructuredClient) -> Result<Option<String>> {
        let Some(identity) = client.cache_identity() else {
            return Ok(None);
        };
        Ok(Some(configuration_fingerprint(&serde_json::json!({
            "format": "nekos-preparation-v3-logical-context",
            "logical_context":self.logical_context.as_ref().map(|c|serde_json::json!({"kind":c.kind,"fixed":c.fixed,"history":c.history})),
            "client": identity, "backend": client.backend_name(), "model": client.model_name(),
            "name": self.name, "instructions": self.instructions,
            "developer_instructions": self.developer_instructions,
            "schema": self.schema, "options": self.options, "input": self.input,
        }))))
    }

    pub fn check_output(&self, value: Value) -> Result<SchemaValue<SchemaChecked>> {
        SchemaValue::new(value).check(&self.schema, &self.name)
    }

    pub fn decode<T: DeserializeOwned, C>(
        &self,
        output: ModelOutput<Value, C>,
    ) -> Result<ModelOutput<T, C>> {
        output.try_map(|value| self.check_output(value)?.decode())
    }
}
/// A JSON value checked against the schema retained by its checked state.
#[derive(Debug, Clone)]
pub struct SchemaValue<State = crate::contracts::state::Unchecked> {
    value: Value,
    state: State,
}
#[derive(Debug, Clone)]
pub struct SchemaChecked {
    schema: Value,
}
impl SchemaValue {
    pub fn new(value: Value) -> Self {
        Self {
            value,
            state: crate::contracts::state::Unchecked,
        }
    }
    pub fn check(self, schema: &Value, label: &str) -> Result<SchemaValue<SchemaChecked>> {
        jsonschema::validate(schema, &self.value)
            .map_err(|e| Error::InvalidModelOutput(format!("{label} schema mismatch: {e}")))?;
        Ok(SchemaValue {
            value: self.value,
            state: SchemaChecked {
                schema: schema.clone(),
            },
        })
    }
}
impl SchemaValue<SchemaChecked> {
    pub fn schema(&self) -> &Value {
        &self.state.schema
    }
    pub fn decode<T: DeserializeOwned>(self) -> Result<T> {
        Ok(serde_json::from_value(self.value)?)
    }
    pub fn decode_with<T, E>(
        self,
        decode: impl FnOnce(Value) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E> {
        decode(self.value)
    }
}
impl<State> Serialize for SchemaValue<State> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        self.value.serialize(serializer)
    }
}
pub fn configuration_fingerprint(value: &Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))
}

pub trait StructuredClient: Send + Sync {
    fn backend_adapter(&self) -> Option<Arc<dyn crate::inference::Backend>> {
        None
    }
    fn runtime(&self) -> Option<&crate::inference::Runtime> {
        None
    }
    fn effective_options(&self, options: &CallOptions) -> CallOptions {
        options.clone()
    }

    /// Return a stable fingerprint of inference configuration, excluding credentials.
    /// None disables preparation caching for this client.
    fn cache_identity(&self) -> Option<String> {
        None
    }

    fn model_name(&self) -> &str;
    fn backend_name(&self) -> &'static str;
    /// Native conversation receipts are optional for every structured component.
    fn complete_native<'a>(
        &'a self,
        request: &'a StructuredRequest,
    ) -> Pin<Box<dyn Future<Output = Result<NativeOutput<Value>>> + Send + 'a>> {
        Box::pin(async move { Ok(self.complete(request).await?.with_context(None)) })
    }
    fn complete<'a>(
        &'a self,
        request: &'a StructuredRequest,
    ) -> Pin<Box<dyn Future<Output = Result<ModelOutput<Value>>> + Send + 'a>>;
}

/// A provider-native history message. Parts are intentionally opaque so fields such as
/// Gemini's `thoughtSignature` survive storage and replay without being interpreted.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelContent {
    pub role: String,
    pub parts: Vec<serde_json::Value>,
}

impl ModelContent {
    pub fn text(role: &str, text: impl Into<String>) -> Self {
        Self {
            role: role.to_owned(),
            parts: vec![serde_json::json!({ "text": text.into() })],
        }
    }

    pub fn user_text(text: impl Into<String>) -> Self {
        Self::text("user", text)
    }

    pub fn model_text(text: impl Into<String>) -> Self {
        Self::text("model", text)
    }

    #[must_use]
    pub fn without_thought_signatures(mut self) -> Self {
        for part in &mut self.parts {
            if let Some(object) = part.as_object_mut() {
                object.remove("thoughtSignature");
                object.remove("thought_signature");
            }
        }
        self
    }
}

#[derive(Debug, Clone)]
pub struct CacheOutput {
    pub name: String,
    pub expires_at: String,
    pub cached_tokens: u64,
}

pub type CacheFuture<'a, T> = std::pin::Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;
/// Optional provider capability; inline clients do not implement remote prefix caches.
pub trait ExplicitCache: Send + Sync {
    fn create_cache<'a>(
        &'a self,
        instructions: &'a str,
        contents: &'a [ModelContent],
        name: &'a str,
        ttl: u64,
    ) -> CacheFuture<'a, CacheOutput>;
    fn renew_cache<'a>(&'a self, name: &'a str, ttl: u64) -> CacheFuture<'a, CacheOutput>;
    fn count_tokens<'a>(&'a self, contents: &'a [ModelContent]) -> CacheFuture<'a, u64>;
}

/// Apply client defaults without overriding explicit per-call options.
pub struct ConfiguredClient {
    inner: Arc<dyn StructuredClient>,
    defaults: CallOptions,
}
impl ConfiguredClient {
    pub fn new(inner: Arc<dyn StructuredClient>, defaults: CallOptions) -> Self {
        Self { inner, defaults }
    }
}
impl StructuredClient for ConfiguredClient {
    fn backend_adapter(&self) -> Option<Arc<dyn crate::inference::Backend>> {
        self.inner.backend_adapter()
    }
    fn runtime(&self) -> Option<&crate::inference::Runtime> {
        self.inner.runtime()
    }
    fn effective_options(&self, o: &CallOptions) -> CallOptions {
        let mut o = self.inner.effective_options(o);
        o.thinking_enabled = o.thinking_enabled.or(self.defaults.thinking_enabled);
        o.reasoning_effort = o
            .reasoning_effort
            .or_else(|| self.defaults.reasoning_effort.clone());
        o.max_output_tokens = o.max_output_tokens.or(self.defaults.max_output_tokens);
        o.cache_key = o.cache_key.or_else(|| self.defaults.cache_key.clone());
        o
    }

    fn model_name(&self) -> &str {
        self.inner.model_name()
    }
    fn backend_name(&self) -> &'static str {
        self.inner.backend_name()
    }
    fn cache_identity(&self) -> Option<String> {
        Some(configuration_fingerprint(&serde_json::json!({
            "inner": self.inner.cache_identity()?, "defaults": self.defaults,
        })))
    }
    fn complete_native<'a>(
        &'a self,
        request: &'a StructuredRequest,
    ) -> CacheFuture<'a, NativeOutput<Value>> {
        Box::pin(async move {
            let mut request = request.clone();
            request.options = self.effective_options(&request.options);
            self.inner.complete_native(&request).await
        })
    }
    fn complete<'a>(
        &'a self,
        request: &'a StructuredRequest,
    ) -> Pin<Box<dyn Future<Output = crate::inference::Result<ModelOutput<Value>>> + Send + 'a>>
    {
        Box::pin(async move {
            let mut request = request.clone();
            request.options.thinking_enabled = request
                .options
                .thinking_enabled
                .or(self.defaults.thinking_enabled);
            request.options.reasoning_effort = request
                .options
                .reasoning_effort
                .or_else(|| self.defaults.reasoning_effort.clone());
            request.options.max_output_tokens = request
                .options
                .max_output_tokens
                .or(self.defaults.max_output_tokens);
            request.options.cache_key = request
                .options
                .cache_key
                .or_else(|| self.defaults.cache_key.clone());
            self.inner.complete(&request).await
        })
    }
}

/// Shared typed boundary: schema checking and decoding happen outside provider transports.
pub async fn execute_typed<T: DeserializeOwned>(
    client: &dyn StructuredClient,
    request: &StructuredRequest,
) -> Result<NativeOutput<T>> {
    let output = client.complete_native(request).await?;
    request.decode(output)
}
