//! HTTP provider transports. Business roles and their output contracts live above this layer.
use crate::inference::{Error, Result};
use crate::{
    contracts::Usage,
    inference::types::{
        CacheFuture, CacheOutput, ExplicitCache, ModelContent, ModelMetrics, ModelOutput,
        NativeOutput, StructuredClient, StructuredRequest,
    },
};
use reqwest::header::RETRY_AFTER;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    future::Future,
    net::IpAddr,
    pin::Pin,
    time::{Duration, Instant},
};
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
const OPENROUTER_REQUEST_TIMEOUT: Duration = DEFAULT_REQUEST_TIMEOUT;
// DeepSeek thinking has long reasoning tails on full-history audits.
const DEEPSEEK_REQUEST_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Clone)]
pub struct GeminiClient {
    thinking_enabled: bool,
    http: reqwest::Client,
    api_key: SecretString,
    api_base: String,
    model: String,
    max_attempts: u32,
}

impl GeminiClient {
    pub fn model_name(&self) -> &str {
        &self.model
    }
    #[must_use]
    pub fn with_thinking(mut self, enabled: bool) -> Self {
        self.thinking_enabled = enabled;
        self
    }
    pub fn new_with_network(
        api_key: String,
        api_base: &str,
        model: &str,
        max_attempts: u32,
        proxy: Option<&str>,
        bind_address: Option<IpAddr>,
    ) -> Result<Self> {
        Ok(Self {
            thinking_enabled: false,
            http: http_client(proxy, bind_address)?,
            api_key: SecretString::from(api_key),
            api_base: api_base.trim_end_matches('/').to_owned(),
            model: model.trim_start_matches("models/").to_owned(),
            max_attempts: max_attempts.max(1),
        })
    }

    pub(crate) async fn complete_request(
        &self,
        r: StructuredRequest,
    ) -> Result<ModelOutput<Value>> {
        let invocation = crate::inference::types::Invocation::new(r).check()?;
        Ok(self
            .complete_with_delivery(
                &invocation,
                &crate::inference::Delivery::Inline { messages: vec![] },
                &invocation.request().input,
            )
            .await?
            .into_completion())
    }
    fn model_resource(&self) -> String {
        format!("models/{}", self.model)
    }

    async fn complete_with_delivery(
        &self,
        r: &crate::inference::types::Invocation<crate::inference::types::OptionsChecked>,
        delivery: &crate::inference::Delivery,
        input: &crate::inference::types::CallInput,
    ) -> Result<NativeOutput<Value>> {
        let r = r.request();
        if r.options.reasoning_effort.is_some() {
            return Err(crate::inference::types::CallOptions::unsupported(
                "gemini",
                "reasoning_effort",
            ));
        }
        if r.options.cache_key.is_some() {
            return Err(crate::inference::types::CallOptions::unsupported(
                "gemini",
                "cache_key",
            ));
        }
        let system_instruction = if r.developer_instructions.is_empty() {
            std::borrow::Cow::Borrowed(r.instructions.as_str())
        } else {
            std::borrow::Cow::Owned(format!(
                "{}\n\n{}",
                r.instructions, r.developer_instructions
            ))
        };
        let thinking_enabled = r.options.thinking_enabled.unwrap_or(self.thinking_enabled);
        let mut schema = r.schema.clone();
        normalize_schema(&mut schema);
        let user = ModelContent::user_text(input.text());
        let mut contents: Vec<_> = match delivery {
            crate::inference::Delivery::Inline { messages } => messages.iter().collect(),
            crate::inference::Delivery::Cached { tail, .. } => tail.iter().collect(),
        };
        contents.push(&user);
        let mut body = json!({
            "contents": contents,
            "generationConfig": {
                "responseMimeType": "application/json",
                "responseJsonSchema": schema
            }
        });
        if let Some(limit) = r.options.max_output_tokens {
            body["generationConfig"]["maxOutputTokens"] = json!(limit);
        }
        body["generationConfig"]["thinkingConfig"] =
            gemini_thinking_config(&self.model, thinking_enabled);
        match delivery {
            crate::inference::Delivery::Cached { name, .. } => body["cachedContent"] = json!(name),
            crate::inference::Delivery::Inline { .. } => {
                body["systemInstruction"] = json!({"parts": [{"text": system_instruction}]});
            }
        }
        let url = format!("{}/models/{}:generateContent", self.api_base, self.model);
        let started_at = Instant::now();
        let (response, request_attempts, retry_wait_ms): (GeminiGenerateResponse, _, _) = self
            .request_json(&r.name, reqwest::Method::POST, &url, &body)
            .await?;
        let usage = response.usage_metadata.unwrap_or_default().into();
        if let Some(feedback) = response.prompt_feedback
            && let Some(block) = feedback.block_reason
        {
            let mut detail = block;
            if let Some(message) = feedback.block_reason_message
                && !message.trim().is_empty()
            {
                detail.push_str(": ");
                detail.push_str(message.trim());
            }
            if !feedback.safety_ratings.is_empty()
                && let Ok(ratings) = serde_json::to_string(&feedback.safety_ratings)
            {
                detail.push_str("; safety_ratings=");
                detail.push_str(&ratings);
            }
            return Err(Error::Refusal(detail));
        }
        let candidate = response.candidates.into_iter().next().ok_or_else(|| {
            Error::InvalidModelOutput("Gemini response contained no candidates".into())
        })?;
        if let Some(reason) = candidate.finish_reason.as_deref()
            && reason != "STOP"
        {
            return Err(Error::Incomplete(format!("Gemini finishReason={reason}")));
        }
        let content = candidate.content.ok_or_else(|| {
            Error::InvalidModelOutput("Gemini response contained no content".into())
        })?;
        let value = parse_gemini_content(&content)?;
        Ok(ModelOutput {
            value,
            usage,
            metrics: ModelMetrics {
                duration_ms: elapsed_ms(started_at),
                request_attempts,
                retry_wait_ms,
            },
            context: Some(content),
        })
    }

