use std::{future::Future, time::Duration};

use reqwest::header::RETRY_AFTER;
use schemars::{JsonSchema, schema_for};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{
    Error, Result,
    prompt_config::PromptConfig,
    runtime_types::{RendererResult, SimulatorResult, Usage},
};

#[derive(Debug, Clone)]
pub struct ModelOutput<T> {
    pub value: T,
    pub usage: Usage,
}

pub trait ModelClient: Send + Sync {
    fn simulate(
        &self,
        input: &str,
        prompt_cache_key: &str,
    ) -> impl Future<Output = Result<ModelOutput<SimulatorResult>>> + Send;
    fn render(
        &self,
        input: &str,
        prompt_cache_key: &str,
    ) -> impl Future<Output = Result<ModelOutput<RendererResult>>> + Send;
}

pub struct OpenAiClient {
    http: reqwest::Client,
    api_key: SecretString,
    api_base: String,
    simulator_model: String,
    renderer_model: String,
    max_attempts: u32,
    prompts: PromptConfig,
}

impl OpenAiClient {
    pub fn new(
        api_key: String,
        api_base: &str,
        simulator_model: String,
        renderer_model: String,
        max_attempts: u32,
        prompts: PromptConfig,
    ) -> Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .user_agent(concat!(
                env!("CARGO_PKG_NAME"),
                "/",
                env!("CARGO_PKG_VERSION")
            ))
            .build()?;
        Ok(Self {
            http,
            api_key: SecretString::from(api_key),
            api_base: api_base.trim_end_matches('/').to_owned(),
            simulator_model,
            renderer_model,
            max_attempts: max_attempts.max(1),
            prompts,
        })
    }

    async fn structured<T>(
        &self,
        model: &str,
        instructions: &str,
        input: &str,
        cache_key: &str,
        name: &str,
    ) -> Result<ModelOutput<T>>
    where
        T: DeserializeOwned + Serialize + JsonSchema,
    {
        let mut schema = serde_json::to_value(schema_for!(T))?;
        normalize_structured_output_schema(&mut schema);
        let body = json!({
            "model": model,
            "instructions": instructions,
            "input": input,
            "store": false,
            "prompt_cache_key": cache_key,
            "reasoning": {
                "effort": "low"
            },
            "text": {
                "format": {
                    "type": "json_schema",
                    "name": name,
                    "strict": true,
                    "schema": schema
                }
            }
        });

        tracing::info!(stage = name, model, "requesting model");
        let mut delay = Duration::from_millis(400);
        for attempt in 1..=self.max_attempts {
            match self.send_once::<T>(&body).await {
                Ok(output) => {
                    tracing::info!(
                        stage = name,
                        model,
                        input_tokens = output.usage.input_tokens,
                        cached_input_tokens = output.usage.cached_input_tokens,
                        output_tokens = output.usage.output_tokens,
                        result = %serde_json::to_string_pretty(&output.value)?,
                        "model completed"
                    );
                    return Ok(output);
                }
                Err(error) if attempt < self.max_attempts && error.is_retryable() => {
                    let wait = error
                        .retry_after()
                        .unwrap_or(delay)
                        .min(Duration::from_secs(20));
                    tracing::warn!(attempt, wait_ms = wait.as_millis(), error = %error, "retrying model request");
                    tokio::time::sleep(wait).await;
                    delay = delay.saturating_mul(2);
                }
                Err(error) => return Err(error),
            }
        }
        unreachable!("the bounded retry loop always returns")
    }

    async fn send_once<T: DeserializeOwned + Serialize>(
        &self,
        body: &Value,
    ) -> Result<ModelOutput<T>> {
        let response = self
            .http
            .post(format!("{}/responses", self.api_base))
            .bearer_auth(self.api_key.expose_secret())
            .json(body)
            .send()
            .await?;
        let status = response.status();
        let retry_after = retry_after(response.headers().get(RETRY_AFTER));
        let request_id = response
            .headers()
            .get("x-request-id")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let bytes = response.bytes().await?;
        if !status.is_success() {
            let message = serde_json::from_slice::<ApiErrorEnvelope>(&bytes)
                .ok()
                .map_or_else(
                    || String::from_utf8_lossy(&bytes).into_owned(),
                    |error| error.error.message,
                );
            tracing::warn!(?request_id, %status, "model API error");
            return Err(Error::Api {
                status: status.as_u16(),
                message,
                retry_after,
            });
        }
        let response: ResponseEnvelope = serde_json::from_slice(&bytes)?;
        tracing::debug!(?request_id, response_id = %response.id, "model response received");
        if response.status != "completed" {
            let detail = response.error.map_or_else(
                || {
                    response
                        .incomplete_details
                        .and_then(|value| {
                            value
                                .get("reason")
                                .and_then(Value::as_str)
                                .map(str::to_owned)
                        })
                        .unwrap_or(response.status)
                },
                |error| error.message,
            );
            return Err(Error::Incomplete(detail));
        }
        let mut text = None;
        for item in response.output {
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
        let text = text
            .ok_or_else(|| Error::InvalidModelOutput("response contained no output_text".into()))?;
        let value = serde_json::from_str(&text)
            .map_err(|error| Error::InvalidModelOutput(error.to_string()))?;
        let usage = response.usage.unwrap_or_default().into();
        Ok(ModelOutput { value, usage })
    }
}

