//! Business role adapters. Provider transports never select a role's schema or context.
use crate::{
    Result,
    components::review::types::{
        AuditResult, VerificationResult, WriterResult, WriterResultWithOptions,
    },
    domain::narrative::TurnDraft,
    inference::types::{CallOptions, ModelContent, ModelOutput, StructuredRequest},
};
use schemars::{JsonSchema, schema_for};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::future::Future;

pub type WriterOutput<T> = ModelOutput<T, Option<ModelContent>>;
pub type CorrectorOutput<T> = ModelOutput<T>;

/// Explicit independent choices for a Writer call.
#[derive(Debug, Clone, Copy)]
pub struct WriterOptions {
    pub suggested_options_enabled: bool,
    pub thinking_enabled: bool,
}

pub trait WriterClient: Send + Sync {
    fn runtime(&self) -> Option<&crate::inference::Runtime> {
        None
    }
    fn write_context(
        &self,
        instructions: &str,
        context: &crate::inference::LogicalContext,
        options: WriterOptions,
    ) -> impl Future<Output = Result<WriterOutput<TurnDraft>>> + Send;

    fn model_name(&self) -> &str;
    fn backend_name(&self) -> &'static str {
        "gemini"
    }
}

/// Business task, independent of tracing lanes and provider selection.
#[derive(strum::VariantArray, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

use crate::inference::{LogicalContext, Runtime};
struct ModelExecutor {
    runtime: Runtime,
    call_options: CallOptions,
}