    async fn request_json<T: DeserializeOwned>(
        &self,
        stage: &str,
        method: reqwest::Method,
        url: &str,
        body: &Value,
    ) -> Result<(T, u32, u64)> {
        let mut delay = Duration::from_millis(400);
        let mut retry_wait_ms = 0_u64;
        for attempt in 1..=self.max_attempts {
            let response = self
                .http
                .request(method.clone(), url)
                .header("x-goog-api-key", self.api_key.expose_secret())
                .json(body)
                .send()
                .await;
            let result = match response {
                Ok(response) => decode_api_response(response).await,
                Err(error) => Err(Error::Http(error)),
            };
            match result {
                Ok(value) => return Ok((value, attempt, retry_wait_ms)),
                Err(error)
                    if attempt < self.max_attempts && retryable_model_error(&error, false) =>
                {
                    let wait = error
                        .retry_after()
                        .unwrap_or(delay)
                        .min(Duration::from_secs(20));
                    tracing::warn!(stage, attempt, wait_ms = wait.as_millis(), error = %error, "retrying Gemini request");
                    retry_wait_ms = retry_wait_ms.saturating_add(duration_ms(wait));
                    tokio::time::sleep(wait).await;
                    delay = delay.saturating_mul(2);
                }
                Err(error) => return Err(error),
            }
        }
        unreachable!("bounded retry loop returns")
    }
}

#[derive(Clone)]
pub struct OpenRouterClient {
    transport: OpenAiClient,
}

impl OpenRouterClient {
    pub fn new(
        key: String,
        base: &str,
        model: String,
        provider: String,
        effort: String,
        attempts: u32,
    ) -> Result<Self> {
        Ok(Self {
            transport: OpenAiClient::new(key, base, model, attempts, effort)?
                .with_openrouter_provider(provider)?,
        })
    }
    pub fn model_name(&self) -> &str {
        self.transport.model_name()
    }
    pub(crate) async fn complete_request(
        &self,
        r: StructuredRequest,
    ) -> Result<ModelOutput<Value>> {
        self.transport.complete_request(r).await
    }
}

#[derive(Clone)]
pub struct OpenAiClient {
    http: reqwest::Client,
    api_key: SecretString,
    api_base: String,
    model: String,
    max_attempts: u32,
    reasoning_effort: String,
    provider_mode: HttpProviderMode,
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
    pub fn new(
        api_key: String,
        api_base: &str,
        model: String,
        max_attempts: u32,
        reasoning_effort: String,
    ) -> Result<Self> {
        Ok(Self {
            http: http_client(None, None)?,
            api_key: SecretString::from(api_key),
            api_base: api_base.trim_end_matches('/').to_owned(),
            model,
            max_attempts: max_attempts.max(1),
            reasoning_effort,
            provider_mode: HttpProviderMode::OpenAi,
        })
    }

    /// Use `DeepSeek`'s OpenAI-compatible Chat Completions endpoint (JSON mode, no developer role).
    pub fn with_deepseek(mut self) -> Result<Self> {
        self.http = http_client_with_timeout(None, None, DEEPSEEK_REQUEST_TIMEOUT)?;
        self.provider_mode = HttpProviderMode::DeepSeek;
        Ok(self)
    }

    /// Route OpenAI-compatible chat requests through one pinned `OpenRouter` provider.
    pub fn with_openrouter_provider(mut self, provider: String) -> Result<Self> {
        self.http = http_client_with_timeout(None, None, OPENROUTER_REQUEST_TIMEOUT)?;
        self.provider_mode = HttpProviderMode::OpenRouter { route: provider };
        Ok(self)
    }