fn normalize_structured_output_schema(value: &mut Value) {
    match value {
        Value::Object(object) => {
            if let Some(variants) = object.remove("oneOf") {
                object.insert("anyOf".into(), variants);
            }
            for child in object.values_mut() {
                normalize_structured_output_schema(child);
            }
        }
        Value::Array(items) => {
            for item in items {
                normalize_structured_output_schema(item);
            }
        }
        _ => {}
    }
}

impl ModelClient for OpenAiClient {
    async fn simulate(&self, input: &str, cache_key: &str) -> Result<ModelOutput<SimulatorResult>> {
        self.structured(
            &self.simulator_model,
            &self.prompts.simulator.instructions,
            input,
            cache_key,
            "simulator_result",
        )
        .await
    }

    async fn render(&self, input: &str, cache_key: &str) -> Result<ModelOutput<RendererResult>> {
        self.structured(
            &self.renderer_model,
            &self.prompts.renderer.instructions,
            input,
            cache_key,
            "renderer_result",
        )
        .await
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

#[derive(Deserialize)]
struct ApiErrorEnvelope {
    error: ApiError,
}

#[derive(Deserialize)]
struct ApiError {
    message: String,
}

#[derive(Deserialize)]
struct ResponseEnvelope {
    id: String,
    status: String,
    #[serde(default)]
    output: Vec<ResponseItem>,
    error: Option<ApiError>,
    incomplete_details: Option<Value>,
    usage: Option<ApiUsage>,
}

#[derive(Deserialize)]
struct ResponseItem {
    #[serde(default)]
    content: Vec<ResponseContent>,
}

#[derive(Deserialize)]
struct ResponseContent {
    #[serde(rename = "type")]
    kind: String,
    text: Option<String>,
    refusal: Option<String>,
}

#[derive(Default, Deserialize)]
struct ApiUsage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    input_tokens_details: ApiInputTokensDetails,
    #[serde(default)]
    output_tokens: u64,
    #[serde(default)]
    total_tokens: u64,
}

#[derive(Default, Deserialize)]
struct ApiInputTokensDetails {
    #[serde(default)]
    cached_tokens: u64,
}

impl From<ApiUsage> for Usage {
    fn from(value: ApiUsage) -> Self {
        Self {
            input_tokens: value.input_tokens,
            cached_input_tokens: value.input_tokens_details.cached_tokens,
            output_tokens: value.output_tokens,
            total_tokens: value.total_tokens,
        }
    }
}

#[allow(dead_code)]
#[derive(Serialize)]
struct _CompileTimeSerializationCheck;

#[cfg(test)]
mod tests {
    use schemars::schema_for;
    use serde_json::Value;

    use super::{ApiUsage, normalize_structured_output_schema};
    use crate::runtime_types::{RendererResult, SimulatorResult, Usage};

    #[test]
    fn invariant_usage_preserves_cached_input_tokens() {
        let api_usage: ApiUsage = serde_json::from_str(
            r#"{
                "input_tokens": 120,
                "input_tokens_details": { "cached_tokens": 80 },
                "output_tokens": 30,
                "total_tokens": 150
            }"#,
        )
        .unwrap();
        let usage = Usage::from(api_usage);
        assert_eq!(usage.cached_input_tokens, 80);
    }

    #[test]
    fn invariant_missing_cached_input_usage_defaults_to_zero() {
        let api_usage: ApiUsage =
            serde_json::from_str(r#"{"input_tokens": 10, "output_tokens": 5, "total_tokens": 15}"#)
                .unwrap();
        let usage = Usage::from(api_usage);
        assert_eq!(usage.cached_input_tokens, 0);
    }

    #[test]
    fn invariant_openai_response_schemas_do_not_contain_unsupported_one_of() {
        for mut schema in [
            serde_json::to_value(schema_for!(SimulatorResult)).unwrap(),
            serde_json::to_value(schema_for!(RendererResult)).unwrap(),
        ] {
            normalize_structured_output_schema(&mut schema);
            assert!(!contains_key(&schema, "oneOf"));
        }
    }

    fn contains_key(value: &Value, key: &str) -> bool {
        match value {
            Value::Object(object) => {
                object.contains_key(key) || object.values().any(|value| contains_key(value, key))
            }
            Value::Array(items) => items.iter().any(|value| contains_key(value, key)),
            _ => false,
        }
    }
}