/// Per-turn structure: the audit must commit to literal readings of explicit claims before
/// its verdict. Extra wire field; decoding still reads only the verdict and review.
const CLAIM_LEDGER_DESCRIPTION: &str = "在给出结论前先填写。逐条列出候选中与本专项相关、由旁白或动作描写确立，或被场景实际当作事实继续使用的明确陈述：数量与计数、先后顺序、位置与起点、完成或到期状态、谁提出与谁答应、谁知道什么。每条给出候选原文短句（quote）；basis 给出与它相关的依据原文：历史或已结算状态中的对应内容（附轮次），以及候选本身中与它涉及同一对象、数量、人物或时间的其他陈述，没有则写“无”；literal 按字面判断该陈述与所有这些依据的关系：consistent 表示字面一致；conflict 表示与历史或候选内其他陈述字面矛盾；no_basis 表示候选必需的前提在历史中没有依据。basis 只摘原文，不写“可理解为”“未声称”之类的解释。没有相关陈述时返回空数组。";
/// Business wire choice, independent of which provider executes the request.
#[derive(Debug, Clone, Copy)]
pub enum AuditFormat {
    Review,
    Outcome,
}
/// One role adapter can use any configured inference implementation.
pub struct ReviewAdapter {
    core: ModelExecutor,
    audit_format: AuditFormat,
    claim_ledger: bool,
}
impl ReviewAdapter {
    pub fn new(client: crate::inference::InferenceClient, audit_format: AuditFormat) -> Self {
        Self {
            core: ModelExecutor {
                runtime: client.into_runtime(),
                call_options: CallOptions::default(),
            },
            audit_format,
            claim_ledger: false,
        }
    }
    #[must_use]
    pub fn with_claim_ledger(mut self) -> Self {
        self.claim_ledger = true;
        self
    }
    #[must_use]
    pub fn with_call_options(mut self, options: CallOptions) -> Self {
        self.core.call_options = options;
        self
    }
}
pub struct WriterAdapter {
    core: ModelExecutor,
}
impl WriterAdapter {
    pub fn new(client: crate::inference::InferenceClient) -> Self {
        Self {
            core: ModelExecutor {
                runtime: client.into_runtime(),
                call_options: CallOptions::default(),
            },
        }
    }
    #[must_use]
    pub fn with_call_options(mut self, options: CallOptions) -> Self {
        self.core.call_options = options;
        self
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
                instructions: &str,
                context: &LogicalContext,
                options: WriterOptions,
            ) -> Result<WriterOutput<TurnDraft>> {
                self.writer(
                    instructions,
                    context,
                    options.suggested_options_enabled,
                    options.thinking_enabled,
                )
                .await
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
            async fn audit_task(
                &self,
                task: AuditTask,
                instructions: &str,
                question: &str,
                context: &LogicalContext,
            ) -> Result<CorrectorOutput<AuditResult>> {
                self.audit(task, instructions, question, context).await
            }
            async fn verify_context(
                &self,
                instructions: &str,
                question: &str,
                context: &LogicalContext,
            ) -> Result<CorrectorOutput<VerificationResult>> {
                self.verify(instructions, question, context).await
            }
        }
    };
}
writer_adapter!(WriterAdapter);
corrector_adapter!(ReviewAdapter);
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
            request: &'a crate::inference::types::Invocation<
                crate::inference::types::OptionsChecked,
            >,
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
        let client = ReviewAdapter::new(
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
        let balance = BalanceAdapter::new(
            crate::inference::InferenceClient::new(
                Arc::new(SchemaProbe {
                    schemas: schemas.clone(),
                }),
                None,
            ),
            CallOptions::default(),
        );
        let labels = balance
            .recognize_balance("instructions", "question", &context)
            .await
            .unwrap();
        assert!(labels.value.items.is_empty());
        let voice_client = VoiceAdapter::new(
            crate::inference::InferenceClient::new(
                Arc::new(SchemaProbe {
                    schemas: schemas.clone(),
                }),
                None,
            ),
            CallOptions::default(),
        );
        let voice = voice_client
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

pub type RecognitionFuture<'a, T> =
    std::pin::Pin<Box<dyn Future<Output = Result<CorrectorOutput<T>>> + Send + 'a>>;
pub trait VoiceClient: Send + Sync {
    fn runtime(&self) -> Option<&Runtime> {
        None
    }
    fn model_name(&self) -> &str;
    fn backend_name(&self) -> &'static str;
    fn recognize_voice<'a>(
        &'a self,
        instructions: &'a str,
        question: &'a str,
        context: &'a LogicalContext,
    ) -> RecognitionFuture<'a, crate::domain::voice_monitor::Assessment>;
}
pub trait BalanceClient: Send + Sync {
    fn runtime(&self) -> Option<&Runtime> {
        None
    }
    fn model_name(&self) -> &str;
    fn backend_name(&self) -> &'static str;
    fn recognize_balance<'a>(
        &'a self,
        instructions: &'a str,
        question: &'a str,
        context: &'a LogicalContext,
    ) -> RecognitionFuture<'a, crate::domain::balance::Recognition>;
}
pub struct VoiceAdapter {
    core: ModelExecutor,
}
pub struct BalanceAdapter {
    core: ModelExecutor,
}
impl VoiceAdapter {
    pub fn new(client: crate::inference::InferenceClient, options: CallOptions) -> Self {
        Self {
            core: ModelExecutor {
                runtime: client.into_runtime(),
                call_options: options,
            },
        }
    }
}
impl BalanceAdapter {
    pub fn new(client: crate::inference::InferenceClient, options: CallOptions) -> Self {
        Self {
            core: ModelExecutor {
                runtime: client.into_runtime(),
                call_options: options,
            },
        }
    }
}
impl VoiceClient for VoiceAdapter {
    fn runtime(&self) -> Option<&Runtime> {
        Some(&self.core.runtime)
    }
    fn model_name(&self) -> &str {
        self.core.runtime.backend().model()
    }
    fn backend_name(&self) -> &'static str {
        self.core.runtime.backend().name()
    }
    fn recognize_voice<'a>(
        &'a self,
        instructions: &'a str,
        question: &'a str,
        context: &'a LogicalContext,
    ) -> RecognitionFuture<'a, crate::domain::voice_monitor::Assessment> {
        Box::pin(self.recognize_voice_output(instructions, question, context))
    }
}
impl BalanceClient for BalanceAdapter {
    fn runtime(&self) -> Option<&Runtime> {
        Some(&self.core.runtime)
    }
    fn model_name(&self) -> &str {
        self.core.runtime.backend().model()
    }
    fn backend_name(&self) -> &'static str {
        self.core.runtime.backend().name()
    }
    fn recognize_balance<'a>(
        &'a self,
        instructions: &'a str,
        question: &'a str,
        context: &'a LogicalContext,
    ) -> RecognitionFuture<'a, crate::domain::balance::Recognition> {
        Box::pin(self.recognize_balance_output(instructions, question, context))
    }
}

