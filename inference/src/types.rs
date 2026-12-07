//! Provider-independent structured requests and completion metadata.
use crate::{Error, Result};
use nekos_contracts::Usage;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{borrow::Cow, future::Future, pin::Pin};
#[derive(Debug, Clone)]
pub struct ModelOutput<T, C = ()> {
    pub value: T,
    pub usage: Usage,
    pub metrics: ModelMetrics,
    pub input: Option<String>,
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
            input: self.input,
            context: self.context,
        })
    }
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> ModelOutput<U, C> {
        ModelOutput {
            value: f(self.value),
            usage: self.usage,
            metrics: self.metrics,
            input: self.input,
            context: self.context,
        }
    }
    pub fn with_context<D>(self, context: D) -> ModelOutput<T, D> {
        ModelOutput {
            value: self.value,
            usage: self.usage,
            metrics: self.metrics,
            input: self.input,
            context,
        }
    }
    pub fn into_completion(self) -> ModelOutput<T> {
        self.with_context(())
    }
}
pub type NativeOutput<T> = ModelOutput<T, Option<ModelContent>>;
/// Validated per-model context window and warning/error thresholds.
#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct ContextLimitPolicy {
    context_window: u64,
    warn_ratio: f64,
    error_ratio: f64,
    warn_tokens: u64,
    error_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContextWarning {
    pub physical_input_tokens: u64,
    pub context_window: u64,
    pub warn_tokens: u64,
    pub error_tokens: u64,
}

impl ContextWarning {
    pub fn utilization_percent(&self) -> f64 {
        crate::error::utilization_percent(self.physical_input_tokens, self.context_window)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextStatus {
    Ok,
    Warning(ContextWarning),
    Exceeded,
}

impl ContextLimitPolicy {
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "context window ratios are validated finite values in (0.0, 1.0] and clamped to [0, context_window]"
    )]
    pub fn new(context_window: u64, warn_ratio: f64, error_ratio: f64) -> Result<Self> {
        if context_window == 0 {
            return Err(Error::InvalidConfiguration(
                "model context window must be positive".into(),
            ));
        }
        if !warn_ratio.is_finite()
            || !error_ratio.is_finite()
            || warn_ratio <= 0.0
            || warn_ratio >= error_ratio
            || error_ratio > 1.0
        {
            return Err(Error::InvalidConfiguration(
                "context thresholds must satisfy 0.0 < context_warn_ratio < context_error_ratio <= 1.0"
                    .into(),
            ));
        }
        let warn_tokens = ((context_window as f64) * warn_ratio).floor() as u64;
        let error_tokens = ((context_window as f64) * error_ratio).floor() as u64;
        if warn_tokens == 0
            || error_tokens == 0
            || warn_tokens >= error_tokens
            || error_tokens > context_window
        {
            return Err(Error::InvalidConfiguration(format!(
                "context_window ({context_window}) with warn_ratio={warn_ratio} and error_ratio={error_ratio} does not produce distinct positive token thresholds"
            )));
        }
        Ok(Self {
            context_window,
            warn_ratio,
            error_ratio,
            warn_tokens,
            error_tokens,
        })
    }

    pub const fn context_window(&self) -> u64 {
        self.context_window
    }

    pub const fn warn_ratio(&self) -> f64 {
        self.warn_ratio
    }

    pub const fn error_ratio(&self) -> f64 {
        self.error_ratio
    }

    pub const fn warn_tokens(&self) -> u64 {
        self.warn_tokens
    }

    pub const fn error_tokens(&self) -> u64 {
        self.error_tokens
    }

