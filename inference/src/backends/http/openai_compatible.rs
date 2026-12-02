//! `OpenAI` Responses and `OpenAI`-compatible Chat Completions HTTP transports.
use super::{
    ApiError, DEFAULT_REQUEST_TIMEOUT, NetworkSettings, decode_api_response, elapsed_ms,
    normalize_strict_schema_for_provider, retry_with_backoff,
};
use crate::{
    Error, Result,
    types::{
        ModelContent, ModelMetrics, ModelOutput, NativeOutput, StructuredClient, StructuredRequest,
    },
};
use nekos_contracts::Usage;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    future::Future,
    pin::Pin,
    time::{Duration, Instant},
};

const OPENROUTER_REQUEST_TIMEOUT: Duration = DEFAULT_REQUEST_TIMEOUT;
// DeepSeek thinking has long reasoning tails on full-history audits.
use super::DEEPSEEK_REQUEST_TIMEOUT;

#[derive(Clone)]
pub struct OpenAiClient {
    http: reqwest::Client,
    network: NetworkSettings,
    api_key: SecretString,
    api_base: String,
    model: String,
    max_attempts: u32,
    reasoning_effort: String,
    provider_mode: HttpProviderMode,
    context_limit: crate::ContextLimitPolicy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpenAiProtocol {
    Responses,
    ChatCompletions,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "provider", rename_all = "snake_case")]
enum HttpProviderMode {
    OpenAi,
    OpenRouter { route: String },
    DeepSeek,
}

impl HttpProviderMode {
    fn protocol(&self) -> OpenAiProtocol {
        match self {
            Self::OpenAi => OpenAiProtocol::Responses,
            Self::OpenRouter { .. } | Self::DeepSeek => OpenAiProtocol::ChatCompletions,
        }
    }

    fn request_timeout(&self) -> Duration {
        match self {
            Self::OpenAi => DEFAULT_REQUEST_TIMEOUT,
            Self::OpenRouter { .. } => OPENROUTER_REQUEST_TIMEOUT,
            Self::DeepSeek => DEEPSEEK_REQUEST_TIMEOUT,
        }
    }
}

impl OpenAiClient {
    pub fn model_name(&self) -> &str {
        &self.model
    }

