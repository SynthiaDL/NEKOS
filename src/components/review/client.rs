//! Business role adapters. Provider transports never select a role's schema or context.
use crate::domain::Error as DomainError;
use crate::{
    Result,
    components::review::types::{
        AuditResult, VerificationResult, WriterResult, WriterResultWithOptions,
    },
    domain::narrative::TurnDraft,
    inference::{
        backends::http::{GeminiClient, OpenAiClient, OpenRouterClient},
        types::{CallOptions, ModelContent, ModelOutput, StructuredRequest},
    },
};
use schemars::{JsonSchema, schema_for};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{future::Future, net::IpAddr};

pub type WriterOutput<T> = ModelOutput<T, Option<ModelContent>>;
pub type CorrectorOutput<T> = ModelOutput<T>;

pub trait WriterClient: Send + Sync {
    fn runtime(&self) -> Option<&crate::inference::Runtime> {
        None
    }
    fn write_context(
        &self,
        instructions: &str,
        context: &crate::inference::LogicalContext,
        options_enabled: bool,
        thinking_enabled: bool,
    ) -> impl Future<Output = Result<WriterOutput<TurnDraft>>> + Send;

    fn model_name(&self) -> &str;
    fn backend_name(&self) -> &'static str {
        "gemini"
    }
}