    pub(crate) async fn complete_request(
        &self,
        request: StructuredRequest,
    ) -> Result<ModelOutput<Value>> {
        let invocation = crate::inference::types::Invocation::new(request).check()?;
        let request = invocation.request();
        Ok(self
            .complete_native(
                &invocation,
                &[],
                false,
                &request.input,
                request.options.cache_key.as_deref(),
            )
            .await?
            .into_completion())
    }
    fn encode_request(
        &self,
        request: &crate::inference::types::Invocation<crate::inference::types::OptionsChecked>,
        history: &[ModelContent],
        strict_schema: bool,
        input: &crate::inference::types::CallInput,
        cache_key: Option<&str>,
    ) -> Result<(Value, String)> {
        let request = request.request();
        if self.provider_mode.protocol() == OpenAiProtocol::ChatCompletions && cache_key.is_some() {
            return Err(crate::inference::types::CallOptions::unsupported(
                self.backend_name(),
                "cache_key",
            ));
        }
        let instructions = &request.instructions;
        let developer_instructions = &request.developer_instructions;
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
        normalize_schema(&mut schema);
        close_object_schemas(&mut schema);
        let (mut body, url) = match self.provider_mode.protocol() {
            OpenAiProtocol::Responses => (
                json!({
                    "model": self.model,
                    "instructions": instructions,
                    "input": [{
                        "role": "developer",
                        "content": [{"type": "input_text", "text": developer_instructions}]
                    }, {
                        "role": "user",
                        "content": request_content(input)
                    }],
                    "store": false,
                    "prompt_cache_key": cache_key,
                    "prompt_cache_options": {"mode": "explicit"},
                    "reasoning": {"effort": reasoning_effort},
                    "text": {"format": {"type": "json_schema", "name": name, "strict": true, "schema": schema}}
                }),
                format!("{}/responses", self.api_base),
            ),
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
        input: &crate::inference::types::CallInput,
        history: &[ModelContent],
        schema: &Value,
        reasoning_effort: &str,
        strict_schema: bool,
    ) -> Result<Value> {
        let instructions = &request.instructions;
        let developer_instructions = &request.developer_instructions;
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
                    ).into()
        };
        let mut messages = vec![json!({"role": "system", "content": system})];
        if !developer_instructions.trim().is_empty() {
            let role = if matches!(self.provider_mode, HttpProviderMode::DeepSeek) {
                "system"
            } else {
                "developer"
            };
            messages.push(json!({"role": role, "content": developer_instructions}));
        }
        messages.extend(history.iter().map(openrouter_message));
        messages.push(json!({"role": "user", "content": user}));
        let mut body = json!({
                "model": self.model,
                "messages": messages,
            "reasoning_effort": reasoning_effort,
            "response_format": {"type": "json_object"}
        });
        if let HttpProviderMode::OpenRouter { route: provider } = &self.provider_mode {
            body.as_object_mut().unwrap().remove("reasoning_effort");
            body["reasoning"] = openrouter_reasoning(
                request.options.thinking_enabled.unwrap_or(true),
                reasoning_effort,
            );
            // Keep JSON mode portable across pinned OpenRouter endpoints; the full
            // schema remains in the system contract and local validation.
            body["response_format"] = json!({"type": "json_object"});
            body["provider"] = openrouter_provider(provider);
            if strict_schema {
                body["response_format"] = json!({"type":"json_schema","json_schema":{"name":name,"strict":true,"schema":schema}});
                if self.model.starts_with("anthropic/") {
                    body["cache_control"] = json!({"type":"ephemeral"});
                }
            }
        }
        Ok(body)
    }
    #[allow(clippy::too_many_lines)]
    async fn complete_native(
        &self,
        request: &crate::inference::types::Invocation<crate::inference::types::OptionsChecked>,
        history: &[ModelContent],
        strict_schema: bool,
        input: &crate::inference::types::CallInput,
        cache_key: Option<&str>,
    ) -> Result<NativeOutput<Value>> {
        let (body, url) = self.encode_request(request, history, strict_schema, input, cache_key)?;
        let name = &request.request().name;
        let started_at = Instant::now();
        let mut delay = Duration::from_millis(400);
        let mut retry_wait_ms = 0_u64;
        for attempt in 1..=self.max_attempts {
            let response = self
                .http
                .post(&url)
                .bearer_auth(self.api_key.expose_secret())
                .json(&body)
                .send()
                .await;
            let result = match response {
                Ok(response) => match self.provider_mode.protocol() {
                    OpenAiProtocol::Responses => decode_openai_response::<Value>(response)
                        .await
                        .map(|o| o.with_context(None)),
                    OpenAiProtocol::ChatCompletions => {
                        decode_chat_completion_response::<Value>(response).await
                    }
                },
                Err(error) => Err(Error::Http(error)),
            };
            match result {
                Ok(mut value) => {
                    value.metrics = ModelMetrics {
                        duration_ms: elapsed_ms(started_at),
                        request_attempts: attempt,
                        retry_wait_ms,
                    };
                    return Ok(value);
                }
                Err(error)
                    if attempt < self.max_attempts && retryable_model_error(&error, false) =>
                {
                    let wait = error
                        .retry_after()
                        .unwrap_or(delay)
                        .min(Duration::from_secs(20));
                    let backend = self.backend_name();
                    tracing::warn!(stage = name, backend, attempt, wait_ms = wait.as_millis(), error = %error, "retrying model request");
                    retry_wait_ms = retry_wait_ms.saturating_add(duration_ms(wait));
                    tokio::time::sleep(wait).await;
                    delay = delay.saturating_mul(2);
                }
                Err(error) => return Err(error),
            }
        }
        unreachable!("bounded retry loop returns")
    }
}