impl WriterAdapter {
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
                thinking_enabled: self.core.call_options.thinking_enabled.or(Some(thinking)),
                max_output_tokens: self.core.call_options.max_output_tokens,
                ..Default::default()
            },
        };
        let out = self.core.runtime.execute(&task, context).await?;
        let response = out.response.clone();
        let decoded = task.decode::<Value, _>(out.output)?;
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
}

impl ReviewAdapter {
    async fn audit(
        &self,
        task_kind: AuditTask,
        instructions: &str,
        question: &str,
        context: &LogicalContext,
    ) -> Result<CorrectorOutput<AuditResult>> {
        let lane = context
            .authority
            .as_ref()
            .map_or("audit:generic", |a| a.lane.as_str());
        let mut schema = if matches!(self.audit_format, AuditFormat::Outcome) {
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
            input: context.input.clone(),
            schema,
            options: self.core.call_options.clone(),
        };
        let out = self.core.runtime.execute(&task, context).await?;
        let out = task.decode::<Value, _>(out.output)?;
        if self.claim_ledger {
            tracing::info!(lane, claims = %out.value["claims"], "audit claim ledger");
        }
        out.try_map(|value| {
            Ok(if matches!(self.audit_format, AuditFormat::Outcome) {
                let w: CorrectorAuditWireResult = serde_json::from_value(value)?;
                AuditResult {
                    proposal_rejections: w.proposal_rejections,
                    requires_revision: w.outcome == CorrectorOutcome::Revise,
                    review: w.content,
                    elapsed_minutes: w.elapsed_minutes,
                }
            } else {
                serde_json::from_value::<crate::components::review::wire::AuditWire>(value)?.into()
            })
        })
    }
}

impl ReviewAdapter {
    async fn verify(
        &self,
        instructions: &str,
        question: &str,
        context: &LogicalContext,
    ) -> Result<CorrectorOutput<VerificationResult>> {
        let schema = if matches!(self.audit_format, AuditFormat::Outcome) {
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
            input: context.input.clone(),
            schema,
            options: self.core.call_options.clone(),
        };
        let out = self.core.runtime.execute(&task, context).await?;
        let out = task.decode::<Value, _>(out.output)?;
        out.try_map(|value| {
            Ok(if matches!(self.audit_format, AuditFormat::Outcome) {
                let w: CorrectorVerificationWireResult = serde_json::from_value(value)?;
                VerificationResult {
                    proposal_rejections: w.proposal_rejections,
                    passed: w.outcome == CorrectorOutcome::Pass,
                    review: w.content,
                }
            } else {
                serde_json::from_value::<crate::components::review::wire::VerificationWire>(value)?
                    .into()
            })
        })
    }
}

impl VoiceAdapter {
    async fn recognize_voice_output(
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
            options: self.core.call_options.clone(),
        };
        let output = self.core.runtime.execute(&task, context).await?;
        Ok(task
            .decode::<VoiceWire, _>(output.output)?
            .map(|v| v.voice_style))
    }
}

impl BalanceAdapter {
    async fn recognize_balance_output(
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
            options: self.core.call_options.clone(),
        };
        let output = self.core.runtime.execute(&task, context).await?;
        Ok(task
            .decode::<RecognitionWire, _>(output.output)?
            .map(|v| v.balance))
    }
}