    pub fn evaluate(&self, physical_input_tokens: u64) -> ContextStatus {
        if physical_input_tokens >= self.error_tokens {
            ContextStatus::Exceeded
        } else if physical_input_tokens >= self.warn_tokens {
            ContextStatus::Warning(ContextWarning {
                physical_input_tokens,
                context_window: self.context_window,
                warn_tokens: self.warn_tokens,
                error_tokens: self.error_tokens,
            })
        } else {
            ContextStatus::Ok
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelMetrics {
    pub duration_ms: u64,
    pub request_attempts: u32,
    pub retry_wait_ms: u64,
    pub cli_version: Option<String>,
    pub instructions_bytes: Option<u64>,
    pub session_reused: Option<bool>,
    pub cache_strategy: Option<nekos_contracts::backend::CacheStrategyKind>,
    pub prefix_cache_key: Option<String>,
    pub compacted: Option<bool>,
    pub physical_input_tokens: Option<u64>,
    pub context_window: Option<u64>,
    pub context_warning: Option<Box<ContextWarning>>,
}
impl ModelMetrics {
    pub fn record_strategy(
        &mut self,
        strategy: nekos_contracts::backend::CacheStrategyKind,
        prefix_cache_key: Option<String>,
        compacted: bool,
        session_reused: bool,
    ) {
        self.cache_strategy = Some(strategy);
        self.prefix_cache_key = prefix_cache_key;
        self.compacted = Some(compacted);
        self.session_reused = Some(session_reused);
    }
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CallOptions {
    pub reasoning_effort: Option<String>,
}
/// Validated immutable call options produced by [`CallOptions::check`].
///
/// ```compile_fail
/// use nekos_inference::types::CheckedCallOptions;
/// fn edit_checked(mut checked: CheckedCallOptions) {
///     checked.options.reasoning_effort = Some("low".into());
/// }
/// ```
///
/// ```compile_fail
/// use nekos_inference::types::CheckedCallOptions;
/// fn decode_checked(source: &str) {
///     let _: CheckedCallOptions = serde_json::from_str(source).unwrap();
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedCallOptions {
    options: CallOptions,
    _state: OptionsChecked,
}
impl CheckedCallOptions {
    pub fn reasoning_effort(&self) -> Option<&str> {
        self.options.reasoning_effort.as_deref()
    }
    pub fn into_unchecked(self) -> CallOptions {
        self.options
    }
}
impl CallOptions {
    pub fn check(self) -> Result<CheckedCallOptions> {
        self.validate()?;
        Ok(CheckedCallOptions {
            options: self,
            _state: OptionsChecked { _private: () },
        })
    }
    pub(crate) fn validate(&self) -> Result<()> {
        if self
            .reasoning_effort
            .as_ref()
            .is_some_and(|s| s.trim().is_empty())
        {
            return Err(Error::InvalidCallOptions(
                "reasoning_effort must not be empty".into(),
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
    pub logical_context: Option<crate::LogicalContext>,
    pub name: String,
    pub instructions: String,
    pub input: CallInput,
    pub schema: Value,
    pub options: CallOptions,
}
/// An immutable invocation after resolving and checking effective call options.
///
/// ```compile_fail
/// use nekos_inference::types::Invocation;
/// fn read_unchecked(invocation: Invocation) { invocation.request(); }
/// ```
///
/// ```compile_fail
/// use nekos_inference::types::{Invocation, OptionsChecked};
/// fn edit_checked(invocation: Invocation<OptionsChecked>) {
///     invocation.request().options.reasoning_effort = Some("low".into());
/// }
/// ```
#[derive(Debug, Clone)]
pub struct Invocation<State = nekos_contracts::state::Unchecked> {
    request: StructuredRequest,
    _state: State,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OptionsChecked {
    _private: (),
}
impl Invocation {
    pub fn new(request: StructuredRequest) -> Self {
        Self {
            request,
            _state: nekos_contracts::state::Unchecked,
        }
    }
    pub fn check(self) -> Result<Invocation<OptionsChecked>> {
        self.request.options.validate()?;
        Ok(Invocation {
            request: self.request,
            _state: OptionsChecked { _private: () },
        })
    }
}
impl Invocation<OptionsChecked> {
    pub fn request(&self) -> &StructuredRequest {
        &self.request
    }
}
impl StructuredRequest {
    /// Persistent preparations require an explicit, non-secret transport identity.
    pub fn preparation_key<C: StructuredClient + ?Sized>(
        &self,
        client: &C,
    ) -> Result<Option<String>> {
        #[derive(Serialize)]
        struct ContextKey<'a> {
            kind: crate::ContextKind,
            prefix_scope: &'a crate::PrefixScope,
            compaction: crate::CompactionPolicy,
            required_from_entry_id: Option<&'a str>,
            fixed: &'a [ModelContent],
            history: &'a [crate::HistoryEntry],
        }
        #[derive(Serialize)]
        struct PreparationKey<'a> {
            format: &'static str,
            logical_context: Option<ContextKey<'a>>,
            client: &'a str,
            backend: &'a str,
            model: &'a str,
            name: &'a str,
            instructions: &'a str,
            schema: &'a Value,
            options: &'a CallOptions,
            input: &'a CallInput,
        }
        let Some(identity) = client.cache_identity() else {
            return Ok(None);
        };
        Ok(Some(configuration_fingerprint(&PreparationKey {
            format: "nekos-preparation-v4-logical-context",
            logical_context: self.logical_context.as_ref().map(|c| ContextKey {
                kind: c.kind,
                prefix_scope: &c.prefix_scope,
                compaction: c.compaction,
                required_from_entry_id: c.required_from_entry_id.as_deref(),
                fixed: &c.fixed,
                history: &c.history,
            }),
            client: &identity,
            backend: client.backend_name(),
            model: client.model_name(),
            name: &self.name,
            instructions: &self.instructions,
            schema: &self.schema,
            options: &self.options,
            input: &self.input,
        })))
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

    pub fn take_logical_context(&mut self) -> Result<crate::LogicalContext> {
        match self.logical_context.take() {
            Some(mut context) => {
                context.bind_input(&self.input)?;
                Ok(context)
            }
            None => Ok(crate::LogicalContext::snapshot(self.input.clone(), None)),
        }
    }
}
/// A JSON value checked against the schema retained by its checked state.
#[derive(Debug, Clone)]
pub struct SchemaValue<State = nekos_contracts::state::Unchecked> {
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
            state: nekos_contracts::state::Unchecked,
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
struct Xxh3Writer(xxhash_rust::xxh3::Xxh3);

impl std::io::Write for Xxh3Writer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.update(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub fn configuration_fingerprint<T: Serialize + ?Sized>(value: &T) -> String {
    let mut writer = Xxh3Writer(xxhash_rust::xxh3::Xxh3::new());
    serde_json::to_writer(&mut writer, value).expect("serializable fingerprint value");
    format!("{:032x}", writer.0.digest128())
}

pub trait StructuredClient: Send + Sync {
    fn runtime(&self) -> Option<&crate::Runtime> {
        None
    }
    fn effective_options(&self, options: CallOptions) -> CallOptions {
        options
    }

    /// Return a stable fingerprint of inference configuration, excluding credentials.
    /// None disables preparation caching for this client.
    fn cache_identity(&self) -> Option<String> {
        None
    }

    fn model_name(&self) -> &str;
    fn backend_name(&self) -> &'static str;
    /// Native conversation receipts are optional for every structured component.
    fn complete_native(
        &self,
        request: StructuredRequest,
    ) -> Pin<Box<dyn Future<Output = Result<NativeOutput<Value>>> + Send + '_>> {
        Box::pin(async move { Ok(self.complete(request).await?.with_context(None)) })
    }
    fn complete(
        &self,
        request: StructuredRequest,
    ) -> Pin<Box<dyn Future<Output = Result<ModelOutput<Value>>> + Send + '_>>;
}

/// A provider-native history message. Parts are intentionally opaque so fields such as
/// Gemini's `thoughtSignature` survive storage and replay without being interpreted.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelContent {
    pub role: String,
    pub parts: Vec<serde_json::Value>,
}

impl ModelContent {
    pub fn text(role: &str, text: impl Into<String>) -> Self {
        Self {
            role: role.to_owned(),
            parts: vec![serde_json::Value::Object(serde_json::Map::from_iter([(
                "text".into(),
                serde_json::Value::String(text.into()),
            )]))],
        }
    }

    pub fn user_text(text: impl Into<String>) -> Self {
        Self::text("user", text)
    }

    pub fn model_text(text: impl Into<String>) -> Self {
        Self::text("model", text)
    }

    pub fn is_plain_user_text(&self) -> bool {
        self.role == "user"
            && self.parts.iter().all(|part| {
                part.as_object()
                    .is_some_and(|object| object.len() == 1 && part["text"].is_string())
            })
    }

    pub fn visible_text(&self) -> String {
        self.parts
            .iter()
            .filter(|part| part.get("thought").and_then(Value::as_bool) != Some(true))
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[must_use]
    pub fn without_thought_signatures(mut self) -> Self {
        self.clear_thought_signatures();
        self
    }

    pub fn clear_thought_signatures(&mut self) {
        for part in &mut self.parts {
            if let Some(object) = part.as_object_mut() {
                object.remove("thoughtSignature");
                object.remove("thought_signature");
            }
        }
    }
}

pub type CacheFuture<'a, T> = std::pin::Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;

/// Apply client defaults without overriding explicit per-call options.
pub struct ConfiguredClient<C> {
    inner: C,
    defaults: CallOptions,
    defaults_tag: Option<String>,
}
impl ConfiguredClient<crate::InferenceClient> {
    #[must_use]
    pub fn with_session(&self, session: &crate::SessionLanes) -> Self {
        Self {
            inner: self.inner.with_session(session),
            defaults: self.defaults.clone(),
            defaults_tag: self.defaults_tag.clone(),
        }
    }
}
impl<C> ConfiguredClient<C> {
    pub fn new(inner: C, defaults: CallOptions) -> Self {
        let defaults_tag = if defaults.reasoning_effort.is_none() {
            None
        } else {
            Some(serde_json::to_string(&defaults).expect("serializable call options"))
        };
        Self {
            inner,
            defaults,
            defaults_tag,
        }
    }
    fn apply_defaults(&self, mut options: CallOptions) -> CallOptions {
        options.reasoning_effort = options
            .reasoning_effort
            .or_else(|| self.defaults.reasoning_effort.clone());
        options
    }
}
impl<C: StructuredClient> StructuredClient for ConfiguredClient<C> {
    fn runtime(&self) -> Option<&crate::Runtime> {
        self.inner.runtime()
    }
    fn effective_options(&self, options: CallOptions) -> CallOptions {
        self.apply_defaults(self.inner.effective_options(options))
    }

    fn model_name(&self) -> &str {
        self.inner.model_name()
    }
    fn backend_name(&self) -> &'static str {
        self.inner.backend_name()
    }
    fn cache_identity(&self) -> Option<String> {
        let inner = self.inner.cache_identity()?;
        Some(match &self.defaults_tag {
            None => inner,
            Some(tag) => format!("configured:{}:{inner}:{tag}", inner.len()),
        })
    }
    fn complete_native(&self, request: StructuredRequest) -> CacheFuture<'_, NativeOutput<Value>> {
        Box::pin(async move {
            let mut request = request;
            request.options = self.effective_options(request.options);
            self.inner.complete_native(request).await
        })
    }
    fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
        Box::pin(async move {
            let mut request = request;
            request.options = self.apply_defaults(request.options);
            self.inner.complete(request).await
        })
    }
}

/// Shared typed boundary: schema checking and decoding happen outside provider transports.
pub async fn execute_typed<T: DeserializeOwned>(
    client: &(impl StructuredClient + ?Sized),
    request: StructuredRequest,
) -> Result<NativeOutput<T>> {
    let input = Some(request.input.text().into_owned());
    let schema = request.schema.clone();
    let name = request.name.clone();
    let mut output = client.complete_native(request).await?;
    output.input = input;
    output.try_map(|value| SchemaValue::new(value).check(&schema, &name)?.decode())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct OptionEcho;
    impl StructuredClient for OptionEcho {
        fn effective_options(&self, mut options: CallOptions) -> CallOptions {
            options
                .reasoning_effort
                .get_or_insert_with(|| "custom".into());
            options
        }
        fn model_name(&self) -> &'static str {
            "echo"
        }
        fn backend_name(&self) -> &'static str {
            "echo"
        }
        fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
            Box::pin(async move {
                Ok(ModelOutput {
                    value: serde_json::to_value(request.options)?,
                    usage: nekos_contracts::Usage::ZERO,
                    metrics: ModelMetrics::default(),
                    input: None,
                    context: (),
                })
            })
        }
    }

    fn request(options: CallOptions) -> StructuredRequest {
        StructuredRequest {
            logical_context: None,
            name: "options".into(),
            instructions: String::new(),
            input: "".into(),
            schema: json!({}),
            options,
        }
    }
    fn options(label: &str) -> CallOptions {
        CallOptions {
            reasoning_effort: Some(label.into()),
        }
    }

    #[tokio::test]
    async fn nested_defaults_preserve_completion_and_native_precedence() {
        let client = ConfiguredClient::new(
            ConfiguredClient::new(OptionEcho, options("inner")),
            options("outer"),
        );
        let completion = client
            .complete(request(CallOptions::default()))
            .await
            .unwrap();
        assert_eq!(
            completion.value,
            serde_json::to_value(options("outer")).unwrap()
        );
        let native = client
            .complete_native(request(CallOptions::default()))
            .await
            .unwrap();
        assert_eq!(
            native.value,
            serde_json::to_value(options("custom")).unwrap()
        );
        let explicit = options("explicit");
        let expected = serde_json::to_value(&explicit).unwrap();
        assert_eq!(
            client.complete(request(explicit)).await.unwrap().value,
            expected
        );
        assert_eq!(
            client
                .complete_native(request(options("explicit")))
                .await
                .unwrap()
                .value,
            expected
        );
    }

    #[test]
    fn model_content_plain_user_text_and_visible_text_preserve_part_semantics() {
        let empty = ModelContent {
            role: "user".into(),
            parts: vec![],
        };
        assert!(empty.is_plain_user_text());
        assert_eq!(empty.visible_text(), "");

        let multi_plain = ModelContent {
            role: "user".into(),
            parts: vec![
                serde_json::json!({"text": "first"}),
                serde_json::json!({"text": "second"}),
            ],
        };
        assert!(multi_plain.is_plain_user_text());
        assert_eq!(multi_plain.visible_text(), "first\nsecond");

        let with_extra_field = ModelContent {
            role: "user".into(),
            parts: vec![serde_json::json!({"text": "first", "thoughtSignature": "sig"})],
        };
        assert!(!with_extra_field.is_plain_user_text());

        let non_string_text = ModelContent {
            role: "user".into(),
            parts: vec![serde_json::json!({"text": 42})],
        };
        assert!(!non_string_text.is_plain_user_text());
        assert!(!ModelContent::model_text("reply").is_plain_user_text());

        let mixed_model = ModelContent {
            role: "model".into(),
            parts: vec![
                serde_json::json!({"thought": true, "text": "internal"}),
                serde_json::json!({"text": "line 1"}),
                serde_json::json!({"thought": false, "text": "line 2"}),
                serde_json::json!({"inlineData": {}}),
            ],
        };
        assert_eq!(mixed_model.visible_text(), "line 1\nline 2");
    }

    #[test]
    fn context_limit_policy_validates_bounds_and_evaluates_thresholds() {
        for (window, warn, error) in [
            (0, 0.8, 0.9),
            (100_000, 0.0, 0.9),
            (100_000, -0.1, 0.9),
            (100_000, 0.9, 0.9),
            (100_000, 0.95, 0.9),
            (100_000, 0.8, 1.01),
            (100_000, f64::NAN, 0.9),
            (100_000, 0.8, f64::INFINITY),
            (5, 0.8, 0.9),
        ] {
            assert!(
                ContextLimitPolicy::new(window, warn, error).is_err(),
                "expected ({window}, {warn}, {error}) to fail"
            );
        }
        let policy = ContextLimitPolicy::new(450_000, 0.80, 0.90).unwrap();
        assert_eq!(policy.context_window(), 450_000);
        assert_eq!(policy.warn_tokens(), 360_000);
        assert_eq!(policy.error_tokens(), 405_000);
        assert_eq!(policy.evaluate(359_999), ContextStatus::Ok);
        assert_eq!(
            policy.evaluate(360_000),
            ContextStatus::Warning(ContextWarning {
                physical_input_tokens: 360_000,
                context_window: 450_000,
                warn_tokens: 360_000,
                error_tokens: 405_000,
            })
        );
        assert_eq!(
            policy.evaluate(404_999),
            ContextStatus::Warning(ContextWarning {
                physical_input_tokens: 404_999,
                context_window: 450_000,
                warn_tokens: 360_000,
                error_tokens: 405_000,
            })
        );
        assert_eq!(policy.evaluate(405_000), ContextStatus::Exceeded);
    }

    struct DynamicIdentityClient {
        identity: std::sync::Arc<std::sync::atomic::AtomicBool>,
        label: &'static str,
    }
    impl StructuredClient for DynamicIdentityClient {
        fn model_name(&self) -> &'static str {
            "dynamic"
        }
        fn backend_name(&self) -> &'static str {
            "dynamic"
        }
        fn cache_identity(&self) -> Option<String> {
            self.identity
                .load(std::sync::atomic::Ordering::SeqCst)
                .then(|| self.label.to_owned())
        }
        fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
            OptionEcho.complete(request)
        }
    }