/// Business task, independent of tracing lanes and provider selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditTask {
    General,
    Continuity,
    Character,
}
pub trait CorrectorClient: Send + Sync {
    fn runtime(&self) -> Option<&crate::inference::Runtime> {
        None
    }
    fn recognize_voice(
        &self,
        _instructions: &str,
        _question: &str,
        _context: &crate::inference::LogicalContext,
    ) -> impl Future<Output = Result<CorrectorOutput<crate::domain::voice_monitor::Assessment>>> + Send
    {
        std::future::ready(Err(DomainError::InvalidModelOutput(
            "client does not implement voice recognition".into(),
        )
        .into()))
    }
    fn recognize_balance(
        &self,
        _instructions: &str,
        _question: &str,
        _context: &crate::inference::LogicalContext,
    ) -> impl Future<Output = Result<CorrectorOutput<crate::domain::balance::Recognition>>> + Send
    {
        std::future::ready(Err(DomainError::InvalidModelOutput(
            "client does not implement balance recognition".into(),
        )
        .into()))
    }
    fn audit_task(
        &self,
        task: AuditTask,
        instructions: &str,
        question: &str,
        context: &crate::inference::LogicalContext,
    ) -> impl Future<Output = Result<CorrectorOutput<AuditResult>>> + Send;
    fn verify_context(
        &self,
        instructions: &str,
        question: &str,
        context: &crate::inference::LogicalContext,
    ) -> impl Future<Output = Result<CorrectorOutput<VerificationResult>>> + Send;
    fn model_name(&self) -> &str;
    fn backend_name(&self) -> &'static str {
        "openai"
    }
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct CorrectorAuditWireResult {
    #[serde(default)]
    proposal_rejections: Vec<crate::domain::proposal_feedback::ProposalRejection>,
    outcome: CorrectorOutcome,
    content: String,
    #[schemars(required)]
    elapsed_minutes: Option<u32>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct CorrectorVerificationWireResult {
    #[serde(default)]
    proposal_rejections: Vec<crate::domain::proposal_feedback::ProposalRejection>,
    outcome: CorrectorOutcome,
    content: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum CorrectorOutcome {
    Pass,
    Revise,
}

use crate::{
    inference::{Backend, LogicalContext, Runtime},
    storage::Storage,
};
use std::sync::Arc;
struct ComponentClient {
    runtime: Runtime,
    outcome_wire: bool,
    claim_ledger: bool,
    writer_max_output_tokens: Option<u32>,
    call_options: CallOptions,
}

/// Per-turn structure: the audit must commit to literal readings of explicit claims before
/// its verdict. Extra wire field; decoding still reads only the verdict and review.
const CLAIM_LEDGER_DESCRIPTION: &str = "在给出结论前先填写。逐条列出候选中与本专项相关、由旁白或动作描写确立，或被场景实际当作事实继续使用的明确陈述：数量与计数、先后顺序、位置与起点、完成或到期状态、谁提出与谁答应、谁知道什么。每条给出候选原文短句（quote）；basis 给出与它相关的依据原文：历史或已结算状态中的对应内容（附轮次），以及候选本身中与它涉及同一对象、数量、人物或时间的其他陈述，没有则写“无”；literal 按字面判断该陈述与所有这些依据的关系：consistent 表示字面一致；conflict 表示与历史或候选内其他陈述字面矛盾；no_basis 表示候选必需的前提在历史中没有依据。basis 只摘原文，不写“可理解为”“未声称”之类的解释。没有相关陈述时返回空数组。";
impl ComponentClient {
    fn new(backend: Arc<dyn Backend>, store: Option<Storage>, outcome_wire: bool) -> Self {
        Self {
            runtime: Runtime::new(backend, store),
            outcome_wire,
            claim_ledger: false,
            writer_max_output_tokens: None,
            call_options: CallOptions::default(),
        }
    }
    async fn writer(
        &self,
        instructions: &str,
        context: &LogicalContext,
        options: bool,
        thinking: bool,
    ) -> Result<WriterOutput<TurnDraft>> {
        let task = StructuredRequest {
            logical_context: None,
            name: "writer_result".into(),
            instructions: instructions.into(),
            developer_instructions: String::new(),
            input: context.input.clone(),
            schema: if options {
                serde_json::to_value(schema_for!(WriterResultWithOptions))?
            } else {
                serde_json::to_value(schema_for!(WriterResult))?
            },
            options: CallOptions {
                thinking_enabled: self.call_options.thinking_enabled.or(Some(thinking)),
                max_output_tokens: self
                    .call_options
                    .max_output_tokens
                    .or(self.writer_max_output_tokens),
                ..Default::default()
            },
        };
        let out = self.runtime.execute(&task, context).await?;
        let response = out.response.clone();
        let decoded = task.decode::<Value>(out.output)?;
        let value = decoded.value;
        let draft: TurnDraft = if options {
            serde_json::from_value::<WriterResultWithOptions>(value)?.into()
        } else {
            serde_json::from_value::<WriterResult>(value)?.into()
        };
        // Preserve actual usage and native message parts (including same-attempt signatures).
        // The schema was checked before interpreting the business result.
        Ok(ModelOutput {
            value: draft,
            usage: decoded.usage,
            metrics: decoded.metrics,
            context: response,
        })
    }
    async fn audit(
        &self,
        task_kind: AuditTask,
        instructions: &str,
        question: &str,
        c: &LogicalContext,
    ) -> Result<CorrectorOutput<AuditResult>> {
        let lane = c
            .authority
            .as_ref()
            .map_or("audit:generic", |a| a.lane.as_str());
        let mut schema = if self.outcome_wire {
            serde_json::to_value(schema_for!(CorrectorAuditWireResult))?
        } else {
            serde_json::to_value(schema_for!(crate::components::review::wire::AuditWire))?
        };
        crate::components::review::wire::specialize_audit_task(&mut schema, task_kind);
        if self.claim_ledger {
            schema["properties"]["claims"] = serde_json::json!({
                "type": "array",
                "description": CLAIM_LEDGER_DESCRIPTION,
                "items": {"type": "object", "properties": {
                    "quote": {"type": "string"},
                    "basis": {"type": "string"},
                    "literal": {"type": "string", "enum": ["consistent", "conflict", "no_basis"]}
                }, "required": ["quote", "basis", "literal"]}
            });
            if let Some(required) = schema["required"].as_array_mut() {
                required.insert(0, "claims".into());
            }
        }
        let task = StructuredRequest {
            logical_context: None,
            name: lane.into(),
            instructions: instructions.into(),
            developer_instructions: question.into(),
            input: c.input.clone(),
            schema,
            options: self.call_options.clone(),
        };
        let out = self.runtime.execute(&task, c).await?;
        let out = task.decode::<Value>(out.output)?;
        if self.claim_ledger {
            tracing::info!(lane, claims = %out.value["claims"], "audit claim ledger");
        }
        let value = if self.outcome_wire {
            let w: CorrectorAuditWireResult = serde_json::from_value(out.value.clone())?;
            AuditResult {
                proposal_rejections: w.proposal_rejections,
                requires_revision: w.outcome == CorrectorOutcome::Revise,
                review: w.content,
                elapsed_minutes: w.elapsed_minutes,
            }
        } else {
            serde_json::from_value::<crate::components::review::wire::AuditWire>(out.value.clone())?
                .into()
        };
        Ok(out.map(|_| value))
    }
    async fn recognize_voice(
        &self,
        instructions: &str,
        question: &str,
        context: &LogicalContext,
    ) -> Result<CorrectorOutput<crate::domain::voice_monitor::Assessment>> {
        #[derive(Serialize, Deserialize, JsonSchema)]
        struct VoiceWire {
            voice_style: crate::domain::voice_monitor::Assessment,
        }
        let task = StructuredRequest {
            logical_context: None,
            name: "voice_recognition".into(),
            instructions: instructions.into(),
            developer_instructions: question.into(),
            input: context.input.clone(),
            schema: serde_json::to_value(schema_for!(VoiceWire))?,
            options: self.call_options.clone(),
        };
        let output = self.runtime.execute(&task, context).await?;
        Ok(task
            .decode::<VoiceWire>(output.output)?
            .map(|v| v.voice_style))
    }
    async fn recognize_balance(
        &self,
        instructions: &str,
        question: &str,
        context: &LogicalContext,
    ) -> Result<CorrectorOutput<crate::domain::balance::Recognition>> {
        #[derive(Serialize, Deserialize, JsonSchema)]
        struct RecognitionWire {
            balance: crate::domain::balance::Recognition,
        }
        let question = format!(
            "{question}\nException: Runtime speech recognition data lists its own speech blocks, including ones outside the canonical turn ids above. Label every supplied item only for balance; do not use them to expand any other check."
        );
        let task = StructuredRequest {
            logical_context: None,
            name: context
                .authority
                .as_ref()
                .map_or("balance_recognition", |a| &a.lane)
                .into(),
            instructions: instructions.into(),
            developer_instructions: question,
            input: context.input.clone(),
            schema: serde_json::to_value(schema_for!(RecognitionWire))?,
            options: self.call_options.clone(),
        };
        let output = self.runtime.execute(&task, context).await?;
        Ok(task
            .decode::<RecognitionWire>(output.output)?
            .map(|v| v.balance))
    }
    async fn verify(
        &self,
        instructions: &str,
        question: &str,
        c: &LogicalContext,
    ) -> Result<CorrectorOutput<VerificationResult>> {
        let schema = if self.outcome_wire {
            serde_json::to_value(schema_for!(CorrectorVerificationWireResult))?
        } else {
            serde_json::to_value(schema_for!(
                crate::components::review::wire::VerificationWire
            ))?
        };
        let task = StructuredRequest {
            logical_context: None,
            name: "verification".into(),
            instructions: instructions.into(),
            developer_instructions: question.into(),
            input: c.input.clone(),
            schema,
            options: self.call_options.clone(),
        };
        let out = self.runtime.execute(&task, c).await?;
        let out = task.decode::<Value>(out.output)?;
        let value = if self.outcome_wire {
            let w: CorrectorVerificationWireResult = serde_json::from_value(out.value.clone())?;
            VerificationResult {
                proposal_rejections: w.proposal_rejections,
                passed: w.outcome == CorrectorOutcome::Pass,
                review: w.content,
            }
        } else {
            serde_json::from_value::<crate::components::review::wire::VerificationWire>(
                out.value.clone(),
            )?
            .into()
        };
        Ok(out.map(|_| value))
    }
}
/// Business wire choice, independent of which provider executes the request.
#[derive(Debug, Clone, Copy)]
pub enum AuditFormat {
    Review,
    Outcome,
}
/// One role adapter can use any configured inference implementation.
pub struct RoleClient {
    core: ComponentClient,
}
impl RoleClient {
    pub fn new(client: crate::inference::InferenceClient, format: AuditFormat) -> Self {
        Self {
            core: ComponentClient {
                runtime: client.into_runtime(),
                outcome_wire: matches!(format, AuditFormat::Outcome),
                claim_ledger: false,
                writer_max_output_tokens: None,
                call_options: CallOptions::default(),
            },
        }
    }
    #[must_use]
    pub fn with_call_options(mut self, options: CallOptions) -> Self {
        self.core.call_options = options;
        self
    }
    #[must_use]
    pub fn with_writer_max_output_tokens(mut self, limit: u32) -> Self {
        self.core.writer_max_output_tokens = Some(limit);
        self
    }
}

pub struct GeminiWriterClient {
    core: ComponentClient,
}
pub struct OpenRouterWriterClient {
    core: ComponentClient,
}
pub struct OpenAiCorrectorClient {
    core: ComponentClient,
    transport: OpenAiClient,
}
pub struct CodexAppServerClient {
    core: ComponentClient,
}
pub struct ClaudeCodeClient {
    core: ComponentClient,
}
pub struct AntigravityClient {
    core: ComponentClient,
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
            core: ComponentClient::new(
                Arc::new(GeminiClient::new_with_network(
                    key, base, model, attempts, proxy, bind,
                )?),
                None,
                false,
            ),
        })
    }
    pub fn with_storage(mut self, storage: Storage) -> Self {
        self.core.runtime = self.core.runtime.attach_store(storage);
        self
    }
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
        let mut client = Self {
            core: ComponentClient::new(
                Arc::new(OpenRouterClient::new(
                    key, base, model, provider, effort, attempts,
                )?),
                None,
                false,
            ),
        };
        client.core.writer_max_output_tokens = Some(16_384);
        Ok(client)
    }
}
impl OpenAiCorrectorClient {
    pub fn new(
        key: String,
        base: &str,
        model: String,
        attempts: u32,
        effort: String,
    ) -> Result<Self> {
        let transport = OpenAiClient::new(key, base, model, attempts, effort)?;
        Ok(Self {
            core: ComponentClient::new(Arc::new(transport.clone()), None, true),
            transport,
        })
    }
    pub fn with_openrouter_provider(mut self, provider: String) -> Result<Self> {
        self.transport = self.transport.with_openrouter_provider(provider)?;
        self.core = ComponentClient::new(Arc::new(self.transport.clone()), None, true);
        Ok(self)
    }
    /// DeepSeek reads the generic `content` field as narrative; use the shared
    /// `requires_revision`/`review` wire that the Corrector prompts name.
    pub fn with_deepseek(mut self) -> Result<Self> {
        self.transport = self.transport.with_deepseek()?;
        self.core = ComponentClient::new(Arc::new(self.transport.clone()), None, false);
        Ok(self)
    }
    /// Opt-in claim ledger before the audit verdict (experimental; see CLAIM_LEDGER_DESCRIPTION).
    pub fn with_claim_ledger(mut self) -> Self {
        self.core.claim_ledger = true;
        self
    }
}
impl CodexAppServerClient {
    pub fn with_cache_read_ratio(mut self, ratio: f64) -> Result<Self> {
        let mut p = self.core.runtime.policy().clone();
        p.cache_read_ratio = Some(ratio);
        self.core.runtime = self.core.runtime.with_policy(p)?;
        Ok(self)
    }
    pub fn new(storage: Storage, binary: String, model: String, effort: String) -> Result<Self> {
        Ok(Self {
            core: ComponentClient::new(
                Arc::new(
                    crate::inference::backends::codex_app_server::CodexTransport::new(
                        binary, model, effort,
                    )?,
                ),
                Some(storage),
                false,
            ),
        })
    }
}
impl ClaudeCodeClient {
    pub fn new(
        storage: Storage,
        binary: String,
        model: String,
        effort: String,
        limit: u64,
    ) -> Result<Self> {
        Ok(Self {
            core: ComponentClient::new(
                Arc::new(
                    crate::inference::backends::claude_code::ClaudeTransport::new(
                        binary, model, effort, limit,
                    )?,
                ),
                Some(storage),
                false,
            ),
        })
    }
}
impl AntigravityClient {
    pub fn new(storage: Storage, binary: String, model: String, effort: String) -> Result<Self> {
        Ok(Self {
            core: ComponentClient::new(
                Arc::new(
                    crate::inference::backends::antigravity::AntigravityTransport::new(
                        binary, model, effort,
                    )?,
                ),
                Some(storage),
                false,
            ),
        })
    }
}
macro_rules! writer_adapter {
    ($t:ty) => {
        impl WriterClient for $t {
            fn model_name(&self) -> &str {
                self.core.runtime.backend().model()
            }
            fn backend_name(&self) -> &'static str {
                self.core.runtime.backend().name()
            }
            fn runtime(&self) -> Option<&Runtime> {
                Some(&self.core.runtime)
            }
            async fn write_context(
                &self,
                i: &str,
                c: &LogicalContext,
                o: bool,
                t: bool,
            ) -> Result<WriterOutput<TurnDraft>> {
                self.core.writer(i, c, o, t).await
            }
        }
    };
}
macro_rules! corrector_adapter {
    ($t:ty) => {
        impl CorrectorClient for $t {
            fn model_name(&self) -> &str {
                self.core.runtime.backend().model()
            }
            fn backend_name(&self) -> &'static str {
                self.core.runtime.backend().name()
            }
            fn runtime(&self) -> Option<&Runtime> {
                Some(&self.core.runtime)
            }
            async fn recognize_voice(
                &self,
                i: &str,
                q: &str,
                c: &LogicalContext,
            ) -> Result<CorrectorOutput<crate::domain::voice_monitor::Assessment>> {
                self.core.recognize_voice(i, q, c).await
            }
            async fn recognize_balance(
                &self,
                i: &str,
                q: &str,
                c: &LogicalContext,
            ) -> Result<CorrectorOutput<crate::domain::balance::Recognition>> {
                self.core.recognize_balance(i, q, c).await
            }
            async fn audit_task(
                &self,
                task: AuditTask,
                i: &str,
                q: &str,
                c: &LogicalContext,
            ) -> Result<CorrectorOutput<AuditResult>> {
                self.core.audit(task, i, q, c).await
            }
            async fn verify_context(
                &self,
                i: &str,
                q: &str,
                c: &LogicalContext,
            ) -> Result<CorrectorOutput<VerificationResult>> {
                self.core.verify(i, q, c).await
            }
        }
    };
}
writer_adapter!(RoleClient);
corrector_adapter!(RoleClient);
writer_adapter!(GeminiWriterClient);
writer_adapter!(OpenRouterWriterClient);
writer_adapter!(ClaudeCodeClient);
writer_adapter!(AntigravityClient);
corrector_adapter!(OpenAiCorrectorClient);
corrector_adapter!(CodexAppServerClient);
corrector_adapter!(ClaudeCodeClient);
corrector_adapter!(AntigravityClient);
#[cfg(test)]
mod tests {
    use super::CorrectorAuditWireResult;
    use crate::inference::backends::http::normalize_strict_schema_for_provider;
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

#[cfg(test)]
mod task_contract_tests {
    use super::*;
    use crate::{
        contracts::Usage,
        inference::{
            Authority, Backend, BackendFuture, BackendResponse, InferenceClient, LogicalContext,
            SessionEvents,
            types::{ModelMetrics, ModelOutput},
        },
    };
    use std::sync::{Arc, Mutex};
    struct SchemaProbe {
        schemas: Arc<Mutex<Vec<Value>>>,
    }
    impl Backend for SchemaProbe {
        fn name(&self) -> &'static str {
            "schema-probe"
        }
        fn model(&self) -> &'static str {
            "probe"
        }
        fn identity(&self) -> String {
            "schema-probe".into()
        }
        fn supports_sessions(&self) -> bool {
            false
        }
        fn generate<'a>(
            &'a self,
            request: &'a StructuredRequest,
            _: &'a LogicalContext,
            _: Option<&'a str>,
            _: &'a dyn SessionEvents,
            _: Option<&'a str>,
            _: &'a [ModelContent],
        ) -> BackendFuture<'a, BackendResponse> {
            Box::pin(async move {
                self.schemas.lock().unwrap().push(request.schema.clone());
                let props = &request.schema["properties"];
                let mut value = if props.get("requires_revision").is_some() {
                    serde_json::json!({"requires_revision":false,"review":"ok"})
                } else if props.get("voice_style").is_some() {
                    serde_json::json!({"voice_style":{"history":[],"candidate":{"technical":false,"evidence":""}}})
                } else {
                    serde_json::json!({"balance":{"items":[]}})
                };
                if props.get("elapsed_minutes").is_some() {
                    value["elapsed_minutes"] = 3.into();
                }
                Ok(BackendResponse {
                    output: ModelOutput {
                        value,
                        usage: Usage::ZERO,
                        metrics: ModelMetrics::default(),
                        context: (),
                    },
                    response: None,
                    handle: None,
                    physical_input_tokens: None,
                })
            })
        }
    }
    #[tokio::test]
    async fn explicit_tasks_select_schema_despite_conflicting_lane_labels() {
        let schemas = Arc::new(Mutex::new(Vec::new()));
        let client = RoleClient::new(
            InferenceClient::new(
                Arc::new(SchemaProbe {
                    schemas: schemas.clone(),
                }),
                None,
            ),
            AuditFormat::Review,
        );
        let mut context = LogicalContext::snapshot(
            "input".into(),
            Some(Authority {
                session_id: "s".into(),
                lane: "audit:balance".into(),
                context_revision: 0,
                parent_turn_id: None,
                attempt_id: None,
                request_id: "r".into(),
                committed_turn_ids: vec![],
            }),
        );
        let continuity = client
            .audit_task(AuditTask::Continuity, "instructions", "question", &context)
            .await
            .unwrap();
        assert_eq!(continuity.value.elapsed_minutes, Some(3));
        context.authority.as_mut().unwrap().lane = "audit:continuity_reality".into();
        client
            .audit_task(AuditTask::Character, "instructions", "question", &context)
            .await
            .unwrap();
        let labels = client
            .recognize_balance("instructions", "question", &context)
            .await
            .unwrap();
        assert!(labels.value.items.is_empty());
        let voice = client
            .recognize_voice("instructions", "question", &context)
            .await
            .unwrap();
        assert!(voice.value.history.is_empty());
        let schemas = schemas.lock().unwrap();
        let continuity = &schemas[0]["properties"];
        assert!(continuity.get("elapsed_minutes").is_some());
        assert!(continuity.get("balance").is_none());
        let character = &schemas[1]["properties"];
        assert!(character.get("voice_style").is_none());
        assert!(character.get("elapsed_minutes").is_none());
        let recognition = schemas[2]["properties"].as_object().unwrap();
        assert_eq!(recognition.len(), 1);
        assert!(recognition.contains_key("balance"));
        let voice = schemas[3]["properties"].as_object().unwrap();
        assert_eq!(voice.len(), 1);
        assert!(voice.contains_key("voice_style"));
    }
}