    pub fn backend_name(&self) -> &'static str {
        match self.provider_mode {
            HttpProviderMode::OpenAi => "openai",
            HttpProviderMode::OpenRouter { .. } => "openrouter",
            HttpProviderMode::DeepSeek => "deepseek",
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn new_with_mode(
        api_key: String,
        api_base: &str,
        model: String,
        max_attempts: u32,
        reasoning_effort: String,
        provider_mode: HttpProviderMode,
        network: NetworkSettings,
        http: Option<reqwest::Client>,
        context_limit: crate::ContextLimitPolicy,
    ) -> Result<Self> {
        let http = match http {
            Some(client) => client,
            None => network.client(None, provider_mode.request_timeout())?,
        };
        Ok(Self {
            http,
            network,
            api_key: SecretString::from(api_key),
            api_base: api_base.trim_end_matches('/').to_owned(),
            model,
            max_attempts: max_attempts.max(1),
            reasoning_effort,
            provider_mode,
            context_limit,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        api_key: String,
        api_base: &str,
        model: String,
        max_attempts: u32,
        reasoning_effort: String,
        network: NetworkSettings,
        context_limit: crate::ContextLimitPolicy,
    ) -> Result<Self> {
        Self::new_with_mode(
            api_key,
            api_base,
            model,
            max_attempts,
            reasoning_effort,
            HttpProviderMode::OpenAi,
            network,
            None,
            context_limit,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_with_pool(
        api_key: String,
        api_base: &str,
        model: String,
        max_attempts: u32,
        reasoning_effort: String,
        network: NetworkSettings,
        pool: super::HttpPool,
        context_limit: crate::ContextLimitPolicy,
    ) -> Result<Self> {
        Self::new_with_mode(
            api_key,
            api_base,
            model,
            max_attempts,
            reasoning_effort,
            HttpProviderMode::OpenAi,
            network,
            Some(pool.0),
            context_limit,
        )
    }

    /// Construct a `DeepSeek` OpenAI-compatible Chat Completions client directly.
    #[allow(clippy::too_many_arguments)]
    pub fn new_deepseek(
        api_key: String,
        api_base: &str,
        model: String,
        max_attempts: u32,
        reasoning_effort: String,
        network: NetworkSettings,
        context_limit: crate::ContextLimitPolicy,
    ) -> Result<Self> {
        Self::new_with_mode(
            api_key,
            api_base,
            model,
            max_attempts,
            reasoning_effort,
            HttpProviderMode::DeepSeek,
            network,
            None,
            context_limit,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_deepseek_with_pool(
        api_key: String,
        api_base: &str,
        model: String,
        max_attempts: u32,
        reasoning_effort: String,
        network: NetworkSettings,
        pool: super::HttpPool,
        context_limit: crate::ContextLimitPolicy,
    ) -> Result<Self> {
        Self::new_with_mode(
            api_key,
            api_base,
            model,
            max_attempts,
            reasoning_effort,
            HttpProviderMode::DeepSeek,
            network,
            Some(pool.0),
            context_limit,
        )
    }

    /// Construct an `OpenRouter` OpenAI-compatible Chat Completions client pinned to one provider.
    #[allow(clippy::too_many_arguments)]
    pub fn new_openrouter(
        api_key: String,
        api_base: &str,
        model: String,
        max_attempts: u32,
        reasoning_effort: String,
        provider: String,
        network: NetworkSettings,
        context_limit: crate::ContextLimitPolicy,
    ) -> Result<Self> {
        Self::new_with_mode(
            api_key,
            api_base,
            model,
            max_attempts,
            reasoning_effort,
            HttpProviderMode::OpenRouter { route: provider },
            network,
            None,
            context_limit,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_openrouter_with_pool(
        api_key: String,
        api_base: &str,
        model: String,
        max_attempts: u32,
        reasoning_effort: String,
        provider: String,
        network: NetworkSettings,
        pool: super::HttpPool,
        context_limit: crate::ContextLimitPolicy,
    ) -> Result<Self> {
        Self::new_with_mode(
            api_key,
            api_base,
            model,
            max_attempts,
            reasoning_effort,
            HttpProviderMode::OpenRouter { route: provider },
            network,
            Some(pool.0),
            context_limit,
        )
    }

    /// Use `DeepSeek`'s OpenAI-compatible Chat Completions endpoint (JSON mode, no developer role).
    pub fn with_deepseek(mut self) -> Result<Self> {
        let mode = HttpProviderMode::DeepSeek;
        self.http = self.network.client(None, mode.request_timeout())?;
        self.provider_mode = mode;
        Ok(self)
    }

    /// Route OpenAI-compatible chat requests through one pinned `OpenRouter` provider.
    pub fn with_openrouter_provider(mut self, provider: String) -> Result<Self> {
        let mode = HttpProviderMode::OpenRouter { route: provider };
        self.http = self.network.client(None, mode.request_timeout())?;
        self.provider_mode = mode;
        Ok(self)
    }

    fn encode_request(
        &self,
        request: &crate::types::Invocation<crate::types::OptionsChecked>,
        history: &[&ModelContent],
        strict_schema: bool,
        input: &crate::types::CallInput,
        cache_key: Option<&str>,
    ) -> Result<(Value, String)> {
        let request = request.request();
        if self.provider_mode.protocol() == OpenAiProtocol::ChatCompletions && cache_key.is_some() {
            return Err(crate::types::CallOptions::unsupported(
                self.backend_name(),
                "cache_key",
            ));
        }
        let instructions = &request.instructions;
        let name = &request.name;
        let reasoning_effort = request
            .options
            .reasoning_effort
            .as_deref()
            .unwrap_or(&self.reasoning_effort);
        let reasoning_effort = if request.options.thinking_enabled == Some(false) {
            "none"
        } else {
            reasoning_effort
        };
        let mut schema = request.schema.clone();
        normalize_strict_schema_for_provider(&mut schema);
        let (mut body, url) = match self.provider_mode.protocol() {
            OpenAiProtocol::Responses => {
                let mut items: Vec<Value> = history
                    .iter()
                    .copied()
                    .map(openrouter_message)
                    .collect();
                items.push(json!({
                    "role": "user",
                    "content": request_content(input)
                }));
                (
                    json!({
                        "model": self.model,
                        "instructions": instructions,
                        "input": items,
                        "store": false,
                        "prompt_cache_key": cache_key,
                        "prompt_cache_options": {"mode": "explicit"},
                        "reasoning": {"effort": reasoning_effort},
                        "text": {"format": {"type": "json_schema", "name": name, "strict": true, "schema": schema}}
                    }),
                    format!("{}/responses", self.api_base),
                )
            }
            OpenAiProtocol::ChatCompletions => (
                self.encode_chat_request(
                    request,
                    input,
                    history,
                    &schema,
                    reasoning_effort,
                    strict_schema,
                )?,
                format!("{}/chat/completions", self.api_base),
            ),
        };
        if let Some(limit) = request.options.max_output_tokens {
            let field = match self.provider_mode.protocol() {
                OpenAiProtocol::Responses => "max_output_tokens",
                OpenAiProtocol::ChatCompletions => "max_tokens",
            };
            body[field] = json!(limit);
        }
        if cache_key.is_none() {
            body.as_object_mut().unwrap().remove("prompt_cache_key");
            body.as_object_mut().unwrap().remove("prompt_cache_options");
        }
        Ok((body, url))
    }

    fn encode_chat_request(
        &self,
        request: &StructuredRequest,
        input: &crate::types::CallInput,
        history: &[&ModelContent],
        schema: &Value,
        reasoning_effort: &str,
        strict_schema: bool,
    ) -> Result<Value> {
        let instructions = &request.instructions;
        let name = &request.name;
        let schema_text = serde_json::to_string(&schema)?;
        let system = format!(
            "OUTPUT CONTRACT (mandatory): return exactly one JSON object matching the schema below. Do not use Markdown or wrapper fields. The only top-level fields allowed are the fields in this schema.\nSchema: {schema_text}\n\n{instructions}"
        );
        let user = if strict_schema {
            input.text()
        } else {
            format!(
                "{}\n\nReminder: output only the required JSON object with the exact schema fields.",
                input.text()
            )
            .into()
        };
        let mut messages = vec![json!({"role": "system", "content": system})];
        messages.extend(history.iter().copied().map(openrouter_message));
        messages.push(json!({"role": "user", "content": user}));
        let response_format = match (&self.provider_mode, strict_schema) {
            (HttpProviderMode::OpenRouter { .. }, true) => json!({
                "type": "json_schema",
                "json_schema": {
                    "name": name,
                    "strict": true,
                    "schema": schema
                }
            }),
            // Keep JSON mode portable across DeepSeek and non-strict pinned OpenRouter
            // endpoints; the full schema remains in the system contract and local validation.
            _ => json!({"type": "json_object"}),
        };
        let mut body = json!({
            "model": self.model,
            "messages": messages,
            "response_format": response_format,
        });
        match &self.provider_mode {
            HttpProviderMode::OpenRouter { route: provider } => {
                body["reasoning"] = openrouter_reasoning(
                    request.options.thinking_enabled.unwrap_or(true),
                    reasoning_effort,
                );
                body["provider"] = openrouter_provider(provider);
                if strict_schema && self.model.starts_with("anthropic/") {
                    body["cache_control"] = json!({"type": "ephemeral"});
                }
            }
            HttpProviderMode::DeepSeek | HttpProviderMode::OpenAi => {
                body["reasoning_effort"] = json!(reasoning_effort);
            }
        }
        Ok(body)
    }

    async fn complete_native(
        &self,
        request: &crate::types::Invocation<crate::types::OptionsChecked>,
        history: &[&ModelContent],
        strict_schema: bool,
        input: &crate::types::CallInput,
        cache_key: Option<&str>,
    ) -> Result<NativeOutput<Value>> {
        let (body, url) = self.encode_request(request, history, strict_schema, input, cache_key)?;
        let name = &request.request().name;
        let started_at = Instant::now();
        let (mut value, stats) =
            retry_with_backoff(self.max_attempts, name, self.backend_name(), || async {
                let response = self
                    .http
                    .post(&url)
                    .bearer_auth(self.api_key.expose_secret())
                    .json(&body)
                    .send()
                    .await?;
                match self.provider_mode.protocol() {
                    OpenAiProtocol::Responses => decode_openai_response::<Value>(
                        response,
                        self.backend_name(),
                        &self.model,
                        self.context_limit,
                    )
                    .await
                    .map(|o| o.with_context(None)),
                    OpenAiProtocol::ChatCompletions => {
                        decode_chat_completion_response::<Value>(
                            response,
                            self.backend_name(),
                            &self.model,
                            self.context_limit,
                        )
                        .await
                    }
                }
            })
            .await?;
        let physical_input_tokens = value.metrics.physical_input_tokens;
        value.metrics = ModelMetrics {
            duration_ms: elapsed_ms(started_at),
            request_attempts: stats.request_attempts,
            retry_wait_ms: stats.retry_wait_ms,
            cli_version: None,
            instructions_bytes: Some(request.request().instructions.len() as u64),
            session_reused: Some(false),
            cache_strategy: Some(crate::CacheStrategyKind::ImplicitCrossSession),
            prefix_cache_key: None,
            compacted: None,
            physical_input_tokens,
            context_window: Some(self.context_limit.context_window()),
            context_warning: None,
        };
        Ok(value)
    }
}

async fn decode_openai_response<T: DeserializeOwned>(
    response: reqwest::Response,
    backend: &str,
    model: &str,
    context_limit: crate::ContextLimitPolicy,
) -> Result<ModelOutput<T>> {
    let envelope: OpenAiResponseEnvelope =
        decode_api_response(response, backend, model, context_limit).await?;
    if envelope.status != "completed" {
        if let Some(error) = &envelope.error
            && crate::error::is_provider_context_limit_message(error.code_str(), &error.message)
        {
            return Err(Error::ContextLimit(Box::new(
                crate::ContextLimitError::provider_reported(
                    backend,
                    model,
                    Some(context_limit),
                    error.message.clone(),
                ),
            )));
        }
        return Err(Error::Incomplete(
            envelope
                .error
                .map_or(envelope.status, |error| error.message),
        ));
    }
    let mut text = None;
    for item in envelope.output {
        for content in item.content {
            match content {
                OpenAiResponseContent::OutputText { text: value } => text = Some(value),
                OpenAiResponseContent::Refusal { refusal } => return Err(Error::Refusal(refusal)),
                OpenAiResponseContent::Unknown => {}
            }
        }
    }
    let text =
        text.ok_or_else(|| Error::InvalidModelOutput("response contained no output_text".into()))?;
    let value = serde_json::from_str(&text)
        .map_err(|error| Error::InvalidModelOutput(error.to_string()))?;
    let physical_input_tokens = envelope.usage.as_ref().and_then(|u| u.input_tokens);
    Ok(ModelOutput {
        value,
        usage: envelope.usage.unwrap_or_default().into(),
        metrics: ModelMetrics {
            physical_input_tokens,
            ..ModelMetrics::default()
        },
        input: None,
        context: (),
    })
}

async fn decode_chat_completion_response<T: DeserializeOwned>(
    response: reqwest::Response,
    backend: &str,
    model: &str,
    context_limit: crate::ContextLimitPolicy,
) -> Result<NativeOutput<T>> {
    let envelope: ChatCompletionEnvelope =
        decode_api_response(response, backend, model, context_limit).await?;
    let physical_input_tokens = envelope.usage.as_ref().and_then(|u| u.prompt_tokens);
    let (text, usage) = chat_completion_text(envelope)?;
    let value = serde_json::from_str(&text)
        .map_err(|error| Error::InvalidModelOutput(error.to_string()))?;
    Ok(ModelOutput {
        value,
        usage,
        metrics: ModelMetrics {
            physical_input_tokens,
            ..ModelMetrics::default()
        },
        input: None,
        context: Some(ModelContent::model_text(text)),
    })
}

fn chat_completion_text(envelope: ChatCompletionEnvelope) -> Result<(String, Usage)> {
    let usage: Usage = envelope.usage.unwrap_or_default().into();
    let choice =
        envelope.choices.into_iter().next().ok_or_else(|| {
            Error::InvalidModelOutput("chat completion contained no choices".into())
        })?;
    if choice.finish_reason.as_deref() == Some("length") {
        return Err(Error::OutputLimit(format!(
            "finish_reason=length; completion_tokens={}; reasoning_tokens={}; visible_output_tokens={}; content_chars={}",
            usage.output_tokens,
            usage.reasoning_tokens,
            usage.visible_output_tokens,
            choice.message.content.as_deref().map_or(0, str::len)
        )));
    }
    if choice
        .finish_reason
        .as_deref()
        .is_some_and(|reason| reason != "stop")
    {
        return Err(Error::Incomplete(format!(
            "chat completion finish_reason={}",
            choice.finish_reason.unwrap_or_default()
        )));
    }
    if let Some(refusal) = choice.message.refusal {
        return Err(Error::Refusal(refusal));
    }
    let text = choice.message.content.ok_or_else(|| {
        Error::InvalidModelOutput("chat completion contained no message content".into())
    })?;
    Ok((text, usage))
}

fn openrouter_provider(provider: &str) -> Value {
    json!({
        "only": [provider],
        "allow_fallbacks": false,
        "require_parameters": true
    })
}

fn openrouter_reasoning(enabled: bool, effort: &str) -> Value {
    if !enabled || matches!(effort, "none" | "nothink") {
        json!({"enabled": false, "exclude": true})
    } else {
        json!({"effort": effort, "exclude": true})
    }
}

fn openrouter_message(content: &ModelContent) -> Value {
    let role = if content.role == "model" {
        "assistant"
    } else {
        "user"
    };
    json!({"role": role, "content": content.visible_text()})
}

fn request_content(input: &crate::types::CallInput) -> Value {
    match input {
        crate::types::CallInput::Text(text) => {
            json!([{"type": "input_text", "text": text}])
        }
        crate::types::CallInput::Parts(parts) => Value::Array(
            parts
                .iter()
                .map(|part| {
                    let mut value = json!({"type": "input_text", "text": part.text});
                    if part.cache_boundary {
                        value["prompt_cache_breakpoint"] = json!({"mode": "explicit"});
                    }
                    value
                })
                .collect(),
        ),
    }
}

#[derive(Deserialize)]
struct OpenAiResponseEnvelope {
    status: String,
    #[serde(default)]
    output: Vec<OpenAiResponseItem>,
    error: Option<ApiError>,
    usage: Option<OpenAiUsage>,
}

#[derive(Deserialize)]
struct OpenAiResponseItem {
    #[serde(default)]
    content: Vec<OpenAiResponseContent>,
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum OpenAiResponseContent {
    #[serde(rename = "output_text")]
    OutputText { text: String },
    #[serde(rename = "refusal")]
    Refusal { refusal: String },
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize)]
struct ChatCompletionEnvelope {
    #[serde(default)]
    choices: Vec<ChatCompletionChoice>,
    usage: Option<ChatCompletionUsage>,
}

#[derive(Deserialize)]
struct ChatCompletionChoice {
    message: ChatCompletionMessage,
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct ChatCompletionMessage {
    content: Option<String>,
    refusal: Option<String>,
}

#[derive(Default, Deserialize)]
struct ChatCompletionUsage {
    #[serde(default)]
    prompt_tokens: Option<u64>,
    #[serde(default)]
    prompt_tokens_details: ChatCompletionInputDetails,
    #[serde(default)]
    completion_tokens: u64,
    #[serde(default)]
    completion_tokens_details: ChatCompletionOutputDetails,
    #[serde(default)]
    total_tokens: u64,
}

#[derive(Default, Deserialize)]
struct ChatCompletionInputDetails {
    #[serde(default)]
    cached_tokens: u64,
    #[serde(default)]
    cache_write_tokens: u64,
}

#[derive(Default, Deserialize)]
struct ChatCompletionOutputDetails {
    #[serde(default)]
    reasoning_tokens: u64,
}

impl From<ChatCompletionUsage> for Usage {
    fn from(value: ChatCompletionUsage) -> Self {
        let reasoning_tokens = value.completion_tokens_details.reasoning_tokens;
        Self {
            input_tokens: value.prompt_tokens.unwrap_or(0),
            cached_input_tokens: value.prompt_tokens_details.cached_tokens,
            cache_write_input_tokens: value.prompt_tokens_details.cache_write_tokens,
            output_tokens: value.completion_tokens,
            visible_output_tokens: value.completion_tokens.saturating_sub(reasoning_tokens),
            reasoning_tokens,
            total_tokens: value.total_tokens,
        }
    }
}

#[derive(Default, Deserialize)]
struct OpenAiUsage {
    #[serde(default)]
    input_tokens: Option<u64>,
    #[serde(default)]
    input_tokens_details: OpenAiInputDetails,
    #[serde(default)]
    output_tokens: u64,
    #[serde(default)]
    output_tokens_details: OpenAiOutputDetails,
    #[serde(default)]
    total_tokens: u64,
}

#[derive(Default, Deserialize)]
struct OpenAiInputDetails {
    #[serde(default)]
    cached_tokens: u64,
}

#[derive(Default, Deserialize)]
struct OpenAiOutputDetails {
    #[serde(default)]
    reasoning_tokens: u64,
}

impl From<OpenAiUsage> for Usage {
    fn from(value: OpenAiUsage) -> Self {
        let reasoning_tokens = value.output_tokens_details.reasoning_tokens;
        Self {
            input_tokens: value.input_tokens.unwrap_or(0),
            cached_input_tokens: value.input_tokens_details.cached_tokens,
            cache_write_input_tokens: 0,
            output_tokens: value.output_tokens,
            visible_output_tokens: value.output_tokens.saturating_sub(reasoning_tokens),
            reasoning_tokens,
            total_tokens: value.total_tokens,
        }
    }
}

impl StructuredClient for OpenAiClient {
    fn cache_identity(&self) -> Option<String> {
        Some(crate::types::configuration_fingerprint(
            &serde_json::json!({
                "network": self.network.identity(),
                "endpoint": self.api_base,
                "model": self.model,
                "effort": self.reasoning_effort,
                "provider_mode": self.provider_mode
            }),
        ))
    }

    fn model_name(&self) -> &str {
        self.model_name()
    }

    fn backend_name(&self) -> &'static str {
        self.backend_name()
    }

    fn complete_native(
        &self,
        request: StructuredRequest,
    ) -> crate::BackendFuture<'_, crate::types::NativeOutput<Value>> {
        crate::complete_unmanaged_native(std::sync::Arc::new(self.clone()), request)
    }

    fn complete(
        &self,
        r: StructuredRequest,
    ) -> Pin<Box<dyn Future<Output = crate::Result<ModelOutput<Value>>> + Send + '_>> {
        crate::complete_unmanaged(std::sync::Arc::new(self.clone()), r)
    }
}

impl crate::ImplicitPrefixTransport for OpenAiClient {
    fn generate_with_prefix<'a>(
        &'a self,
        request: &'a crate::types::Invocation<crate::types::OptionsChecked>,
        context: &'a crate::LogicalContext,
        active_entries: &'a [crate::HistoryEntry],
        prompt_cache_key: Option<&'a str>,
    ) -> crate::BackendFuture<'a, crate::BackendResponse> {
        Box::pin(async move {
            let uses_native = context.uses_native_messages_for(active_entries);
            let input = context.http_input_for_entries(active_entries);
            let native_messages = if uses_native {
                context.messages_for_entries(active_entries)
            } else {
                Vec::new()
            };
            let cache_key = if self.backend_name() == "openai" {
                request
                    .request()
                    .options
                    .cache_key
                    .as_deref()
                    .or(prompt_cache_key)
            } else {
                request.request().options.cache_key.as_deref()
            };
            let out = self
                .complete_native(
                    request,
                    &native_messages,
                    context.kind.is_history(),
                    &input,
                    cache_key,
                )
                .await?;
            let ModelOutput {
                value,
                usage,
                metrics,
                input: model_input,
                context: response,
            } = out;
            let physical_input_tokens = metrics.physical_input_tokens;
            Ok(crate::BackendResponse {
                physical_input_tokens,
                output: ModelOutput {
                    value,
                    usage,
                    metrics,
                    input: model_input,
                    context: (),
                },
                response,
                handle: None,
            })
        })
    }
}

impl crate::Backend for OpenAiClient {
    fn cache_strategy(&self) -> crate::CacheStrategy<'_> {
        crate::CacheStrategy::ImplicitCrossSession(self)
    }

    fn cache_idle_ttl(&self) -> Option<Duration> {
        match self.provider_mode {
            HttpProviderMode::OpenRouter { .. } if self.model.starts_with("anthropic/") => {
                Some(Duration::from_secs(300))
            }
            _ => Some(Duration::from_secs(3600)),
        }
    }

    fn name(&self) -> &'static str {
        self.backend_name()
    }

    fn model(&self) -> &str {
        self.model_name()
    }

    fn configuration_summary(&self) -> Option<String> {
        Some(format!(
            "{}：{}",
            self.backend_name(),
            self.network.summary()
        ))
    }
    fn identity(&self) -> String {
        StructuredClient::cache_identity(self).unwrap()
    }

    fn policy(&self) -> crate::SessionPolicy {
        crate::SessionPolicy::new(self.context_limit)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ChatCompletionChoice, ChatCompletionEnvelope, ChatCompletionMessage, ChatCompletionUsage,
        HttpProviderMode, OpenAiClient, OpenAiProtocol, OpenAiResponseContent, OpenAiUsage,
        StructuredRequest, chat_completion_text, request_content,
    };
    use crate::backends::http::retryable_model_error;
    use nekos_contracts::Usage;
    use serde_json::json;

    #[test]
    fn responses_content_decodes_by_protocol_tag() {
        assert!(
            matches!(serde_json::from_value::<OpenAiResponseContent>(json!({"type":"output_text","text":"answer"})).unwrap(), OpenAiResponseContent::OutputText { text } if text == "answer")
        );
        assert!(matches!(
            serde_json::from_value::<OpenAiResponseContent>(
                json!({"type":"future_content","data":{}})
            )
            .unwrap(),
            OpenAiResponseContent::Unknown
        ));
        assert!(
            serde_json::from_value::<OpenAiResponseContent>(
                json!({"type":"output_text","refusal":"wrong payload"})
            )
            .is_err()
        );
        assert!(
            serde_json::from_value::<OpenAiResponseContent>(
                json!({"type":"refusal","text":"wrong payload"})
            )
            .is_err()
        );
    }

    #[test]
    fn openai_usage_preserves_visible_and_reasoning_split() {
        let provider: OpenAiUsage = serde_json::from_str(
            r#"{
                "input_tokens": 100,
                "input_tokens_details": { "cached_tokens": 80 },
                "output_tokens": 100,
                "output_tokens_details": { "reasoning_tokens": 70 },
                "total_tokens": 200
            }"#,
        )
        .unwrap();
        let usage: Usage = provider.into();

        assert_eq!(usage.output_tokens, 100);
        assert_eq!(usage.visible_output_tokens, 30);
        assert_eq!(usage.reasoning_tokens, 70);
    }

    #[test]
    fn chat_completion_usage_preserves_cache_and_reasoning_split() {
        let provider: ChatCompletionUsage = serde_json::from_str(
            r#"{
                "prompt_tokens": 100,
                "prompt_tokens_details": { "cached_tokens": 80, "cache_write_tokens": 15 },
                "completion_tokens": 100,
                "completion_tokens_details": { "reasoning_tokens": 70 },
                "total_tokens": 200
            }"#,
        )
        .unwrap();
        let usage: Usage = provider.into();

        assert_eq!(usage.input_tokens, 100);
        assert_eq!(usage.cached_input_tokens, 80);
        assert_eq!(usage.cache_write_input_tokens, 15);
        assert_eq!(usage.output_tokens, 100);
        assert_eq!(usage.visible_output_tokens, 30);
        assert_eq!(usage.reasoning_tokens, 70);
    }

    #[test]
    fn chat_completion_rejects_missing_truncated_and_refused_output() {
        let empty = ChatCompletionEnvelope {
            choices: Vec::new(),
            usage: None,
        };
        assert!(chat_completion_text(empty).is_err());

        let choice = |finish_reason: Option<&str>, content: Option<&str>, refusal: Option<&str>| {
            ChatCompletionEnvelope {
                choices: vec![ChatCompletionChoice {
                    message: ChatCompletionMessage {
                        content: content.map(str::to_owned),
                        refusal: refusal.map(str::to_owned),
                    },
                    finish_reason: finish_reason.map(str::to_owned),
                }],
                usage: None,
            }
        };
        let length = chat_completion_text(choice(Some("length"), Some("{}"), None)).unwrap_err();
        assert!(matches!(length, crate::Error::OutputLimit(_)));
        assert!(!retryable_model_error(&length, false));
        assert!(chat_completion_text(choice(Some("stop"), None, None)).is_err());
        assert!(chat_completion_text(choice(Some("stop"), None, Some("policy refusal"))).is_err());
    }

    #[test]
    fn multipart_request_preserves_cache_boundaries() {
        let content = request_content(&crate::types::CallInput::Parts(vec![
            crate::types::InputPart::cached("scene"),
            crate::types::InputPart::cached("history"),
            crate::types::InputPart::cached("shared"),
            crate::types::InputPart::text("audit"),
        ]));
        let parts = content.as_array().unwrap();

        assert_eq!(parts.len(), 4);
        assert!(parts[0].get("prompt_cache_breakpoint").is_some());
        assert!(parts[1].get("prompt_cache_breakpoint").is_some());
        assert!(parts[2].get("prompt_cache_breakpoint").is_some());
        assert!(parts[3].get("prompt_cache_breakpoint").is_none());
        assert_eq!(parts[0]["text"], "scene");
        assert_eq!(parts[1]["text"], "history");
        assert_eq!(parts[2]["text"], "shared");
        assert_eq!(parts[3]["text"], "audit");
    }

    fn request(limit: Option<u32>) -> crate::types::Invocation<crate::types::OptionsChecked> {
        crate::types::Invocation::new(StructuredRequest {
            name: "contract".into(),
            instructions: "system".into(),
            input: "input".into(),
            schema: json!({"type":"object","properties":{},"additionalProperties":false}),
            logical_context: None,
            options: crate::types::CallOptions {
                max_output_tokens: limit,
                ..Default::default()
            },
        })
        .check()
        .unwrap()
    }

    #[test]
    fn provider_modes_replace_the_entire_identity_and_request_policy() {
        let base = OpenAiClient::new(
            "key".into(),
            "http://localhost",
            "model".into(),
            1,
            "none".into(),
            super::NetworkSettings::new(None).unwrap(),
            crate::ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap(),
        )
        .unwrap();
        let deepseek = base
            .clone()
            .with_openrouter_provider("route".into())
            .unwrap()
            .with_deepseek()
            .unwrap();
        assert_eq!(deepseek.backend_name(), "deepseek");
        let (body, _) = deepseek
            .encode_request(
                &request(None),
                &[],
                false,
                &request(None).request().input,
                None,
            )
            .unwrap();
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"].as_array().unwrap().len(), 2);
        assert!(body.get("provider").is_none());
        let router = base
            .with_deepseek()
            .unwrap()
            .with_openrouter_provider("route".into())
            .unwrap();
        assert_eq!(router.backend_name(), "openrouter");
        let (body, _) = router
            .encode_request(
                &request(None),
                &[],
                false,
                &request(None).request().input,
                None,
            )
            .unwrap();
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"].as_array().unwrap().len(), 2);
        assert!(body.get("provider").is_some());
    }

    #[test]
    fn no_configured_output_limit_means_no_wire_limit_for_every_provider() {
        for mode in [
            HttpProviderMode::OpenAi,
            HttpProviderMode::DeepSeek,
            HttpProviderMode::OpenRouter {
                route: "route".into(),
            },
        ] {
            let mut client = OpenAiClient::new(
                "key".into(),
                "http://localhost",
                "model".into(),
                1,
                "none".into(),
                super::NetworkSettings::new(None).unwrap(),
                crate::ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap(),
            )
            .unwrap();
            client.provider_mode = mode;
            let (unlimited, _) = client
                .encode_request(
                    &request(None),
                    &[],
                    false,
                    &request(None).request().input,
                    None,
                )
                .unwrap();
            assert!(unlimited.get("max_tokens").is_none());
            assert!(unlimited.get("max_output_tokens").is_none());
            let (limited, _) = client
                .encode_request(
                    &request(Some(123)),
                    &[],
                    false,
                    &request(Some(123)).request().input,
                    None,
                )
                .unwrap();
            let field = if client.provider_mode.protocol() == OpenAiProtocol::Responses {
                "max_output_tokens"
            } else {
                "max_tokens"
            };
            assert_eq!(limited[field], 123);
        }
    }

    #[test]
    fn cache_idle_ttl_matches_provider_policy() {
        use crate::Backend;
        use std::time::Duration;

        let openai = OpenAiClient::new(
            "key".into(),
            "http://localhost",
            "gpt-5".into(),
            1,
            "none".into(),
            super::NetworkSettings::new(None).unwrap(),
            crate::ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap(),
        )
        .unwrap();
        assert_eq!(openai.cache_idle_ttl(), Some(Duration::from_secs(3600)));

        let deepseek = openai.clone().with_deepseek().unwrap();
        assert_eq!(deepseek.cache_idle_ttl(), Some(Duration::from_secs(3600)));

        let openrouter_other = openai
            .with_openrouter_provider("route".into())
            .unwrap();
        assert_eq!(
            openrouter_other.cache_idle_ttl(),
            Some(Duration::from_secs(3600))
        );

        let openrouter_claude = OpenAiClient::new_openrouter(
            "key".into(),
            "http://localhost",
            "anthropic/claude-sonnet-4".into(),
            1,
            "none".into(),
            "anthropic".into(),
            super::NetworkSettings::new(None).unwrap(),
            crate::ContextLimitPolicy::new(200_000, 0.8, 0.9).unwrap(),
        )
        .unwrap();
        assert_eq!(
            openrouter_claude.cache_idle_ttl(),
            Some(Duration::from_secs(300))
        );
    }
}
