//! Preparation reuse and bounded component protocol correction.
use super::tasks::PlanningRequest;
use crate::{
    Error, Result,
    llm::{ModelMetrics, ModelOutput, StructuredClient, StructuredRequest},
    runtime_types::Usage,
    storage::Storage,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutputOrigin {
    Model,
    PreparedReplay,
}
pub(crate) enum CallEvent {
    Output {
        label: String,
        origin: OutputOrigin,
        output: ModelOutput<Value>,
    },
    Validation {
        label: String,
        error: String,
    },
}
pub(crate) struct PreparedCall<'a> {
    pub(crate) client: &'a dyn StructuredClient,
    pub(crate) storage: &'a Storage,
}
#[derive(Serialize)]
struct ProtocolCorrection {
    error: String,
    rejected_output: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    instruction: Option<&'static str>,
}
fn corrected(
    request: &StructuredRequest,
    raw: &Value,
    error: &Error,
    instruction: Option<&'static str>,
) -> Result<StructuredRequest> {
    let mut payload: Value = serde_json::from_str(&request.input.text())?;
    payload["protocol_correction"] = serde_json::to_value(ProtocolCorrection {
        error: error.to_string(),
        rejected_output: raw.clone(),
        instruction,
    })?;
    let mut repair = request.clone();
    repair.input = serde_json::to_string(&payload)?.into();
    Ok(repair)
}
impl PreparedCall<'_> {
    pub(crate) async fn start(&self, task: &PlanningRequest) -> Result<ModelOutput<Value>> {
        let request = &task.request;
        if let Some(key) = request.preparation_key(self.client)?
            && let Some(value) = self
                .storage
                .prepared_step(&key, &request.input.text(), None)
                .await?
        {
            tracing::info!(component = %request.name, "planner component reused");
            return Ok(ModelOutput {
                value,
                usage: Usage::ZERO,
                metrics: ModelMetrics::default(),
                context: (),
            });
        }
        tracing::info!(component = %request.name, model = %self.client.model_name(), "planner component started");
        let started = std::time::Instant::now();
        let result = self.client.complete(request).await;
        tracing::info!(component = %request.name, elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX), succeeded = result.is_ok(), "planner component returned");
        result
    }
    pub(crate) async fn finish<T: DeserializeOwned>(
        &self,
        task: &PlanningRequest,
        mut raw: ModelOutput<Value>,
        events: &mut Vec<CallEvent>,
        validate: impl Fn(&T) -> Result<()>,
    ) -> Result<T> {
        let request = &task.request;
        let original = request.input.text();
        for round in 0..=2 {
            let decoded = request.decode::<T>(raw.clone()).and_then(|output| {
                validate(&output.value)?;
                Ok(output.value)
            });
            events.push(CallEvent::Output {
                label: if decoded.is_ok() {
                    request.name.clone()
                } else {
                    format!("{}_invalid", request.name)
                },
                origin: OutputOrigin::Model,
                output: raw.clone(),
            });
            match decoded {
                Ok(value) => {
                    if let Some(key) = request.preparation_key(self.client)? {
                        self.storage
                            .prepared_step(&key, &original, Some(&raw.value))
                            .await?;
                    }
                    return Ok(value);
                }
                Err(error) => {
                    events.push(CallEvent::Validation {
                        label: format!("{}_validation_error", request.name),
                        error: error.to_string(),
                    });
                    if round == 2 {
                        return Err(error);
                    }
                    let repair = corrected(
                        request,
                        &raw.value,
                        &error,
                        Some(
                            "Repair only this component. Nothing was committed. Preserve valid decisions.",
                        ),
                    )?;
                    raw = self.client.complete(&repair).await?;
                }
            }
        }
        unreachable!()
    }
    pub(crate) async fn creative<T: DeserializeOwned>(
        &self,
        task: &PlanningRequest,
        timeout_seconds: u64,
        events: &mut Vec<CallEvent>,
        validate: impl Fn(&T) -> Result<()>,
    ) -> Result<T> {
        let request = &task.request;
        let original = request.input.text();
        let key = request.preparation_key(self.client)?;
        if let Some(key) = &key
            && let Some(value) = self.storage.prepared_step(key, &original, None).await?
        {
            let value: T = serde_json::from_value(value)?;
            validate(&value)?;
            events.push(CallEvent::Output {
                label: format!("{}_replay", request.name),
                origin: OutputOrigin::PreparedReplay,
                output: ModelOutput {
                    value: Value::String(key.clone()),
                    usage: Usage::ZERO,
                    metrics: ModelMetrics::default(),
                    context: (),
                },
            });
            return Ok(value);
        }
        let operation = async {
            let mut repair = request.clone();
            for round in 0..=2 {
                let raw = self.client.complete(&repair).await?;
                events.push(CallEvent::Output {
                    label: request.name.clone(),
                    origin: OutputOrigin::Model,
                    output: raw.clone(),
                });
                let decoded = request.decode::<T>(raw.clone()).and_then(|out| {
                    validate(&out.value)?;
                    Ok(out)
                });
                match decoded {
                    Ok(output) => {
                        if let Some(key) = &key {
                            let value = self
                                .storage
                                .prepared_step(key, &original, Some(&raw.value))
                                .await?
                                .ok_or_else(|| {
                                    Error::InvalidModelOutput("preparation was not saved".into())
                                })?;
                            let value: T = serde_json::from_value(value)?;
                            validate(&value)?;
                            return Ok(value);
                        }
                        return Ok(output.value);
                    }
                    Err(error) if round < 2 => {
                        repair = corrected(request, &raw.value, &error, None)?;
                    }
                    Err(error) => return Err(error),
                }
            }
            unreachable!()
        };
        tokio::time::timeout(std::time::Duration::from_secs(timeout_seconds), operation)
            .await
            .map_err(|_| {
                Error::RequestTimeout(format!("{} exceeded {timeout_seconds}s", request.name))
            })?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{background_planner::PlanningTask, llm::CallOptions};
    use serde::Deserialize;
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Client {
        calls: AtomicUsize,
    }
    impl StructuredClient for Client {
        fn model_name(&self) -> &'static str {
            "model"
        }
        fn backend_name(&self) -> &'static str {
            "backend"
        }
        fn cache_identity(&self) -> Option<String> {
            Some("prepared-test".into())
        }
        fn complete<'a>(
            &'a self,
            _: &'a StructuredRequest,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<ModelOutput<Value>>> + Send + 'a>,
        > {
            self.calls.fetch_add(1, Ordering::Relaxed);
            Box::pin(std::future::ready(Ok(ModelOutput {
                value: serde_json::json!({"accepted":true}),
                usage: Usage {
                    input_tokens: 7,
                    ..Usage::ZERO
                },
                metrics: ModelMetrics::default(),
                context: (),
            })))
        }
    }
    #[derive(Deserialize)]
    struct Output {
        accepted: bool,
    }
    #[tokio::test]
    async fn replay_provenance_is_explicit_even_when_model_label_looks_like_a_replay() {
        let directory = tempfile::tempdir().unwrap();
        let storage = Storage::open(directory.path().join("db")).await.unwrap();
        let client = Client {
            calls: AtomicUsize::new(0),
        };
        let call = PreparedCall {
            client: &client,
            storage: &storage,
        };
        let task = PlanningRequest {
            task: PlanningTask::Opening,
            committed_turns: vec![],
            request: StructuredRequest {
                logical_context: None,
                name: "model_output_replay".into(),
                instructions: "instructions".into(),
                developer_instructions: String::new(),
                input: "{}".into(),
                schema: serde_json::json!({"type":"object","properties":{"accepted":{"type":"boolean"}},"required":["accepted"]}),
                options: CallOptions::default(),
            },
        };
        let mut first = vec![];
        let output: Output = call
            .creative(&task, 5, &mut first, |_: &Output| Ok(()))
            .await
            .unwrap();
        assert!(output.accepted);
        assert!(
            matches!(&first[0], CallEvent::Output { origin: OutputOrigin::Model, output, .. } if output.usage.input_tokens == 7)
        );
        let mut replay = vec![];
        let output: Output = call
            .creative(&task, 5, &mut replay, |_: &Output| Ok(()))
            .await
            .unwrap();
        assert!(output.accepted);
        assert_eq!(client.calls.load(Ordering::Relaxed), 1);
        assert!(
            matches!(&replay[0], CallEvent::Output { origin: OutputOrigin::PreparedReplay, output, .. } if output.usage == Usage::ZERO)
        );
    }
}
