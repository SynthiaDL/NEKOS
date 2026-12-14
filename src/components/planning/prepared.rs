//! Preparation reuse and bounded component protocol correction.
use super::tasks::PlanningRequest;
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
#[path = "prepared_tests.rs"]
mod tests;
