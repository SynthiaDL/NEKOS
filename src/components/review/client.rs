//! Audit and verification adapters; provider transports remain business neutral.
use crate::{
    Result,
    components::review::types::{AuditResult, VerificationResult},
    inference::{
        LogicalContext, Runtime,
        types::{CallOptions, ModelOutput, StructuredRequest},
    },
};
use schemars::{JsonSchema, schema_for};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::future::Future;
pub type CorrectorOutput<T> = ModelOutput<T>;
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
    proposal_rejections: Vec<crate::components::planning::proposals::ProposalRejection>,
    outcome: CorrectorOutcome,
    content: String,
    #[schemars(required)]
    elapsed_minutes: Option<u32>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct CorrectorVerificationWireResult {
    #[serde(default)]
    proposal_rejections: Vec<crate::components::planning::proposals::ProposalRejection>,
    outcome: CorrectorOutcome,
    content: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum CorrectorOutcome {
    Pass,
    Revise,
}

struct ModelExecutor {
    runtime: Runtime,
    call_options: CallOptions,
}

/// Business wire choice, independent of which provider executes the request.
#[derive(Debug, Clone, Copy)]
pub enum AuditFormat {
    Review,
    Outcome,
}
impl AuditFormat {
    /// Build the business contract independently of the inference provider.
    pub fn audit_schema(self, task: AuditTask) -> Result<Value> {
        let mut schema = match self {
            Self::Outcome => serde_json::to_value(schema_for!(CorrectorAuditWireResult))?,
            Self::Review => {
                serde_json::to_value(schema_for!(crate::components::review::wire::AuditWire))?
            }
        };
        crate::components::review::wire::specialize_audit_task(&mut schema, task);
        Ok(schema)
    }
    /// Interpret an audit payload after the request's schema has been checked.
    pub fn decode_audit(self, value: Value) -> Result<AuditResult> {
        Ok(match self {
            Self::Outcome => {
                let w: CorrectorAuditWireResult = serde_json::from_value(value)?;
                AuditResult {
                    proposal_rejections: w.proposal_rejections,
                    requires_revision: w.outcome == CorrectorOutcome::Revise,
                    review: w.content,
                    elapsed_minutes: w.elapsed_minutes,
                }
            }
            Self::Review => {
                serde_json::from_value::<crate::components::review::wire::AuditWire>(value)?.into()
            }
        })
    }
}
/// One role adapter can use any configured inference implementation.
pub struct ReviewAdapter {
    core: ModelExecutor,
    audit_format: AuditFormat,
}
impl ReviewAdapter {
    pub fn new(client: crate::inference::InferenceClient, audit_format: AuditFormat) -> Self {
        Self {
            core: ModelExecutor {
                runtime: client.into_runtime(),
                call_options: CallOptions::default(),
            },
            audit_format,
        }
    }
    #[must_use]
    pub fn with_call_options(mut self, options: CallOptions) -> Self {
        self.core.call_options = options;
        self
    }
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
corrector_adapter!(ReviewAdapter);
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
        let schema = self.audit_format.audit_schema(task_kind)?;
        let task = StructuredRequest {
            logical_context: None,
            name: lane.into(),
            instructions: instructions.into(),
            developer_instructions: question.into(),
            input: context.input.clone(),
            schema,
            options: self.core.call_options.clone(),
        };
        let out = self
            .core
            .runtime
            .execute_typed::<Value>(task, context)
            .await?
            .into_completion();
        out.try_map(|value| self.audit_format.decode_audit(value))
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
        let out = self
            .core
            .runtime
            .execute_typed::<Value>(task, context)
            .await?
            .into_completion();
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
    use crate::components::{
        balance::client::{BalanceAdapter, BalanceClient},
        voice::client::{VoiceAdapter, VoiceClient},
    };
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
            _delivery: &'a crate::inference::Delivery,
        ) -> BackendFuture<'a, BackendResponse> {
            let request = request.request();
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
