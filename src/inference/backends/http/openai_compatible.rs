//! `OpenAI` Responses and `OpenAI`-compatible Chat Completions HTTP transports.
use super::{
    ApiError, DEFAULT_REQUEST_TIMEOUT, NetworkSettings, decode_api_response, duration_ms,
    elapsed_ms, normalize_strict_schema_for_provider, retryable_model_error,
};
use crate::{
    contracts::Usage,
    inference::{
        Error, Result,
        types::{
            ModelContent, ModelMetrics, ModelOutput, NativeOutput, StructuredClient,
            StructuredRequest,
        },
    },
};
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
const DEEPSEEK_REQUEST_TIMEOUT: Duration = Duration::from_secs(300);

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

    fn new_with_mode(
        api_key: String,
        api_base: &str,
        model: String,
        max_attempts: u32,
        reasoning_effort: String,
        provider_mode: HttpProviderMode,
        network: NetworkSettings,
    ) -> Result<Self> {
        Ok(Self {
            http: network.client(None, provider_mode.request_timeout())?,
            network,
            api_key: SecretString::from(api_key),
            api_base: api_base.trim_end_matches('/').to_owned(),
            model,
            max_attempts: max_attempts.max(1),
            reasoning_effort,
            provider_mode,
        })
    }

    pub fn new(
        api_key: String,
        api_base: &str,
        model: String,
        max_attempts: u32,
        reasoning_effort: String,
        network: NetworkSettings,
    ) -> Result<Self> {
        Self::new_with_mode(
            api_key,
            api_base,
            model,
            max_attempts,
            reasoning_effort,
            HttpProviderMode::OpenAi,
            network,
        )
    }

    /// Construct a `DeepSeek` OpenAI-compatible Chat Completions client directly.
    pub fn new_deepseek(
        api_key: String,
        api_base: &str,
        model: String,
        max_attempts: u32,
        reasoning_effort: String,
        network: NetworkSettings,
    ) -> Result<Self> {
        Self::new_with_mode(
            api_key,
            api_base,
            model,
            max_attempts,
            reasoning_effort,
            HttpProviderMode::DeepSeek,
            network,
        )
    }

    /// Construct an `OpenRouter` OpenAI-compatible Chat Completions client pinned to one provider.
    pub fn new_openrouter(
        api_key: String,
        api_base: &str,
        model: String,
        max_attempts: u32,
        reasoning_effort: String,
        provider: String,
        network: NetworkSettings,
    ) -> Result<Self> {
        Self::new_with_mode(
            api_key,
            api_base,
            model,
            max_attempts,
            reasoning_effort,
            HttpProviderMode::OpenRouter { route: provider },
            network,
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
        history: &[&ModelContent],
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
        normalize_strict_schema_for_provider(&mut schema);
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
        history: &[&ModelContent],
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
            )
            .into()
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

    #[allow(clippy::too_many_lines)]
    async fn complete_native(
        &self,
        request: &crate::inference::types::Invocation<crate::inference::types::OptionsChecked>,
        history: &[&ModelContent],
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
        input: None,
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

fn request_content(input: &crate::inference::types::CallInput) -> Value {
    match input {
        crate::inference::types::CallInput::Text(text) => {
            json!([{"type": "input_text", "text": text}])
        }
        crate::inference::types::CallInput::Parts(parts) => Value::Array(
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

impl StructuredClient for OpenAiClient {
    fn cache_identity(&self) -> Option<String> {
        Some(crate::inference::types::configuration_fingerprint(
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

    fn generate<'a>(
        &'a self,
        request: &'a crate::inference::types::Invocation<crate::inference::types::OptionsChecked>,
        context: &'a crate::inference::LogicalContext,
        _handle: Option<&'a str>,
        _events: &'a dyn crate::inference::SessionEvents,
        delivery: &'a crate::inference::Delivery<'a>,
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
                input: model_input,
                context: response,
            } = out;
            Ok(crate::inference::BackendResponse {
                physical_input_tokens: None,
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

#[cfg(test)]
mod tests {
    use super::{
        ChatCompletionChoice, ChatCompletionEnvelope, ChatCompletionMessage, ChatCompletionUsage,
        HttpProviderMode, OpenAiClient, OpenAiProtocol, OpenAiResponseContent, OpenAiUsage,
        StructuredRequest, chat_completion_text, request_content, retryable_model_error,
    };
    use crate::contracts::Usage;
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
        assert!(matches!(length, crate::inference::Error::OutputLimit(_)));
        assert!(!retryable_model_error(&length, false));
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
            super::NetworkSettings::new(None, None).unwrap(),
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
                super::NetworkSettings::new(None, None).unwrap(),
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
