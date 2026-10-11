//! Business role adapters. Provider transports never select a role's schema or context.
use crate::llm::{ExplicitCache, ModelContent};
use crate::{
    Result,
    llm::{
        CallInput, CallOptions, ConversationContinuation, InputPart, ModelOutput, StructuredRequest,
    },
    model_client::{GeminiClient, OpenAiClient, OpenRouterClient},
    runtime_types::{
        AuditResult, TurnDraft, VerificationResult, WriterResult, WriterResultWithOptions,
    },
};
use schemars::{JsonSchema, schema_for};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{future::Future, net::IpAddr};

pub type WriterOutput<T> = ModelOutput<T, Option<ModelContent>>;
pub type CorrectorOutput<T> = ModelOutput<T, Option<ConversationContinuation>>;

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

pub trait WriterClient: Send + Sync {
    fn model_name(&self) -> &str;
    fn backend_name(&self) -> &'static str {
        "gemini"
    }
    fn explicit_cache(&self) -> Option<&dyn ExplicitCache> {
        None
    }
    fn write(
        &self,
        instructions: &str,
        history: &[ModelContent],
        input: &str,
        cache_name: Option<&str>,
        options_enabled: bool,
        thinking_enabled: bool,
    ) -> impl Future<Output = Result<WriterOutput<TurnDraft>>> + Send;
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
    fn audit_scoped(
        &self,
        scope: CorrectorScope,
        cache_prefix: &str,
        anchored_history: &str,
        shared_input: &str,
        input: &str,
        cache_key: &str,
    ) -> impl Future<Output = Result<CorrectorOutput<AuditResult>>> + Send;
    fn verify_scoped(
        &self,
        scope: CorrectorScope,
        cache_prefix: &str,
        anchored_history: &str,
        shared_input: &str,
        input: &str,
        cache_key: &str,
    ) -> impl Future<Output = Result<CorrectorOutput<VerificationResult>>> + Send;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct CorrectorAuditWireResult {
    outcome: CorrectorOutcome,
    content: String,
    #[schemars(required)]
    elapsed_minutes: Option<u32>,
    #[serde(default)]
    voice_style: Option<crate::voice_monitor::Assessment>,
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

pub struct GeminiWriterClient {
    transport: GeminiClient,
}
impl GeminiWriterClient {
    pub fn new_with_network(
        key: String,
        base: &str,
        model: &str,
        attempts: u32,
        proxy: Option<&str>,
        bind: Option<IpAddr>,
    ) -> Result<Self> {
        Ok(Self {
            transport: GeminiClient::new_with_network(key, base, model, attempts, proxy, bind)?,
        })
    }
    async fn generate<T: DeserializeOwned + JsonSchema>(
        &self,
        instructions: &str,
        history: &[ModelContent],
        input: &str,
        cache: Option<&str>,
        thinking: bool,
    ) -> Result<WriterOutput<T>> {
        let request = StructuredRequest {
            name: "writer".into(),
            instructions: instructions.into(),
            developer_instructions: String::new(),
            input: input.into(),
            schema: serde_json::to_value(schema_for!(T))?,
            options: CallOptions {
                thinking_enabled: Some(thinking),
                ..CallOptions::default()
            },
        };
        let output = self
            .transport
            .complete_with_history(&request, history, cache)
            .await?;
        let context = output.context.clone();
        Ok(request
            .decode(output.into_completion())?
            .with_context(context))
    }
}
pub struct OpenRouterWriterClient {
    transport: OpenRouterClient,
}
impl OpenRouterWriterClient {
    pub fn new(
        key: String,
        base: &str,
        model: String,
        provider: String,
        effort: String,
        attempts: u32,
    ) -> Result<Self> {
        Ok(Self {
            transport: OpenRouterClient::new(key, base, model, provider, effort, attempts)?,
        })
    }
    async fn generate<T: DeserializeOwned + JsonSchema>(
        &self,
        instructions: &str,
        history: &[ModelContent],
        input: &str,
        thinking: bool,
        name: &str,
    ) -> Result<WriterOutput<T>> {
        let request = StructuredRequest {
            name: name.into(),
            instructions: instructions.into(),
            developer_instructions: String::new(),
            input: input.into(),
            schema: serde_json::to_value(schema_for!(T))?,
            options: CallOptions {
                thinking_enabled: Some(thinking),
                max_output_tokens: Some(16_384),
                ..Default::default()
            },
        };
        let output = self
            .transport
            .complete_with_history(&request, history)
            .await?;
        let context = output.context.clone();
        Ok(request
            .decode(output.into_completion())?
            .with_context(context))
    }
}
pub struct OpenAiCorrectorClient {
    transport: OpenAiClient,
}
impl OpenAiCorrectorClient {
    pub fn new(
        key: String,
        base: &str,
        model: String,
        attempts: u32,
        effort: String,
    ) -> Result<Self> {
        Ok(Self {
            transport: OpenAiClient::new(key, base, model, attempts, effort)?,
        })
    }
    pub fn with_openrouter_provider(mut self, provider: String) -> Result<Self> {
        self.transport = self.transport.with_openrouter_provider(provider)?;
        Ok(self)
    }
    #[allow(clippy::too_many_arguments)]
    async fn structured<T: DeserializeOwned + JsonSchema>(
        &self,
        instructions: &str,
        developer: &str,
        prefix: &str,
        history: &str,
        shared: &str,
        input: &str,
        cache_key: &str,
        name: &str,
    ) -> Result<CorrectorOutput<T>> {
        let mut schema = serde_json::to_value(schema_for!(T))?;
        crate::wire_schema::specialize_audit(&mut schema, name);
        let request = StructuredRequest {
            name: name.into(),
            instructions: instructions.into(),
            developer_instructions: developer.into(),
            input: CallInput::Parts(vec![
                InputPart::cached(prefix),
                InputPart::cached(history),
                InputPart::cached(shared),
                InputPart::text(input),
            ]),
            schema,
            options: CallOptions {
                cache_key: (self.transport.backend_name() == "openai").then(|| cache_key.into()),
                ..Default::default()
            },
        };
        Ok(request
            .decode(self.transport.complete_request(&request).await?)?
            .with_context(None))
    }
}
impl WriterClient for GeminiWriterClient {
    fn model_name(&self) -> &str {
        self.transport.model_name()
    }

    fn explicit_cache(&self) -> Option<&dyn ExplicitCache> {
        Some(&self.transport)
    }

    async fn write(
        &self,
        system_instruction: &str,
        history: &[ModelContent],
        input: &str,
        cache_name: Option<&str>,
        options_enabled: bool,
        thinking_enabled: bool,
    ) -> Result<WriterOutput<TurnDraft>> {
        tracing::debug!(
            stage = "writer",
            model = self.transport.model_name(),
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
                )
                .await?;
            Ok(ModelOutput {
                value: output.value.into(),
                usage: output.usage,
                metrics: output.metrics,
                context: output.context,
            })
        } else {
            let output = self
                .generate::<WriterResult>(
                    system_instruction,
                    history,
                    input,
                    cache_name,
                    thinking_enabled,
                )
                .await?;
            Ok(ModelOutput {
                value: output.value.into(),
                usage: output.usage,
                metrics: output.metrics,
                context: output.context,
            })
        }
    }
}
impl WriterClient for OpenRouterWriterClient {
    fn model_name(&self) -> &str {
        self.transport.model_name()
    }

