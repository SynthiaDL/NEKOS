//! Preparation reuse and bounded component protocol correction.
use super::tasks::PlanningRequest;
#[cfg(test)]
use crate::components::error::Error as ComponentError;
use crate::{Error, Result};
use anyhow::Context as _;
use nekos_contracts::Usage;
use nekos_inference::types::{
    ModelMetrics, ModelOutput, SchemaChecked, SchemaValue, StructuredClient, StructuredRequest,
};
use nekos_storage::Storage;
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutputOrigin {
    Model,
    PreparedReplay,
    PrewarmReplay,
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
pub(crate) struct PlanningCallExecutor<'a, C: ?Sized> {
    pub(crate) client: &'a C,
    pub(crate) storage: &'a Storage,
    pub(crate) protocol_correction: &'a str,
}
#[derive(Serialize)]
struct ProtocolCorrection<'a> {
    error: String,
    rejected_output: &'a Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    instruction: Option<&'a str>,
}
fn corrected(
    request: &StructuredRequest,
    raw: &Value,
    error: &Error,
    instruction: Option<&str>,
) -> Result<StructuredRequest> {
    let mut payload: Value = serde_json::from_str(&request.input.text())?;
    payload["protocol_correction"] = serde_json::to_value(ProtocolCorrection {
        error: format!("{error:#}"),
        rejected_output: raw,
        instruction,
    })?;
    let mut repair = request.clone();
    let encoded = serde_json::to_string(&payload)?;
    repair.input = match request.input {
        nekos_inference::types::CallInput::Parts(_) => {
            nekos_inference::types::CallInput::Parts(vec![
                nekos_inference::types::InputPart::cached(encoded),
            ])
        }
        nekos_inference::types::CallInput::Text(_) => encoded.into(),
    };
    if let Some(ctx) = repair.logical_context.as_mut() {
        ctx.input = repair.input.clone();
    }
    Ok(repair)
}
pub(crate) struct PreparedOutput {
    pub(crate) origin: OutputOrigin,
    pub(crate) output: ModelOutput<Value>,
}
impl<C: StructuredClient + ?Sized> PlanningCallExecutor<'_, C> {
    pub(crate) async fn start(&self, task: &PlanningRequest) -> Result<PreparedOutput> {
        let request = &task.request;
        if let Some(key) = request.preparation_key(self.client)?
            && let Some(value) = self
                .storage
                .load_prepared_result(&key, &request.input.text())
                .await?
        {
            tracing::info!(component = %request.name, "planner component reused");
            return Ok(PreparedOutput {
                origin: OutputOrigin::PreparedReplay,
                output: ModelOutput {
                    value,
                    usage: Usage::ZERO,
                    metrics: ModelMetrics::default(),
                    input: None,
                    context: (),
                },
            });
        }
        tracing::info!(component = %request.name, model = %self.client.model_name(), "planner component started");
        let started = std::time::Instant::now();
        let result = self.client.complete(request.clone()).await;
        tracing::info!(
            component = %request.name,
            elapsed_ms = started.elapsed().as_millis(),
            succeeded = result.is_ok(),
            "planner component returned"
        );
        let input_text = request.input.text().into_owned();
        result
            .map(|mut output| {
                output.input = Some(input_text);
                PreparedOutput {
                    origin: OutputOrigin::Model,
                    output,
                }
            })
            .with_context(|| format!("calling planning component {}", request.name))
    }
    pub(crate) async fn finish<T>(
        &self,
        task: &PlanningRequest,
        prepared: PreparedOutput,
        events: &mut Vec<CallEvent>,
        decode: impl Fn(SchemaValue<SchemaChecked>) -> Result<T>,
    ) -> Result<T> {
        let PreparedOutput {
            mut origin,
            output: mut raw,
        } = prepared;
        let request = &task.request;
        let original = request.input.text();
        for round in 0..=2 {
            let decoded = request
                .check_output(raw.value.clone())
                .map_err(crate::Error::from)
                .and_then(&decode);
            events.push(CallEvent::Output {
                label: if decoded.is_ok() {
                    match origin {
                        OutputOrigin::Model => request.name.clone(),
                        OutputOrigin::PrewarmReplay => format!("{}_prewarm_replay", request.name),
                        OutputOrigin::PreparedReplay => format!("{}_replay", request.name),
                    }
                } else {
                    format!("{}_invalid", request.name)
                },
                origin,
                output: raw,
            });
            let recorded = match events.last().expect("output event was just recorded") {
                CallEvent::Output { output, .. } => output,
                CallEvent::Validation { .. } => unreachable!(),
            };
            match decoded {
                Ok(value) => {
                    if let Some(key) = request.preparation_key(self.client)? {
                        let winner = self
                            .storage
                            .insert_prepared_result_if_absent(&key, &original, &recorded.value)
                            .await?;
                        if winner != recorded.value {
                            let accepted = decode(request.check_output(winner.clone())?)?;
                            events.push(CallEvent::Output {
                                label: format!("{}_preparation_winner", request.name),
                                origin: OutputOrigin::PreparedReplay,
                                output: ModelOutput {
                                    value: winner,
                                    usage: Usage::ZERO,
                                    metrics: ModelMetrics::default(),
                                    input: None,
                                    context: (),
                                },
                            });
                            return Ok(accepted);
                        }
                    }
                    return Ok(value);
                }
                Err(error) => {
                    let repair = if round == 2 {
                        Ok(None)
                    } else {
                        corrected(
                            request,
                            &recorded.value,
                            &error,
                            Some(self.protocol_correction),
                        )
                        .map(Some)
                    };
                    events.push(CallEvent::Validation {
                        label: format!("{}_validation_error", request.name),
                        error: format!("{error:#}"),
                    });
                    let Some(repair) = repair? else {
                        return Err(error);
                    };
                    let repair_input = repair.input.text().into_owned();
                    raw = self.client.complete(repair).await?;
                    raw.input = Some(repair_input);
                    origin = OutputOrigin::Model;
                }
            }
        }
        unreachable!()
    }
    pub(crate) async fn execute<T>(
        &self,
        task: &PlanningRequest,
        events: &mut Vec<CallEvent>,
        decode: impl Fn(SchemaValue<SchemaChecked>) -> Result<T>,
    ) -> Result<T> {
        let raw = self.start(task).await?;
        self.finish(task, raw, events, decode).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::planning::PlanningTask;
    use nekos_inference::types::CallOptions;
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
        fn complete(
            &self,
            _: StructuredRequest,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = nekos_inference::Result<ModelOutput<Value>>>
                    + Send
                    + '_,
            >,
        > {
            self.calls.fetch_add(1, Ordering::Relaxed);
            Box::pin(std::future::ready(Ok(ModelOutput {
                value: serde_json::json!({"accepted":true}),
                usage: Usage {
                    input_tokens: 7,
                    ..Usage::ZERO
                },
                metrics: ModelMetrics::default(),
                input: None,
                context: (),
            })))
        }
    }
    #[derive(Deserialize)]
    struct Output {
        accepted: bool,
    }
    fn task() -> PlanningRequest {
        PlanningRequest::new(
            PlanningTask::Comedy,
            StructuredRequest {
                logical_context: None,
                name: "model_output_replay".into(),
                instructions: "instructions".into(),
                input: "{}".into(),
                schema: serde_json::json!({"type":"object","properties":{"accepted":{"type":"boolean"}},"required":["accepted"]}),
                options: CallOptions::default(),
            },
            vec![],
            crate::components::context::HistoryPolicy::full(),
        )
    }
    // The mapped domain value deliberately has no Deserialize implementation.
    struct Accepted;
    fn accepted(raw: SchemaValue<SchemaChecked>) -> Result<Accepted> {
        let wire: Output = raw.decode()?;
        if !wire.accepted {
            return Err(
                ComponentError::InvalidModelOutput("rejected semantic value".into()).into(),
            );
        }
        Ok(Accepted)
    }

    #[tokio::test]
    async fn successful_calls_decode_once_and_keep_the_mapped_domain_value() {
        let directory = tempfile::tempdir().unwrap();
        let storage = Storage::open(directory.path().join("db")).await.unwrap();
        let client = Client {
            calls: AtomicUsize::new(0),
        };
        let call = PlanningCallExecutor {
            client: &client,
            storage: &storage,
            protocol_correction: "Repair only this component. Nothing was committed. Preserve valid decisions.",
        };
        let mut task = task();
        let decodes = AtomicUsize::new(0);
        let decode = |raw| {
            decodes.fetch_add(1, Ordering::Relaxed);
            accepted(raw)
        };
        let raw = call.start(&task).await.unwrap();
        let _: Accepted = call.finish(&task, raw, &mut vec![], &decode).await.unwrap();
        assert_eq!(decodes.load(Ordering::Relaxed), 1);
        task.request.name = "fresh-creative".into();
        let _: Accepted = call.execute(&task, &mut vec![], &decode).await.unwrap();
        assert_eq!(decodes.load(Ordering::Relaxed), 2);
        let _: Accepted = call.execute(&task, &mut vec![], &decode).await.unwrap();
        assert_eq!(decodes.load(Ordering::Relaxed), 3);
        assert_eq!(client.calls.load(Ordering::Relaxed), 2);
    }

    #[tokio::test]
    async fn a_different_preparation_winner_is_validated_without_overwriting_it() {
        let directory = tempfile::tempdir().unwrap();
        let storage = Storage::open(directory.path().join("db")).await.unwrap();
        let client = Client {
            calls: AtomicUsize::new(0),
        };
        let call = PlanningCallExecutor {
            client: &client,
            storage: &storage,
            protocol_correction: "Repair only this component. Nothing was committed. Preserve valid decisions.",
        };
        let task = task();
        let raw = call.start(&task).await.unwrap();
        let key = task.request.preparation_key(&client).unwrap().unwrap();
        let winner = serde_json::json!({"accepted": false});
        // Another executor wins between our read/model call and our insert.
        storage
            .insert_prepared_result_if_absent(&key, "{}", &winner)
            .await
            .unwrap();
        assert!(matches!(
            call.finish(&task, raw, &mut vec![], accepted).await,
            Err(ref error) if matches!(error.downcast_ref::<ComponentError>(), Some(ComponentError::InvalidModelOutput(_)))
        ));
        assert_eq!(
            storage.load_prepared_result(&key, "{}").await.unwrap(),
            Some(winner)
        );
    }

    #[tokio::test]
    async fn replay_provenance_is_explicit_even_when_model_label_looks_like_a_replay() {
        let directory = tempfile::tempdir().unwrap();
        let storage = Storage::open(directory.path().join("db")).await.unwrap();
        let client = Client {
            calls: AtomicUsize::new(0),
        };
        let call = PlanningCallExecutor {
            client: &client,
            storage: &storage,
            protocol_correction: "Repair only this component. Nothing was committed. Preserve valid decisions.",
        };
        let task = task();
        let mut first = vec![];
        let output: Output = call
            .execute(&task, &mut first, |raw| Ok(raw.decode::<Output>()?))
            .await
            .unwrap();
        assert!(output.accepted);
        assert!(
            matches!(&first[0], CallEvent::Output { origin: OutputOrigin::Model, output, .. } if output.usage.input_tokens == 7)
        );
        let mut replay = vec![];
        let output: Output = call
            .execute(&task, &mut replay, |raw| Ok(raw.decode::<Output>()?))
            .await
            .unwrap();
        assert!(output.accepted);
        assert_eq!(client.calls.load(Ordering::Relaxed), 1);
        assert!(
            matches!(&replay[0], CallEvent::Output { origin: OutputOrigin::PreparedReplay, output, .. } if output.usage == Usage::ZERO)
        );
    }
    #[tokio::test]
    async fn two_phase_recognition_replay_keeps_its_origin_and_adds_no_usage() {
        let directory = tempfile::tempdir().unwrap();
        let storage = Storage::open(directory.path().join("db")).await.unwrap();
        let client = Client {
            calls: AtomicUsize::new(0),
        };
        let call = PlanningCallExecutor {
            client: &client,
            storage: &storage,
            protocol_correction: "Repair only this component. Nothing was committed. Preserve valid decisions.",
        };
        let task = task();
        let raw = call.start(&task).await.unwrap();
        call.finish(&task, raw, &mut vec![], accepted)
            .await
            .unwrap();
        let raw = call.start(&task).await.unwrap();
        let mut events = vec![];
        call.finish(&task, raw, &mut events, accepted)
            .await
            .unwrap();
        assert_eq!(client.calls.load(Ordering::Relaxed), 1);
        assert!(
            matches!(&events[0], CallEvent::Output { origin: OutputOrigin::PreparedReplay, output, .. } if output.usage == Usage::ZERO && output.metrics.request_attempts == 0)
        );
    }
    #[tokio::test]
    async fn concurrent_preparation_returns_the_existing_valid_winner() {
        let directory = tempfile::tempdir().unwrap();
        let storage = Storage::open(directory.path().join("db")).await.unwrap();
        let client = Client {
            calls: AtomicUsize::new(0),
        };
        let call = PlanningCallExecutor {
            client: &client,
            storage: &storage,
            protocol_correction: "Repair only this component. Nothing was committed. Preserve valid decisions.",
        };
        let task = task();
        let raw = call.start(&task).await.unwrap();
        let key = task.request.preparation_key(&client).unwrap().unwrap();
        let winner = serde_json::json!({"accepted":true,"winner":"other executor"});
        storage
            .insert_prepared_result_if_absent(&key, "{}", &winner)
            .await
            .unwrap();
        let accepted: Value = call
            .finish(
                &task,
                raw,
                &mut vec![],
                |value| Ok(value.decode::<Value>()?),
            )
            .await
            .unwrap();
        assert_eq!(accepted, winner);
        assert_eq!(
            storage.load_prepared_result(&key, "{}").await.unwrap(),
            Some(winner)
        );
    }
    #[tokio::test]
    async fn cancelling_a_call_does_not_save_a_partial_preparation() {
        struct PendingClient {
            started: tokio::sync::Notify,
        }
        impl StructuredClient for PendingClient {
            fn model_name(&self) -> &'static str {
                "pending"
            }
            fn backend_name(&self) -> &'static str {
                "fixture"
            }
            fn cache_identity(&self) -> Option<String> {
                Some("pending-fixture".into())
            }
            fn complete(
                &self,
                _: StructuredRequest,
            ) -> std::pin::Pin<
                Box<
                    dyn std::future::Future<Output = nekos_inference::Result<ModelOutput<Value>>>
                        + Send
                        + '_,
                >,
            > {
                Box::pin(async move {
                    self.started.notify_one();
                    std::future::pending().await
                })
            }
        }
        let directory = tempfile::tempdir().unwrap();
        let storage = Storage::open(directory.path().join("db")).await.unwrap();
        let client = PendingClient {
            started: tokio::sync::Notify::new(),
        };
        let call = PlanningCallExecutor {
            client: &client,
            storage: &storage,
            protocol_correction: "Repair only this component. Nothing was committed. Preserve valid decisions.",
        };
        let task = task();
        let mut events = vec![];
        tokio::select! {
            result = call.execute(&task, &mut events, accepted) => panic!("pending model unexpectedly returned: {}", result.is_ok()),
            () = client.started.notified() => {}
        }
        let key = task.request.preparation_key(&client).unwrap().unwrap();
        assert!(
            storage
                .load_prepared_result(&key, "{}")
                .await
                .unwrap()
                .is_none()
        );
        assert!(events.is_empty());
    }

    #[tokio::test]
    async fn validation_repair_uses_configured_protocol_correction_instruction() {
        struct RepairClient {
            calls: AtomicUsize,
            captured_inputs: std::sync::Mutex<Vec<String>>,
        }
        impl StructuredClient for RepairClient {
            fn model_name(&self) -> &'static str {
                "repair-model"
            }
            fn backend_name(&self) -> &'static str {
                "fixture"
            }
            fn cache_identity(&self) -> Option<String> {
                None
            }
            fn complete(
                &self,
                request: StructuredRequest,
            ) -> std::pin::Pin<
                Box<
                    dyn std::future::Future<Output = nekos_inference::Result<ModelOutput<Value>>>
                        + Send
                        + '_,
                >,
            > {
                let attempt = self.calls.fetch_add(1, Ordering::Relaxed);
                self.captured_inputs
                    .lock()
                    .unwrap()
                    .push(request.input.text().into_owned());
                let value = if attempt == 0 {
                    serde_json::json!({"accepted": false})
                } else {
                    serde_json::json!({"accepted": true})
                };
                Box::pin(std::future::ready(Ok(ModelOutput {
                    value,
                    usage: Usage::ZERO,
                    metrics: ModelMetrics::default(),
                    input: None,
                    context: (),
                })))
            }
        }
        let directory = tempfile::tempdir().unwrap();
        let storage = Storage::open(directory.path().join("db")).await.unwrap();
        let client = RepairClient {
            calls: AtomicUsize::new(0),
            captured_inputs: std::sync::Mutex::new(Vec::new()),
        };
        let call = PlanningCallExecutor {
            client: &client,
            storage: &storage,
            protocol_correction: "Custom externalized protocol correction.",
        };
        let task = task();
        let mut events = vec![];
        let _: Accepted = call.execute(&task, &mut events, accepted).await.unwrap();
        let inputs = client.captured_inputs.lock().unwrap();
        assert_eq!(inputs.len(), 2);
        let repair_payload: Value = serde_json::from_str(&inputs[1]).unwrap();
        assert_eq!(
            repair_payload["protocol_correction"]["instruction"],
            "Custom externalized protocol correction."
        );
    }
}
