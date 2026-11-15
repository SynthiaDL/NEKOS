//! Gemini HTTP transport and explicit context cache adapter.
use super::{
    NetworkSettings, decode_api_response, duration_ms, elapsed_ms, normalize_schema_for_provider,
    retryable_model_error,
};
use crate::{
    contracts::Usage,
    inference::{
        Error, Result,
        types::{
            CacheFuture, CacheOutput, ExplicitCache, ModelContent, ModelMetrics, ModelOutput,
            NativeOutput, StructuredClient, StructuredRequest,
        },
    },
};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    future::Future,
    net::IpAddr,
    pin::Pin,
    time::{Duration, Instant},
};

#[derive(Clone)]
pub struct GeminiClient {
    thinking_enabled: bool,
    http: reqwest::Client,
    network: NetworkSettings,
    bind_address: Option<IpAddr>,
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
        network: NetworkSettings,
        bind_address: Option<IpAddr>,
    ) -> Result<Self> {
        Ok(Self {
            thinking_enabled: false,
            http: network.client(bind_address, super::DEFAULT_REQUEST_TIMEOUT)?,
            network,
            bind_address,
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
                &crate::inference::Delivery::Inline { messages: &[] },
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
        delivery: &crate::inference::Delivery<'_>,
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
        normalize_schema_for_provider(&mut schema);
        let user = ModelContent::user_text(input.text());
        let mut contents: Vec<_> = match delivery {
            crate::inference::Delivery::Inline { messages } => messages.to_vec(),
            crate::inference::Delivery::Cached { tail, .. } => tail.to_vec(),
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
            input: None,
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

    pub(crate) async fn create_cache(
        &self,
        system_instruction: &str,
        contents: &[&ModelContent],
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

    pub(crate) async fn count_tokens(&self, contents: &[&ModelContent]) -> Result<u64> {
        let body = json!({"contents": contents});
        let url = format!("{}/models/{}:countTokens", self.api_base, self.model);
        let (response, _, _): (GeminiCountTokensResponse, _, _) = self
            .request_json("count_tokens", reqwest::Method::POST, &url, &body)
            .await?;
        Ok(response.total_tokens)
    }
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

impl StructuredClient for GeminiClient {
    fn cache_identity(&self) -> Option<String> {
        Some(crate::inference::types::configuration_fingerprint(
            &serde_json::json!({
                "network": self.network.identity(),
                "bind_address": self.bind_address,
                "endpoint": self.api_base,
                "model": self.model,
                "thinking": self.thinking_enabled
            }),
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

impl ExplicitCache for GeminiClient {
    fn create_cache<'a>(
        &'a self,
        instructions: &'a str,
        contents: &'a [&'a ModelContent],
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

    fn count_tokens<'a>(&'a self, contents: &'a [&'a ModelContent]) -> CacheFuture<'a, u64> {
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

    fn explicit_cache(&self) -> Option<&dyn ExplicitCache> {
        Some(self)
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
            let input = context.http_input();
            let empty = crate::inference::Delivery::Inline { messages: &[] };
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
    use super::{GeminiUsage, gemini_thinking_config, parse_gemini_content};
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
}