    fn backend_name(&self) -> &'static str {
        "openrouter"
    }

    async fn write(
        &self,
        system_instruction: &str,
        history: &[ModelContent],
        input: &str,
        _: Option<&str>,
        options_enabled: bool,
        thinking_enabled: bool,
    ) -> Result<WriterOutput<TurnDraft>> {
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
impl CorrectorClient for OpenAiCorrectorClient {
    fn model_name(&self) -> &str {
        self.transport.model_name()
    }

    fn backend_name(&self) -> &'static str {
        self.transport.backend_name()
    }

    async fn audit_scoped(
        &self,
        scope: CorrectorScope,
        cache_prefix: &str,
        anchored_history: &str,
        shared_input: &str,
        input: &str,
        key: &str,
    ) -> Result<CorrectorOutput<AuditResult>> {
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
                voice_style: output.value.voice_style,
            },
            usage: output.usage,
            metrics: output.metrics,
            context: None,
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
    ) -> Result<CorrectorOutput<VerificationResult>> {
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
            context: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::CorrectorAuditWireResult;
    use crate::model_client::normalize_strict_schema_for_provider;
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
        normalize_strict_schema_for_provider(&mut schema);

        assert_eq!(schema["additionalProperties"], false);
        assert!(
            schema["required"]
                .as_array()
                .unwrap()
                .iter()
                .any(|field| field == "elapsed_minutes")
        );
    }
}