#[derive(Deserialize)]
struct ApiErrorEnvelope {
    error: ApiError,
}

#[derive(Deserialize)]
struct ApiError {
    message: String,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiUsage {
    #[serde(default)]
    prompt_token_count: u64,
    #[serde(default)]
    cached_content_token_count: u64,
    #[serde(default)]
    candidates_token_count: u64,
    #[serde(default)]
    thoughts_token_count: u64,
    #[serde(default)]
    total_token_count: u64,
}

impl From<GeminiUsage> for Usage {
    fn from(value: GeminiUsage) -> Self {
        Self {
            input_tokens: value.prompt_token_count,
            cached_input_tokens: value.cached_content_token_count,
            cache_write_input_tokens: 0,
            output_tokens: value.candidates_token_count + value.thoughts_token_count,
            visible_output_tokens: value.candidates_token_count,
            reasoning_tokens: value.thoughts_token_count,
            total_tokens: value.total_token_count,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiGenerateResponse {
    #[serde(default)]
    candidates: Vec<GeminiCandidate>,
    prompt_feedback: Option<GeminiPromptFeedback>,
    usage_metadata: Option<GeminiUsage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiCandidate {
    content: Option<ModelContent>,
    finish_reason: Option<String>,
}

fn http_client(proxy: Option<&str>, bind_address: Option<IpAddr>) -> Result<reqwest::Client> {
    http_client_with_timeout(proxy, bind_address, DEFAULT_REQUEST_TIMEOUT)
}

fn http_client_with_timeout(
    proxy: Option<&str>,
    bind_address: Option<IpAddr>,
    timeout: Duration,
) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(timeout)
        .user_agent(concat!(
            env!("CARGO_PKG_NAME"),
            "/",
            env!("CARGO_PKG_VERSION")
        ));
    if let Some(proxy) = proxy.map(str::trim).filter(|proxy| !proxy.is_empty()) {
        builder = builder.proxy(reqwest::Proxy::all(proxy)?);
    }
    if let Some(bind_address) = bind_address {
        builder = builder.local_address(bind_address);
    }
    Ok(builder.build()?)
}

async fn decode_api_response<T: DeserializeOwned>(response: reqwest::Response) -> Result<T> {
    let status = response.status();
    let retry_after = retry_after(response.headers().get(RETRY_AFTER));
    let bytes = response.bytes().await?;
    if !status.is_success() {
        let message = serde_json::from_slice::<ApiErrorEnvelope>(&bytes)
            .ok()
            .map_or_else(
                || String::from_utf8_lossy(&bytes).into_owned(),
                |error| error.error.message,
            );
        return Err(Error::Api {
            status: status.as_u16(),
            message,
            retry_after,
        });
    }
    Ok(serde_json::from_slice(&bytes)?)
}

async fn decode_openai_response<T: DeserializeOwned>(
    response: reqwest::Response,
) -> Result<ModelOutput<T>> {
    let envelope: OpenAiResponseEnvelope = decode_api_response(response).await?;
    if envelope.status != "completed" {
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
    Ok(ModelOutput {
        value,
        usage: envelope.usage.unwrap_or_default().into(),
        metrics: ModelMetrics::default(),
        context: (),
    })
}

async fn decode_chat_completion_response<T: DeserializeOwned>(
    response: reqwest::Response,
) -> Result<NativeOutput<T>> {
    let envelope: ChatCompletionEnvelope = decode_api_response(response).await?;
    let (text, usage) = chat_completion_text(envelope)?;
    let value = serde_json::from_str(&text)
        .map_err(|error| Error::InvalidModelOutput(error.to_string()))?;
    Ok(ModelOutput {
        value,
        usage,
        metrics: ModelMetrics::default(),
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

fn retryable_model_error(error: &Error, retry_timeouts: bool) -> bool {
    if !retry_timeouts && matches!(error, Error::Http(http_error) if http_error.is_timeout()) {
        return false;
    }
    match error {
        Error::Http(error) => error.is_timeout() || error.is_connect() || error.is_request(),
        Error::Api { status, .. } => matches!(status, 408 | 409 | 429) || *status >= 500,
        Error::InvalidModelOutput(_) | Error::Incomplete(_) => true,
        _ => false,
    }
}

fn openrouter_message(content: &ModelContent) -> Value {
    let role = if content.role == "model" {
        "assistant"
    } else {
        "user"
    };
    let text = content
        .parts
        .iter()
        .filter(|part| part.get("thought").and_then(Value::as_bool) != Some(true))
        .filter_map(|part| part.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n");
    json!({"role": role, "content": text})
}

fn elapsed_ms(started_at: Instant) -> u64 {
    duration_ms(started_at.elapsed())
}

fn duration_ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

pub(crate) fn normalize_schema_for_provider(value: &mut Value) {
    match value {
        Value::Object(object) => {
            object.remove("$schema");
            if let Some(variants) = object.remove("oneOf") {
                object.insert("anyOf".into(), variants);
            }
            for child in object.values_mut() {
                normalize_schema_for_provider(child);
            }
        }
        Value::Array(items) => {
            for item in items {
                normalize_schema_for_provider(item);
            }
        }
        _ => {}
    }
}

pub(crate) fn normalize_strict_schema_for_provider(value: &mut Value) {
    normalize_schema_for_provider(value);
    close_object_schemas(value);
}

fn normalize_schema(value: &mut Value) {
    normalize_schema_for_provider(value);
}

fn close_object_schemas(value: &mut Value) {
    match value {
        Value::Object(object) => {
            for child in object.values_mut() {
                close_object_schemas(child);
            }
            if object.get("type").and_then(Value::as_str) == Some("object") {
                object.insert("additionalProperties".into(), Value::Bool(false));
                if let Some(properties) = object.get("properties").and_then(Value::as_object) {
                    let required = properties.keys().cloned().map(Value::String).collect();
                    object.insert("required".into(), Value::Array(required));
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                close_object_schemas(item);
            }
        }
        _ => {}
    }
}

fn retry_after(value: Option<&reqwest::header::HeaderValue>) -> Option<Duration> {
    value?
        .to_str()
        .ok()?
        .parse::<u64>()
        .ok()
        .map(Duration::from_secs)
}

fn gemini_thinking_config(model: &str, enabled: bool) -> Value {
    if enabled {
        return json!({"includeThoughts": false});
    }
    if model.starts_with("gemini-2.5") {
        json!({"includeThoughts": false, "thinkingBudget": 0})
    } else {
        // Gemini 3.8 cannot fully disable thinking; `low` is its minimum supported level.
        json!({"includeThoughts": false, "thinkingLevel": "low"})
    }
}

fn parse_gemini_content<T: DeserializeOwned>(content: &ModelContent) -> Result<T> {
    let mut last_error = None;
    for part in &content.parts {
        if part.get("thought").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let Some(text) = part.get("text").and_then(Value::as_str) else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        match serde_json::from_str(text) {
            Ok(value) => return Ok(value),
            Err(error) => last_error = Some(error),
        }
    }
    Err(Error::InvalidModelOutput(last_error.map_or_else(
        || "Gemini response contained no non-thought JSON text part".into(),
        |error| format!("Gemini response contained no valid JSON text part: {error}"),
    )))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiPromptFeedback {
    block_reason: Option<String>,
    #[serde(default)]
    block_reason_message: Option<String>,
    #[serde(default)]
    safety_ratings: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiCacheResponse {
    name: String,
    expire_time: Option<String>,
    usage_metadata: Option<GeminiCacheUsage>,
}

impl GeminiCacheResponse {
    fn into_cache_output(self) -> Result<CacheOutput> {
        let expires_at = self.expire_time.ok_or_else(|| {
            Error::InvalidModelOutput("Gemini cache response omitted expireTime".into())
        })?;
        Ok(CacheOutput {
            name: self.name,
            expires_at,
            cached_tokens: self
                .usage_metadata
                .map_or(0, |usage| usage.total_token_count),
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiCacheUsage {
    #[serde(default)]
    total_token_count: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiCountTokensResponse {
    total_tokens: u64,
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
    prompt_tokens: u64,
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
            input_tokens: value.prompt_tokens,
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
    input_tokens: u64,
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
            input_tokens: value.input_tokens,
            cached_input_tokens: value.input_tokens_details.cached_tokens,
            cache_write_input_tokens: 0,
            output_tokens: value.output_tokens,
            visible_output_tokens: value.output_tokens.saturating_sub(reasoning_tokens),
            reasoning_tokens,
            total_tokens: value.total_tokens,
        }
    }
}

impl GeminiClient {
    pub(crate) async fn create_cache(
        &self,
        system_instruction: &str,
        contents: &[ModelContent],
        display_name: &str,
        ttl_seconds: u64,
    ) -> Result<CacheOutput> {
        let body = json!({
            "model": self.model_resource(),
            "displayName": display_name,
            "systemInstruction": {"parts": [{"text": system_instruction}]},
            "contents": contents,
            "ttl": format!("{ttl_seconds}s")
        });
        let url = format!("{}/cachedContents", self.api_base);
        let (response, _, _): (GeminiCacheResponse, _, _) = self
            .request_json("cache_create", reqwest::Method::POST, &url, &body)
            .await?;
        response.into_cache_output()
    }

    pub(crate) async fn renew_cache(
        &self,
        cache_name: &str,
        ttl_seconds: u64,
    ) -> Result<CacheOutput> {
        let body = json!({"ttl": format!("{ttl_seconds}s")});
        let url = format!("{}/{}?updateMask=ttl", self.api_base, cache_name);
        let (response, _, _): (GeminiCacheResponse, _, _) = self
            .request_json("cache_renew", reqwest::Method::PATCH, &url, &body)
            .await?;
        response.into_cache_output()
    }

    pub(crate) async fn count_tokens(&self, contents: &[ModelContent]) -> Result<u64> {
        let body = json!({"contents": contents});
        let url = format!("{}/models/{}:countTokens", self.api_base, self.model);
        let (response, _, _): (GeminiCountTokensResponse, _, _) = self
            .request_json("count_tokens", reqwest::Method::POST, &url, &body)
            .await?;
        Ok(response.total_tokens)
    }
}

fn request_content(input: &crate::inference::types::CallInput) -> Value {
    match input {
        crate::inference::types::CallInput::Text(text) => {
            json!([{"type":"input_text", "text":text}])
        }
        crate::inference::types::CallInput::Parts(parts) => Value::Array(
            parts
                .iter()
                .map(|part| {
                    let mut value = json!({"type":"input_text", "text":part.text});
                    if part.cache_boundary {
                        value["prompt_cache_breakpoint"] = json!({"mode":"explicit"});
                    }
                    value
                })
                .collect(),
        ),
    }
}

impl StructuredClient for GeminiClient {
    fn cache_identity(&self) -> Option<String> {
        Some(crate::inference::types::configuration_fingerprint(
            &serde_json::json!({"endpoint":self.api_base,"model":self.model,"thinking":self.thinking_enabled}),
        ))
    }
    fn model_name(&self) -> &str {
        self.model_name()
    }
    fn backend_name(&self) -> &'static str {
        "gemini"
    }
    fn complete_native(
        &self,
        request: StructuredRequest,
    ) -> crate::inference::BackendFuture<'_, crate::inference::types::NativeOutput<Value>> {
        crate::inference::complete_unmanaged_native(std::sync::Arc::new(self.clone()), request)
    }
    fn complete(
        &self,
        r: StructuredRequest,
    ) -> Pin<Box<dyn Future<Output = crate::inference::Result<ModelOutput<Value>>> + Send + '_>>
    {
        if r.logical_context.is_some() {
            crate::inference::complete_unmanaged(std::sync::Arc::new(self.clone()), r)
        } else {
            Box::pin(self.complete_request(r))
        }
    }
}

impl StructuredClient for OpenAiClient {
    fn cache_identity(&self) -> Option<String> {
        Some(crate::inference::types::configuration_fingerprint(
            &serde_json::json!({"endpoint":self.api_base,"model":self.model,"effort":self.reasoning_effort,"provider_mode":self.provider_mode}),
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
    ) -> crate::inference::BackendFuture<'_, crate::inference::types::NativeOutput<Value>> {
        crate::inference::complete_unmanaged_native(std::sync::Arc::new(self.clone()), request)
    }
    fn complete(
        &self,
        r: StructuredRequest,
    ) -> Pin<Box<dyn Future<Output = crate::inference::Result<ModelOutput<Value>>> + Send + '_>>
    {
        if r.logical_context.is_some() {
            crate::inference::complete_unmanaged(std::sync::Arc::new(self.clone()), r)
        } else {
            Box::pin(self.complete_request(r))
        }
    }
}

impl StructuredClient for OpenRouterClient {
    fn cache_identity(&self) -> Option<String> {
        self.transport.cache_identity()
    }
    fn model_name(&self) -> &str {
        self.model_name()
    }
    fn backend_name(&self) -> &'static str {
        "openrouter"
    }
    fn complete_native(
        &self,
        request: StructuredRequest,
    ) -> crate::inference::BackendFuture<'_, crate::inference::types::NativeOutput<Value>> {
        crate::inference::complete_unmanaged_native(std::sync::Arc::new(self.clone()), request)
    }
    fn complete(
        &self,
        r: StructuredRequest,
    ) -> Pin<Box<dyn Future<Output = crate::inference::Result<ModelOutput<Value>>> + Send + '_>>
    {
        if r.logical_context.is_some() {
            crate::inference::complete_unmanaged(std::sync::Arc::new(self.clone()), r)
        } else {
            Box::pin(self.complete_request(r))
        }
    }
}

impl ExplicitCache for GeminiClient {
    fn create_cache<'a>(
        &'a self,
        instructions: &'a str,
        contents: &'a [ModelContent],
        name: &'a str,
        ttl: u64,
    ) -> CacheFuture<'a, CacheOutput> {
        Box::pin(GeminiClient::create_cache(
            self,
            instructions,
            contents,
            name,
            ttl,
        ))
    }
    fn renew_cache<'a>(&'a self, name: &'a str, ttl: u64) -> CacheFuture<'a, CacheOutput> {
        Box::pin(GeminiClient::renew_cache(self, name, ttl))
    }
    fn count_tokens<'a>(&'a self, contents: &'a [ModelContent]) -> CacheFuture<'a, u64> {
        Box::pin(GeminiClient::count_tokens(self, contents))
    }
}

impl crate::inference::Backend for GeminiClient {
    fn supports_sessions(&self) -> bool {
        false
    }
    fn name(&self) -> &'static str {
        "gemini"
    }
    fn model(&self) -> &str {
        self.model_name()
    }
    fn identity(&self) -> String {
        StructuredClient::cache_identity(self).unwrap()
    }
    fn explicit_cache(&self) -> Option<&dyn ExplicitCache> {
        Some(self)
    }
    fn generate<'a>(
        &'a self,
        request: &'a crate::inference::types::Invocation<crate::inference::types::OptionsChecked>,
        context: &'a crate::inference::LogicalContext,
        _handle: Option<&'a str>,
        _events: &'a dyn crate::inference::SessionEvents,
        delivery: &'a crate::inference::Delivery,
    ) -> crate::inference::BackendFuture<'a, crate::inference::BackendResponse> {
        Box::pin(async move {
            let input = context.http_input();
            let empty = crate::inference::Delivery::Inline { messages: vec![] };
            let delivery = if context.uses_native_messages() {
                delivery
            } else {
                &empty
            };
            let out = self
                .complete_with_delivery(request, delivery, &input)
                .await?;
            let ModelOutput {
                value,
                usage,
                metrics,
                context: response,
            } = out;
            Ok(crate::inference::BackendResponse {
                physical_input_tokens: None,
                output: ModelOutput {
                    value,
                    usage,
                    metrics,
                    context: (),
                },
                response,
                handle: None,
            })
        })
    }
}
impl crate::inference::Backend for OpenAiClient {
    fn supports_sessions(&self) -> bool {
        false
    }
    fn name(&self) -> &'static str {
        self.backend_name()
    }
    fn model(&self) -> &str {
        self.model_name()
    }
    fn identity(&self) -> String {
        StructuredClient::cache_identity(self).unwrap()
    }
    fn generate<'a>(
        &'a self,
        request: &'a crate::inference::types::Invocation<crate::inference::types::OptionsChecked>,
        context: &'a crate::inference::LogicalContext,
        _handle: Option<&'a str>,
        _events: &'a dyn crate::inference::SessionEvents,
        delivery: &'a crate::inference::Delivery,
    ) -> crate::inference::BackendFuture<'a, crate::inference::BackendResponse> {
        Box::pin(async move {
            let messages = delivery.inline_messages()?;
            let input = context.http_input();
            let mut derived_cache_key = None;
            let messages = if context.uses_native_messages() {
                messages
            } else {
                &[][..]
            };
            if self.backend_name() == "openai"
                && request.request().options.cache_key.is_none()
                && let Some(a) = &context.authority
            {
                derived_cache_key = Some(crate::inference::types::configuration_fingerprint(
                    &json!([
                        "logical-http-prefix-v1",
                        a.session_id,
                        a.lane,
                        a.context_revision,
                        request.request().instructions,
                        context.fixed
                    ]),
                ));
            }
            let out = self
                .complete_native(
                    request,
                    messages,
                    context.kind == crate::inference::ContextKind::History,
                    &input,
                    request
                        .request()
                        .options
                        .cache_key
                        .as_deref()
                        .or(derived_cache_key.as_deref()),
                )
                .await?;
            let ModelOutput {
                value,
                usage,
                metrics,
                context: response,
            } = out;
            Ok(crate::inference::BackendResponse {
                physical_input_tokens: None,
                output: ModelOutput {
                    value,
                    usage,
                    metrics,
                    context: (),
                },
                response,
                handle: None,
            })
        })
    }
}
impl crate::inference::Backend for OpenRouterClient {
    fn supports_sessions(&self) -> bool {
        false
    }
    fn name(&self) -> &'static str {
        "openrouter"
    }
    fn model(&self) -> &str {
        self.model_name()
    }
    fn identity(&self) -> String {
        StructuredClient::cache_identity(self).unwrap()
    }
    fn generate<'a>(
        &'a self,
        request: &'a crate::inference::types::Invocation<crate::inference::types::OptionsChecked>,
        context: &'a crate::inference::LogicalContext,
        handle: Option<&'a str>,
        events: &'a dyn crate::inference::SessionEvents,
        delivery: &'a crate::inference::Delivery,
    ) -> crate::inference::BackendFuture<'a, crate::inference::BackendResponse> {
        crate::inference::Backend::generate(
            &self.transport,
            request,
            context,
            handle,
            events,
            delivery,
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn responses_content_decodes_by_protocol_tag() {
        use super::OpenAiResponseContent;
        use serde_json::json;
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
    fn retry_policy_distinguishes_transient_api_failures_from_terminal_responses() {
        for (status, retry) in [
            (400, false),
            (401, false),
            (403, false),
            (404, false),
            (408, true),
            (409, true),
            (429, true),
            (500, true),
            (503, true),
        ] {
            let error = crate::inference::Error::Api {
                status,
                message: "provider diagnostic".into(),
                retry_after: None,
            };
            assert_eq!(
                super::retryable_model_error(&error, false),
                retry,
                "{status}"
            );
        }
        for error in [
            crate::inference::Error::Refusal("refused".into()),
            crate::inference::Error::OutputLimit("limit".into()),
            crate::inference::Error::InvalidCallOptions("invalid".into()),
            crate::inference::Error::Storage(crate::storage::Error::ConcurrentTurnConflict),
        ] {
            assert!(!super::retryable_model_error(&error, false));
        }
        assert!(super::retryable_model_error(
            &crate::inference::Error::Incomplete("incomplete".into()),
            false
        ));
    }

    #[tokio::test]
    async fn http_deadline_includes_waiting_for_response_and_is_not_retried() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (_stream, _) = listener.accept().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(100));
        });
        let client =
            super::http_client_with_timeout(None, None, std::time::Duration::from_millis(20))
                .unwrap();
        let error = client
            .get(format!("http://{address}"))
            .send()
            .await
            .unwrap_err();
        assert!(error.is_timeout());
        assert!(!super::retryable_model_error(
            &crate::inference::Error::Http(error),
            false
        ));
        server.join().unwrap();
    }
    use super::{
        ChatCompletionChoice, ChatCompletionEnvelope, ChatCompletionMessage, ChatCompletionUsage,
        GeminiUsage, OpenAiUsage, chat_completion_text, gemini_thinking_config,
        parse_gemini_content, request_content,
    };
    use crate::{contracts::Usage, inference::types::ModelContent};
    #[derive(serde::Deserialize)]
    struct ProbeResult {
        narrative: String,
    }

