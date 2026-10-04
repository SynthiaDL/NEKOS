use std::{
    future::Future,
    net::IpAddr,
    time::{Duration, Instant},
};

use reqwest::header::RETRY_AFTER;
use schemars::{JsonSchema, schema_for};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{
    Error, Result,
    runtime_types::{
        AuditResult, TurnDraft, Usage, VerificationResult, WriterContent, WriterResult,
        WriterResultWithOptions,
    },
};

const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
const OPENROUTER_REQUEST_TIMEOUT: Duration = DEFAULT_REQUEST_TIMEOUT;

#[derive(Debug, Clone)]
pub struct ModelOutput<T> {
    pub value: T,
    pub usage: Usage,
    pub metrics: ModelMetrics,
    pub response: Option<WriterContent>,
    pub continuation: Option<CorrectorContinuation>,
}

impl<T> ModelOutput<T> {
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> ModelOutput<U> {
        ModelOutput {
            value: f(self.value),
            usage: self.usage,
            metrics: self.metrics,
            response: self.response,
            continuation: self.continuation,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CorrectorContinuation {
    pub thread_id: String,
    pub turn_id: String,
    pub lane: String,
}

#[derive(Debug, Clone)]
pub struct CorrectorScope {
    pub session_id: String,
    pub attempt_id: String,
    pub request_id: String,
    pub lane: String,
    pub parent_turn_id: Option<String>,
    pub context_revision: u64,
    pub config_fingerprint: String,
    pub full_context: bool,
    pub authoritative_turn_ids: Vec<String>,
    pub base_instructions: String,
    pub developer_instructions: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModelMetrics {
    pub duration_ms: u64,
    pub request_attempts: u32,
    pub retry_wait_ms: u64,
}

#[derive(Debug, Clone)]
pub struct CacheOutput {
    pub name: String,
    pub expires_at: String,
    pub cached_tokens: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriterCacheMode {
    Explicit,
    Inline,
}

pub trait WriterClient: Send + Sync {
    fn model_name(&self) -> &str;
    fn backend_name(&self) -> &'static str {
        "gemini"
    }
    fn cache_mode(&self) -> WriterCacheMode {
        WriterCacheMode::Explicit
    }
    fn create_cache(
        &self,
        system_instruction: &str,
        contents: &[WriterContent],
        display_name: &str,
        ttl_seconds: u64,
    ) -> impl Future<Output = Result<CacheOutput>> + Send;
    fn renew_cache(
        &self,
        cache_name: &str,
        ttl_seconds: u64,
    ) -> impl Future<Output = Result<CacheOutput>> + Send;
    fn count_tokens(&self, contents: &[WriterContent]) -> impl Future<Output = Result<u64>> + Send;
    fn write(
        &self,
        system_instruction: &str,
        history: &[WriterContent],
        input: &str,
        cache_name: Option<&str>,
        options_enabled: bool,
        thinking_enabled: bool,
    ) -> impl Future<Output = Result<ModelOutput<TurnDraft>>> + Send;
}

pub trait CorrectorClient: Send + Sync {
    fn model_name(&self) -> &str;
    fn backend_name(&self) -> &'static str {
        "openai"
    }
    fn serializes_session_attempts(&self) -> bool {
        false
    }
    fn sync_committed_attempt(&self, _attempt_id: &str) -> impl Future<Output = Result<()>> + Send {
        std::future::ready(Ok(()))
    }
    fn audit(
        &self,
        cache_prefix: &str,
        anchored_history: &str,
        shared_input: &str,
        input: &str,
        cache_key: &str,
    ) -> impl Future<Output = Result<ModelOutput<AuditResult>>> + Send;
    fn verify(
        &self,
        cache_prefix: &str,
        anchored_history: &str,
        shared_input: &str,
        input: &str,
        cache_key: &str,
    ) -> impl Future<Output = Result<ModelOutput<VerificationResult>>> + Send;
    fn audit_scoped(
        &self,
        _scope: CorrectorScope,
        cache_prefix: &str,
        anchored_history: &str,
        shared_input: &str,
        input: &str,
        cache_key: &str,
    ) -> impl Future<Output = Result<ModelOutput<AuditResult>>> + Send {
        self.audit(
            cache_prefix,
            anchored_history,
            shared_input,
            input,
            cache_key,
        )
    }

    fn verify_scoped(
        &self,
        _scope: CorrectorScope,
        cache_prefix: &str,
        anchored_history: &str,
        shared_input: &str,
        input: &str,
        cache_key: &str,
    ) -> impl Future<Output = Result<ModelOutput<VerificationResult>>> + Send {
        self.verify(
            cache_prefix,
            anchored_history,
            shared_input,
            input,
            cache_key,
        )
    }
}

pub struct GeminiWriterClient {
    http: reqwest::Client,
    api_key: SecretString,
    api_base: String,
    model: String,
    max_attempts: u32,
}

impl GeminiWriterClient {
    pub fn new_with_network(
        api_key: String,
        api_base: &str,
        model: &str,
        max_attempts: u32,
        proxy: Option<&str>,
        bind_address: Option<IpAddr>,
    ) -> Result<Self> {
        Ok(Self {
            http: http_client(proxy, bind_address)?,
            api_key: SecretString::from(api_key),
            api_base: api_base.trim_end_matches('/').to_owned(),
            model: model.trim_start_matches("models/").to_owned(),
            max_attempts: max_attempts.max(1),
        })
    }

    fn model_resource(&self) -> String {
        format!("models/{}", self.model)
    }

    pub(crate) async fn generate<T>(
        &self,
        system_instruction: &str,
        history: &[WriterContent],
        input: &str,
        cache_name: Option<&str>,
        thinking_enabled: bool,
        thinking_level: Option<&str>,
    ) -> Result<ModelOutput<T>>
    where
        T: DeserializeOwned + Serialize + JsonSchema,
    {
        let mut schema = serde_json::to_value(schema_for!(T))?;
        crate::activity_planner::specialize_schema(&mut schema, input);
        normalize_schema(&mut schema);
        let mut contents = history.to_vec();
        contents.push(WriterContent::user_text(input));
        let mut body = json!({
            "contents": contents,
            "generationConfig": {
                "responseMimeType": "application/json",
                "responseJsonSchema": schema
            }
        });
        body["generationConfig"]["thinkingConfig"] =
            gemini_thinking_config(&self.model, thinking_enabled);
        if let Some(level) = thinking_level {
            body["generationConfig"]["thinkingConfig"] =
                json!({"includeThoughts": false, "thinkingLevel": level});
        }
        if let Some(cache_name) = cache_name {
            body["cachedContent"] = json!(cache_name);
        } else {
            body["systemInstruction"] = json!({"parts": [{"text": system_instruction}]});
        }
        let url = format!("{}/models/{}:generateContent", self.api_base, self.model);
        let started_at = Instant::now();
        let (response, request_attempts, retry_wait_ms): (GeminiGenerateResponse, _, _) = self
            .request_json("writer", reqwest::Method::POST, &url, &body)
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
            response: Some(content),
            continuation: None,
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

impl WriterClient for GeminiWriterClient {
    fn model_name(&self) -> &str {
        &self.model
    }

    async fn create_cache(
        &self,
        system_instruction: &str,
        contents: &[WriterContent],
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

    async fn renew_cache(&self, cache_name: &str, ttl_seconds: u64) -> Result<CacheOutput> {
        let body = json!({"ttl": format!("{ttl_seconds}s")});
        let url = format!("{}/{}?updateMask=ttl", self.api_base, cache_name);
        let (response, _, _): (GeminiCacheResponse, _, _) = self
            .request_json("cache_renew", reqwest::Method::PATCH, &url, &body)
            .await?;
        response.into_cache_output()
    }

    async fn count_tokens(&self, contents: &[WriterContent]) -> Result<u64> {
        let body = json!({"contents": contents});
        let url = format!("{}/models/{}:countTokens", self.api_base, self.model);
        let (response, _, _): (GeminiCountTokensResponse, _, _) = self
            .request_json("count_tokens", reqwest::Method::POST, &url, &body)
            .await?;
        Ok(response.total_tokens)
    }

    async fn write(
        &self,
        system_instruction: &str,
        history: &[WriterContent],
        input: &str,
        cache_name: Option<&str>,
        options_enabled: bool,
        thinking_enabled: bool,
    ) -> Result<ModelOutput<TurnDraft>> {
        tracing::debug!(
            stage = "writer",
            model = self.model,
            options_enabled,
            thinking_enabled,
            cache_mode = if cache_name.is_some() {
                "explicit"
            } else {
                "inline"
            },
            "requesting Gemini writer"
        );
        if options_enabled {
            let output = self
                .generate::<WriterResultWithOptions>(
                    system_instruction,
                    history,
                    input,
                    cache_name,
                    thinking_enabled,
                    None,
                )
                .await?;
            Ok(ModelOutput {
                value: output.value.into(),
                usage: output.usage,
                metrics: output.metrics,
                response: output.response,
                continuation: output.continuation,
            })
        } else {
            let output = self
                .generate::<WriterResult>(
                    system_instruction,
                    history,
                    input,
                    cache_name,
                    thinking_enabled,
                    None,
                )
                .await?;
            Ok(ModelOutput {
                value: output.value.into(),
                usage: output.usage,
                metrics: output.metrics,
                response: output.response,
                continuation: output.continuation,
            })
        }
    }
}

#[cfg(test)]
#[path = "opus_outline_probe.rs"]
mod opus_outline_probe;

pub struct OpenRouterWriterClient {
    http: reqwest::Client,
    api_key: SecretString,
    api_base: String,
    model: String,
    provider: String,
    reasoning_effort: String,
    max_attempts: u32,
}

impl OpenRouterWriterClient {
    pub fn new(
        api_key: String,
        api_base: &str,
        model: String,
        provider: String,
        reasoning_effort: String,
        max_attempts: u32,
    ) -> Result<Self> {
        Ok(Self {
            http: http_client_with_timeout(None, None, OPENROUTER_REQUEST_TIMEOUT)?,
            api_key: SecretString::from(api_key),
            api_base: api_base.trim_end_matches('/').to_owned(),
            model,
            provider,
            reasoning_effort,
            max_attempts: max_attempts.max(1),
        })
    }

    async fn generate<T>(
        &self,
        system_instruction: &str,
        history: &[WriterContent],
        input: &str,
        thinking_enabled: bool,
        schema_name: &str,
    ) -> Result<ModelOutput<T>>
    where
        T: DeserializeOwned + Serialize + JsonSchema,
    {
        let mut schema = serde_json::to_value(schema_for!(T))?;
        normalize_strict_schema_for_provider(&mut schema);
        let schema_text = serde_json::to_string(&schema)?;
        let system = format!(
            "OUTPUT CONTRACT ({schema_name}, mandatory): return exactly one JSON object matching the schema below. Do not use Markdown or wrapper fields. The only top-level fields allowed are the fields in this schema.\nSchema: {schema_text}\n\n{system_instruction}"
        );
        let mut messages = Vec::with_capacity(history.len() + 2);
        messages.push(json!({"role": "system", "content": system}));
        messages.extend(history.iter().map(openrouter_message));
        messages.push(json!({"role": "user", "content": input}));
        let reasoning = openrouter_reasoning(thinking_enabled, &self.reasoning_effort);
        let mut body = json!({
            "model": self.model,
            "messages": messages,
            "reasoning": reasoning,
            "response_format": {
                "type": "json_schema",
                "json_schema": {
                    "name": schema_name,
                    "strict": true,
                    "schema": schema
                }
            },
            "provider": openrouter_provider(&self.provider),
            "max_tokens": 16_384
        });
        if self.model.starts_with("anthropic/") {
            // Anthropic prompt caching is opt-in on OpenRouter. A top-level breakpoint lets
            // OpenRouter advance the cached prefix as the conversation grows while preserving
            // the complete inline history used by this client.
            body["cache_control"] = json!({"type": "ephemeral"});
        }
        let url = format!("{}/chat/completions", self.api_base);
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
                Ok(response) => decode_openrouter_writer_response::<T>(response).await,
                Err(error) => Err(Error::Http(error)),
            };
            match result {
                Ok(mut output) => {
                    output.metrics = ModelMetrics {
                        duration_ms: elapsed_ms(started_at),
                        request_attempts: attempt,
                        retry_wait_ms,
                    };
                    return Ok(output);
                }
                Err(error)
                    if attempt < self.max_attempts && retryable_model_error(&error, false) =>
                {
                    let wait = error
                        .retry_after()
                        .unwrap_or(delay)
                        .min(Duration::from_secs(20));
                    tracing::warn!(stage = "writer", attempt, wait_ms = wait.as_millis(), error = %error, "retrying OpenRouter request");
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

impl WriterClient for OpenRouterWriterClient {
    fn model_name(&self) -> &str {
        &self.model
    }

    fn backend_name(&self) -> &'static str {
        "openrouter"
    }

    fn cache_mode(&self) -> WriterCacheMode {
        WriterCacheMode::Inline
    }

    fn create_cache(
        &self,
        _: &str,
        _: &[WriterContent],
        _: &str,
        _: u64,
    ) -> impl Future<Output = Result<CacheOutput>> + Send {
        std::future::ready(Err(Error::InvalidPromptConfig(
            "OpenRouter Writer does not support explicit cache creation".into(),
        )))
    }

    fn renew_cache(&self, _: &str, _: u64) -> impl Future<Output = Result<CacheOutput>> + Send {
        std::future::ready(Err(Error::InvalidPromptConfig(
            "OpenRouter Writer does not support explicit cache renewal".into(),
        )))
    }

    fn count_tokens(&self, _: &[WriterContent]) -> impl Future<Output = Result<u64>> + Send {
        std::future::ready(Err(Error::InvalidPromptConfig(
            "OpenRouter Writer does not expose a token-count endpoint".into(),
        )))
    }

    async fn write(
        &self,
        system_instruction: &str,
        history: &[WriterContent],
        input: &str,
        _: Option<&str>,
        options_enabled: bool,
        thinking_enabled: bool,
    ) -> Result<ModelOutput<TurnDraft>> {
        if options_enabled {
            self.generate::<WriterResultWithOptions>(
                system_instruction,
                history,
                input,
                thinking_enabled,
                "writer_result_with_options",
            )
            .await
            .map(|output| output.map(Into::into))
        } else {
            self.generate::<WriterResult>(
                system_instruction,
                history,
                input,
                thinking_enabled,
                "writer_result",
            )
            .await
            .map(|output| output.map(Into::into))
        }
    }
}

pub struct OpenAiCorrectorClient {
    http: reqwest::Client,
    api_key: SecretString,
    api_base: String,
    model: String,
    max_attempts: u32,
    instructions: String,
    reasoning_effort: String,
    protocol: OpenAiProtocol,
    openrouter_provider: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpenAiProtocol {
    Responses,
    ChatCompletions,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct CorrectorAuditWireResult {
    outcome: CorrectorOutcome,
    content: String,
    #[schemars(required)]
    elapsed_minutes: Option<u32>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct CorrectorVerificationWireResult {
    outcome: CorrectorOutcome,
    content: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum CorrectorOutcome {
    Pass,
    Revise,
}

impl OpenAiCorrectorClient {
    pub fn new(
        api_key: String,
        api_base: &str,
        model: String,
        max_attempts: u32,
        instructions: String,
        reasoning_effort: String,
    ) -> Result<Self> {
        Ok(Self {
            http: http_client(None, None)?,
            api_key: SecretString::from(api_key),
            api_base: api_base.trim_end_matches('/').to_owned(),
            model,
            max_attempts: max_attempts.max(1),
            instructions,
            reasoning_effort,
            protocol: OpenAiProtocol::Responses,
            openrouter_provider: None,
        })
    }

    /// Use an OpenAI-compatible Chat Completions endpoint instead of Responses.
    #[must_use]
    pub fn with_chat_completions(mut self) -> Self {
        self.protocol = OpenAiProtocol::ChatCompletions;
        self
    }

    /// Route OpenAI-compatible chat requests through one pinned `OpenRouter` provider.
    pub fn with_openrouter_provider(mut self, provider: String) -> Result<Self> {
        self.http = http_client_with_timeout(None, None, OPENROUTER_REQUEST_TIMEOUT)?;
        self.protocol = OpenAiProtocol::ChatCompletions;
        self.openrouter_provider = Some(provider);
        Ok(self)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn structured<T>(
        &self,
        instructions: &str,
        developer_instructions: &str,
        cache_prefix: &str,
        anchored_history: &str,
        shared_input: &str,
        input: &str,
        cache_key: &str,
        name: &str,
    ) -> Result<ModelOutput<T>>
    where
        T: DeserializeOwned + Serialize + JsonSchema,
    {
        self.structured_with_effort(
            instructions,
            developer_instructions,
            cache_prefix,
            anchored_history,
            shared_input,
            input,
            cache_key,
            name,
            &self.reasoning_effort,
        )
        .await
    }

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    async fn structured_with_effort<T>(
        &self,
        instructions: &str,
        developer_instructions: &str,
        cache_prefix: &str,
        anchored_history: &str,
        shared_input: &str,
        input: &str,
        cache_key: &str,
        name: &str,
        reasoning_effort: &str,
    ) -> Result<ModelOutput<T>>
    where
        T: DeserializeOwned + Serialize + JsonSchema,
    {
        let mut schema = serde_json::to_value(schema_for!(T))?;
        crate::wire_schema::specialize_audit(&mut schema, name);
        crate::activity_planner::specialize_schema(&mut schema, input);
        normalize_schema(&mut schema);
        close_object_schemas(&mut schema);
        let (body, url) = match self.protocol {
            OpenAiProtocol::Responses => (
                json!({
                    "model": self.model,
                    "instructions": instructions,
                    "input": [{
                        "role": "developer",
                        "content": [{"type": "input_text", "text": developer_instructions}]
                    }, {
                        "role": "user",
                        "content": corrector_content(cache_prefix, anchored_history, shared_input, input)
                    }],
                    "store": false,
                    "prompt_cache_key": cache_key,
                    "prompt_cache_options": {"mode": "explicit"},
                    "reasoning": {"effort": reasoning_effort},
                    "text": {"format": {"type": "json_schema", "name": name, "strict": true, "schema": schema}}
                }),
                format!("{}/responses", self.api_base),
            ),
            OpenAiProtocol::ChatCompletions => {
                let schema_text = serde_json::to_string(&schema)?;
                let system = format!(
                    "OUTPUT CONTRACT (mandatory): return exactly one JSON object matching the schema below. Do not use `answer`, `review`, Markdown, or wrapper fields. The only top-level fields allowed are the fields in this schema.\nSchema: {schema_text}\n\n{instructions}"
                );
                let user = format!(
                    "{}\n\nReminder: output only the required JSON object with the exact schema fields.",
                    corrector_text(cache_prefix, anchored_history, shared_input, input)
                );
                let mut messages = vec![json!({"role": "system", "content": system})];
                if !developer_instructions.trim().is_empty() {
                    messages.push(json!({"role": "developer", "content": developer_instructions}));
                }
                messages.push(json!({"role": "user", "content": user}));
                let mut body = json!({
                        "model": self.model,
                        "messages": messages,
                    "reasoning_effort": reasoning_effort,
                    "response_format": {"type": "json_object"},
                    "max_tokens": 32768
                });
                if let Some(provider) = &self.openrouter_provider {
                    body.as_object_mut().unwrap().remove("reasoning_effort");
                    body["reasoning"] = openrouter_reasoning(true, reasoning_effort);
                    // Keep JSON mode portable across pinned OpenRouter endpoints; the full
                    // schema remains in the system contract and local validation.
                    body["response_format"] = json!({"type": "json_object"});
                    body["provider"] = openrouter_provider(provider);
                    body["max_tokens"] = json!(openrouter_max_tokens(name));
                }
                (body, format!("{}/chat/completions", self.api_base))
            }
        };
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
                Ok(response) => match self.protocol {
                    OpenAiProtocol::Responses => decode_openai_response::<T>(response).await,
                    OpenAiProtocol::ChatCompletions => {
                        decode_chat_completion_response::<T>(response).await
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
                    let backend = if self.openrouter_provider.is_some() {
                        "OpenRouter"
                    } else {
                        "OpenAI"
                    };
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

impl CorrectorClient for OpenAiCorrectorClient {
    fn model_name(&self) -> &str {
        &self.model
    }

    fn backend_name(&self) -> &'static str {
        if self.openrouter_provider.is_some() {
            "openrouter"
        } else {
            "openai"
        }
    }

    async fn audit_scoped(
        &self,
        scope: CorrectorScope,
        cache_prefix: &str,
        anchored_history: &str,
        shared_input: &str,
        input: &str,
        key: &str,
    ) -> Result<ModelOutput<AuditResult>> {
        let name = format!(
            "audit_{}",
            scope.lane.split(':').nth(1).unwrap_or("generic")
        );
        let output = self
            .structured::<CorrectorAuditWireResult>(
                &scope.base_instructions,
                &scope.developer_instructions,
                cache_prefix,
                anchored_history,
                shared_input,
                input,
                &format!("{key}:{name}"),
                &name,
            )
            .await?;
        Ok(ModelOutput {
            value: AuditResult {
                requires_revision: output.value.outcome == CorrectorOutcome::Revise,
                review: output.value.content,
                elapsed_minutes: output.value.elapsed_minutes,
            },
            usage: output.usage,
            metrics: output.metrics,
            response: None,
            continuation: None,
        })
    }

    async fn verify_scoped(
        &self,
        scope: CorrectorScope,
        cache_prefix: &str,
        anchored_history: &str,
        shared_input: &str,
        input: &str,
        key: &str,
    ) -> Result<ModelOutput<VerificationResult>> {
        let output = self
            .structured::<CorrectorVerificationWireResult>(
                &scope.base_instructions,
                &scope.developer_instructions,
                cache_prefix,
                anchored_history,
                shared_input,
                input,
                &format!("{key}:verification"),
                "verification_result",
            )
            .await?;
        Ok(ModelOutput {
            value: VerificationResult {
                passed: output.value.outcome == CorrectorOutcome::Pass,
                review: output.value.content,
            },
            usage: output.usage,
            metrics: output.metrics,
            response: None,
            continuation: None,
        })
    }

    async fn audit(
        &self,
        cache_prefix: &str,
        anchored_history: &str,
        shared_input: &str,
        input: &str,
        cache_key: &str,
    ) -> Result<ModelOutput<AuditResult>> {
        let output = self
            .structured::<CorrectorAuditWireResult>(
                &self.instructions,
                "",
                cache_prefix,
                anchored_history,
                shared_input,
                input,
                cache_key,
                "corrector_result",
            )
            .await?;
        Ok(ModelOutput {
            value: AuditResult {
                requires_revision: output.value.outcome == CorrectorOutcome::Revise,
                review: output.value.content,
                elapsed_minutes: output.value.elapsed_minutes,
            },
            usage: output.usage,
            metrics: output.metrics,
            response: None,
            continuation: None,
        })
    }

    async fn verify(
        &self,
        cache_prefix: &str,
        anchored_history: &str,
        shared_input: &str,
        input: &str,
        cache_key: &str,
    ) -> Result<ModelOutput<VerificationResult>> {
        let output = self
            .structured::<CorrectorVerificationWireResult>(
                &self.instructions,
                "",
                cache_prefix,
                anchored_history,
                shared_input,
                input,
                cache_key,
                "corrector_result",
            )
            .await?;
        Ok(ModelOutput {
            value: VerificationResult {
                passed: output.value.outcome == CorrectorOutcome::Pass,
                review: output.value.content,
            },
            usage: output.usage,
            metrics: output.metrics,
            response: None,
            continuation: None,
        })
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
    content: Option<WriterContent>,
    finish_reason: Option<String>,
}

fn corrector_content(
    cache_prefix: &str,
    anchored_history: &str,
    shared_input: &str,
    input: &str,
) -> Value {
    json!([
        {
            "type": "input_text",
            "text": cache_prefix,
            "prompt_cache_breakpoint": {"mode": "explicit"}
        },
        {
            "type": "input_text",
            "text": anchored_history,
            "prompt_cache_breakpoint": {"mode": "explicit"}
        },
        {
            "type": "input_text",
            "text": shared_input,
            "prompt_cache_breakpoint": {"mode": "explicit"}
        },
        {"type": "input_text", "text": input}
    ])
}

fn corrector_text(
    cache_prefix: &str,
    anchored_history: &str,
    shared_input: &str,
    input: &str,
) -> String {
    [cache_prefix, anchored_history, shared_input, input].join("\n\n")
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
            match content.kind.as_str() {
                "output_text" => text = content.text,
                "refusal" => {
                    return Err(Error::Refusal(
                        content
                            .refusal
                            .unwrap_or_else(|| "unspecified refusal".into()),
                    ));
                }
                _ => {}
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
        response: None,
        continuation: None,
    })
}

async fn decode_chat_completion_response<T: DeserializeOwned>(
    response: reqwest::Response,
) -> Result<ModelOutput<T>> {
    let envelope: ChatCompletionEnvelope = decode_api_response(response).await?;
    let (text, usage) = chat_completion_text(envelope)?;
    let value = serde_json::from_str(&text)
        .map_err(|error| Error::InvalidModelOutput(error.to_string()))?;
    Ok(ModelOutput {
        value,
        usage,
        metrics: ModelMetrics::default(),
        response: None,
        continuation: None,
    })
}

async fn decode_openrouter_writer_response<T: DeserializeOwned>(
    response: reqwest::Response,
) -> Result<ModelOutput<T>> {
    let envelope: ChatCompletionEnvelope = decode_api_response(response).await?;
    let (text, usage) = chat_completion_text(envelope)?;
    let value = serde_json::from_str(&text)
        .map_err(|error| Error::InvalidModelOutput(error.to_string()))?;
    Ok(ModelOutput {
        value,
        usage,
        metrics: ModelMetrics::default(),
        response: Some(WriterContent::model_text(text)),
        continuation: None,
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

fn openrouter_max_tokens(_task: &str) -> u64 {
    8_192
}

fn retryable_model_error(error: &Error, retry_timeouts: bool) -> bool {
    if !retry_timeouts && matches!(error, Error::Http(http_error) if http_error.is_timeout()) {
        return false;
    }
    error.is_retryable()
}

fn openrouter_message(content: &WriterContent) -> Value {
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

fn parse_gemini_content<T: DeserializeOwned>(content: &WriterContent) -> Result<T> {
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
struct OpenAiResponseContent {
    #[serde(rename = "type")]
    kind: String,
    text: Option<String>,
    refusal: Option<String>,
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

#[cfg(test)]
mod tests {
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
            &crate::Error::Http(error),
            false
        ));
        server.join().unwrap();
    }
    use super::{
        ChatCompletionChoice, ChatCompletionEnvelope, ChatCompletionMessage, ChatCompletionUsage,
        CorrectorAuditWireResult, GeminiUsage, OpenAiUsage, chat_completion_text,
        close_object_schemas, corrector_content, gemini_thinking_config, normalize_schema,
        parse_gemini_content,
    };
    use crate::runtime_types::{TurnDraft, Usage, WriterContent, WriterResult};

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
        let content: WriterContent = serde_json::from_value(raw.clone()).unwrap();
        let draft: WriterResult = parse_gemini_content(&content).unwrap();

        assert_eq!(draft.narrative, "香草：完成。");
        assert_eq!(serde_json::to_value(&content).unwrap(), raw);
    }

    #[test]
    fn gemini_content_rejects_thought_only_text() {
        let content: WriterContent = serde_json::from_value(serde_json::json!({
            "role": "model",
            "parts": [{
                "thought": true,
                "text": "{\"narrative\":\"香草：完成。\"}",
                "thoughtSignature": "opaque"
            }]
        }))
        .unwrap();

        assert!(parse_gemini_content::<TurnDraft>(&content).is_err());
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
        assert!(matches!(length, crate::Error::OutputLimit(_)));
        assert!(!length.is_retryable());
        assert!(chat_completion_text(choice(Some("stop"), None, None)).is_err());
        assert!(chat_completion_text(choice(Some("stop"), None, Some("policy refusal"))).is_err());
    }

    #[test]
    fn corrector_wire_accepts_provider_metadata_but_requires_contract_fields() {
        let output: CorrectorAuditWireResult = serde_json::from_str(
            r#"{"outcome":"pass","content":"通过。","elapsed_minutes":12,"content_placeholder":"ignored"}"#,
        )
        .unwrap();
        assert_eq!(output.content, "通过。");
        assert!(
            serde_json::from_str::<CorrectorAuditWireResult>(r#"{"answer":"通过。"}"#).is_err()
        );
    }

    #[test]
    fn corrector_strict_schema_closes_object_while_wire_accepts_metadata() {
        let mut schema =
            serde_json::to_value(schemars::schema_for!(CorrectorAuditWireResult)).unwrap();
        normalize_schema(&mut schema);
        close_object_schemas(&mut schema);

        assert_eq!(schema["additionalProperties"], false);
        assert!(
            schema["required"]
                .as_array()
                .unwrap()
                .iter()
                .any(|field| field == "elapsed_minutes")
        );
    }

    #[test]
    fn corrector_request_has_cross_turn_and_same_turn_breakpoints() {
        let content = corrector_content("scene", "history", "shared", "audit");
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
