//! Provider-independent structured requests and completion metadata.
use crate::{Error, Result, runtime_types::Usage};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{future::Future, pin::Pin};
#[derive(Debug, Clone)]
pub struct ModelOutput<T, C = ()> {
    pub value: T,
    pub usage: Usage,
    pub metrics: ModelMetrics,
    pub context: C,
}
impl<T, C> ModelOutput<T, C> {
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
#[derive(Debug, Clone, Default)]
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
#[derive(Debug, Clone)]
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
#[derive(Debug, Clone)]
pub enum CallInput {
    Text(String),
    Parts(Vec<InputPart>),
}
impl CallInput {
    pub fn text(&self) -> String {
        match self {
            Self::Text(s) => s.clone(),
            Self::Parts(parts) => parts
                .iter()
                .map(|p| p.text.as_str())
                .collect::<Vec<_>>()
                .join("\n\n"),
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
#[derive(Debug, Clone)]
pub struct StructuredRequest {
    pub name: String,
    pub instructions: String,
    pub developer_instructions: String,
    pub input: CallInput,
    pub schema: Value,
    pub options: CallOptions,
}
impl StructuredRequest {
    pub fn decode<T: DeserializeOwned>(
        &self,
        output: ModelOutput<Value>,
    ) -> Result<ModelOutput<T>> {
        jsonschema::validate(&self.schema, &output.value).map_err(|e| {
            Error::InvalidModelOutput(format!("{} schema mismatch: {e}", self.name))
        })?;
        let value = serde_json::from_value(output.value.clone())?;
        Ok(output.map(|_| value))
    }
}
pub trait StructuredClient: Send + Sync {
    fn model_name(&self) -> &str;
    fn backend_name(&self) -> &'static str;
    fn complete<'a>(
        &'a self,
        request: &'a StructuredRequest,
    ) -> Pin<Box<dyn Future<Output = Result<ModelOutput<Value>>> + Send + 'a>>;
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConversationContinuation {
    pub thread_id: String,
    pub turn_id: String,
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
/// Optional provider capability; inline writers never implement unsupported cache methods.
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