    #[test]
    fn gemini_usage_preserves_visible_and_reasoning_split() {
        let provider: GeminiUsage = serde_json::from_str(
            r#"{
                "promptTokenCount": 100,
                "cachedContentTokenCount": 80,
                "candidatesTokenCount": 30,
                "thoughtsTokenCount": 70,
                "totalTokenCount": 200
            }"#,
        )
        .unwrap();
        let usage: Usage = provider.into();

        assert_eq!(usage.output_tokens, 100);
        assert_eq!(usage.visible_output_tokens, 30);
        assert_eq!(usage.reasoning_tokens, 70);
    }

    #[test]
    fn gemini_content_skips_thought_and_empty_parts_without_losing_signatures() {
        let raw = serde_json::json!({
            "role": "model",
            "parts": [
                {
                    "thought": true,
                    "text": "not JSON",
                    "thoughtSignature": "thought-signature"
                },
                {
                    "text": "",
                    "thoughtSignature": "empty-signature"
                },
                {
                    "text": "{\"narrative\":\"香草：完成。\"}",
                    "thoughtSignature": "result-signature",
                    "providerExtension": {"kept": true}
                }
            ]
        });
        let content: ModelContent = serde_json::from_value(raw.clone()).unwrap();
        let draft: ProbeResult = parse_gemini_content(&content).unwrap();

        assert_eq!(draft.narrative, "香草：完成。");
        assert_eq!(serde_json::to_value(&content).unwrap(), raw);
    }

    #[test]
    fn gemini_content_rejects_thought_only_text() {
        let content: ModelContent = serde_json::from_value(serde_json::json!({
            "role": "model",
            "parts": [{
                "thought": true,
                "text": "{\"narrative\":\"香草：完成。\"}",
                "thoughtSignature": "opaque"
            }]
        }))
        .unwrap();

        assert!(parse_gemini_content::<ProbeResult>(&content).is_err());
    }

    #[test]
    fn gemini_thinking_toggle_uses_model_supported_minimum() {
        assert_eq!(
            gemini_thinking_config("gemini-3.8-flash", true),
            serde_json::json!({"includeThoughts": false})
        );
        assert_eq!(
            gemini_thinking_config("gemini-3.8-flash", false),
            serde_json::json!({"includeThoughts": false, "thinkingLevel": "low"})
        );
        assert_eq!(
            gemini_thinking_config("gemini-2.5-flash", false),
            serde_json::json!({"includeThoughts": false, "thinkingBudget": 0})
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
        assert!(matches!(length, crate::inference::Error::OutputLimit(_)));
        assert!(!super::retryable_model_error(&length, false));
        assert!(chat_completion_text(choice(Some("stop"), None, None)).is_err());
        assert!(chat_completion_text(choice(Some("stop"), None, Some("policy refusal"))).is_err());
    }

    #[test]
    fn multipart_request_preserves_cache_boundaries() {
        let content = request_content(&crate::inference::types::CallInput::Parts(vec![
            crate::inference::types::InputPart::cached("scene"),
            crate::inference::types::InputPart::cached("history"),
            crate::inference::types::InputPart::cached("shared"),
            crate::inference::types::InputPart::text("audit"),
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
}

#[cfg(test)]
mod provider_contract_tests {
    use super::*;
    fn request(
        limit: Option<u32>,
    ) -> crate::inference::types::Invocation<crate::inference::types::OptionsChecked> {
        crate::inference::types::Invocation::new(StructuredRequest {
            name: "contract".into(),
            instructions: "system".into(),
            developer_instructions: "question".into(),
            input: "input".into(),
            schema: json!({"type":"object","properties":{},"additionalProperties":false}),
            logical_context: None,
            options: crate::inference::types::CallOptions {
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
        assert_eq!(body["messages"][1]["role"], "system");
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
        assert_eq!(body["messages"][1]["role"], "developer");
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
}