    #[test]
    fn configured_client_cache_identity_is_flat_injective_and_tracks_dynamic_invalidation() {
        let active = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let inner = DynamicIdentityClient {
            identity: active.clone(),
            label: "runtime:explicit:abc:def",
        };
        let passthrough = ConfiguredClient::new(
            DynamicIdentityClient {
                identity: active.clone(),
                label: "runtime:explicit:abc:def",
            },
            CallOptions::default(),
        );
        assert_eq!(
            passthrough.cache_identity().as_deref(),
            Some("runtime:explicit:abc:def")
        );

        let with_effort = ConfiguredClient::new(
            inner,
            CallOptions {
                reasoning_effort: Some("high".into()),
            },
        );
        let id = with_effort.cache_identity().unwrap();
        assert!(id.contains("runtime:explicit:abc:def"));
        assert_ne!(Some(id), passthrough.cache_identity());

        // Swapped nested defaults must remain distinct even when inner labels contain colons.
        let nested_a = ConfiguredClient::new(
            ConfiguredClient::new(
                DynamicIdentityClient {
                    identity: active.clone(),
                    label: "a:b",
                },
                options("low"),
            ),
            options("high"),
        );
        let nested_b = ConfiguredClient::new(
            ConfiguredClient::new(
                DynamicIdentityClient {
                    identity: active.clone(),
                    label: "a:b",
                },
                options("high"),
            ),
            options("low"),
        );
        assert_ne!(nested_a.cache_identity(), nested_b.cache_identity());

        // Dynamic auth-epoch invalidation must propagate immediately without stale cached Some.
        active.store(false, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(passthrough.cache_identity(), None);
        assert_eq!(with_effort.cache_identity(), None);
        assert_eq!(nested_a.cache_identity(), None);
    }
}
