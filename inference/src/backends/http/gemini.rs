//! Gemini HTTP transport and explicit context cache adapter.
use super::{
    NetworkSettings, decode_api_response, elapsed_ms, normalize_schema_for_provider,
    retry_with_backoff,
};
use crate::{
    Error, Result,
    types::{
        CacheOutput, ModelContent, ModelMetrics, ModelOutput, NativeOutput, StructuredClient,
        StructuredRequest,
    },
};
use nekos_contracts::Usage;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{future::Future, net::IpAddr, pin::Pin, time::Instant};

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
    context_limit: crate::ContextLimitPolicy,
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

    #[allow(clippy::too_many_arguments)]
    pub fn new_with_network(
        api_key: String,
        api_base: &str,
        model: &str,
        max_attempts: u32,
        network: NetworkSettings,
        bind_address: Option<IpAddr>,
        context_limit: crate::ContextLimitPolicy,
    ) -> Result<Self> {
        let pool = network.pool(bind_address, super::DEFAULT_REQUEST_TIMEOUT)?;
        Ok(Self::new_with_pool(
            api_key,
            api_base,
            model,
            max_attempts,
            network,
            bind_address,
            pool,
            context_limit,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_with_pool(
        api_key: String,
        api_base: &str,
        model: &str,
        max_attempts: u32,
        network: NetworkSettings,
        bind_address: Option<IpAddr>,
        pool: super::HttpPool,
        context_limit: crate::ContextLimitPolicy,
    ) -> Self {
        Self {
            thinking_enabled: false,
            http: pool.0,
            network,
            bind_address,
            api_key: SecretString::from(api_key),
            api_base: api_base.trim_end_matches('/').to_owned(),
            model: model.trim_start_matches("models/").to_owned(),
            max_attempts: max_attempts.max(1),
            context_limit,
        }
    }

    fn model_resource(&self) -> String {
        format!("models/{}", self.model)
    }

    async fn complete_with_delivery(
        &self,
        r: &crate::types::Invocation<crate::types::OptionsChecked>,
        delivery: &crate::Delivery<'_>,
        input: &crate::types::CallInput,
    ) -> Result<NativeOutput<Value>> {
        let r = r.request();
        if r.options.reasoning_effort.is_some() {
            return Err(crate::types::CallOptions::unsupported(
                "gemini",
                "reasoning_effort",
            ));
        }
        if r.options.cache_key.is_some() {
            return Err(crate::types::CallOptions::unsupported(
                "gemini",
                "cache_key",
            ));
        }
        let system_instruction = r.instructions.as_str();
        let thinking_enabled = r.options.thinking_enabled.unwrap_or(self.thinking_enabled);
        let mut schema = r.schema.clone();
        normalize_schema_for_provider(&mut schema);
        let user = ModelContent::user_text(input.text());
        let mut contents: Vec<_> = match delivery {
            crate::Delivery::Inline { messages } => messages.to_vec(),
            crate::Delivery::Cached { tail, .. } => tail.to_vec(),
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
            crate::Delivery::Cached { name, .. } => body["cachedContent"] = json!(name),
            crate::Delivery::Inline { .. } => {
                body["systemInstruction"] = json!({"parts": [{"text": system_instruction}]});
            }
        }
        let url = format!("{}/models/{}:generateContent", self.api_base, self.model);
        let started_at = Instant::now();
        let (response, request_attempts, retry_wait_ms): (GeminiGenerateResponse, _, _) = self
            .request_json(&r.name, reqwest::Method::POST, &url, &body)
            .await?;
        let physical_input_tokens = response
            .usage_metadata
            .as_ref()
            .and_then(|u| u.prompt_token_count);
        let usage: Usage = response.usage_metadata.unwrap_or_default().into();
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
                cli_version: None,
                instructions_bytes: Some(system_instruction.len() as u64),
                session_reused: Some(matches!(delivery, crate::Delivery::Cached { .. })),
                cache_strategy: Some(crate::CacheStrategyKind::ExplicitCrossSession),
                prefix_cache_key: None,
                compacted: None,
                physical_input_tokens,
                context_window: Some(self.context_limit.context_window()),
                context_warning: None,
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
        let (value, stats) = retry_with_backoff(self.max_attempts, stage, "gemini", || async {
            let response = self
                .http
                .request(method.clone(), url)
                .header("x-goog-api-key", self.api_key.expose_secret())
                .json(body)
                .send()
                .await?;
            decode_api_response(response, "gemini", &self.model, self.context_limit).await
        })
        .await?;
        Ok((value, stats.request_attempts, stats.retry_wait_ms))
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
    prompt_token_count: Option<u64>,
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
            input_tokens: value.prompt_token_count.unwrap_or(0),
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
        Some(crate::types::configuration_fingerprint(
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

impl crate::ImmutablePrefixCacheTransport for GeminiClient {
    fn create_cache<'a>(
        &'a self,
        instructions: &'a str,
        contents: &'a [&'a ModelContent],
        display_name: &'a str,
        ttl_seconds: u64,
    ) -> crate::BackendFuture<'a, CacheOutput> {
        Box::pin(GeminiClient::create_cache(
            self,
            instructions,
            contents,
            display_name,
            ttl_seconds,
        ))
    }

    fn renew_cache<'a>(
        &'a self,
        name: &'a str,
        ttl_seconds: u64,
    ) -> crate::BackendFuture<'a, CacheOutput> {
        Box::pin(GeminiClient::renew_cache(self, name, ttl_seconds))
    }

    fn count_tokens<'a>(&'a self, contents: &'a [&'a ModelContent]) -> crate::BackendFuture<'a, u64> {
        Box::pin(GeminiClient::count_tokens(self, contents))
    }

    fn generate_with_delivery<'a>(
        &'a self,
        request: &'a crate::types::Invocation<crate::types::OptionsChecked>,
        context: &'a crate::LogicalContext,
        delivery: &'a crate::Delivery<'a>,
    ) -> crate::BackendFuture<'a, crate::BackendResponse> {
        Box::pin(async move {
            let out = self
                .complete_with_delivery(request, delivery, &context.input)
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

impl crate::Backend for GeminiClient {
    fn cache_strategy(&self) -> crate::CacheStrategy<'_> {
        crate::CacheStrategy::ExplicitCrossSession(crate::ExplicitCacheTransport::ImmutableHandle(
            self,
        ))
    }

    fn cache_idle_ttl(&self) -> Option<std::time::Duration> {
        None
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

    fn policy(&self) -> crate::SessionPolicy {
        crate::SessionPolicy::new(self.context_limit)
    }
}

#[cfg(test)]
mod tests {
    use super::{GeminiUsage, gemini_thinking_config, parse_gemini_content};
    use crate::types::ModelContent;
    use nekos_contracts::Usage;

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
