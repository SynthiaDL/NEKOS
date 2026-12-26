use super::{
    AttemptTrace, LocalDiagnosticStage, Orchestrator, SessionSnapshot, StructuredClient,
    TurnProgress, clients::BoundClient,
};
use crate::{
    Result,
    components::{
        adv::{CheckedTrack, Direction, Failure, Selection},
        context::TurnContext,
        writing::CheckedTurnDraft,
    },
};

impl<W: StructuredClient, R: StructuredClient, P: StructuredClient> Orchestrator<W, R, P> {
    pub(super) async fn direct_adv(
        &self,
        snapshot: &SessionSnapshot,
        input: &str,
        draft: &CheckedTurnDraft,
        lanes: &nekos_inference::SessionLanes,
        progress: &(dyn Fn(TurnProgress) + Send + Sync),
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Option<CheckedTrack>> {
        let Some(binding) = &self.clients.adv else {
            return Ok(None);
        };
        let turn = TurnContext::new(
            &snapshot.story,
            input,
            trace.request_id(),
            trace.attempt_id(),
        );
        let Some((selection, request)) = Selection::prepare(&snapshot.adv, &turn, draft, binding)?
        else {
            return Ok(None);
        };
        progress(TurnProgress::AdvSelection);
        let scene = invoke(binding.client.as_ref(), lanes, request);
        let (background, foreground) = if let Some(d) = &binding.director {
            let (task, request) = Direction::prepare(&snapshot.adv, &turn, draft, &d.instructions);
            progress(TurnProgress::AdvDirection);
            let foreground = invoke(d.client.as_ref(), lanes, request);
            tokio::pin!(scene, foreground);
            // Persist the faster call immediately. Cancellation while waiting for its
            // sibling must not lose metering for a completed request.
            let (bg, fg) = tokio::select! {
                done = &mut scene => {
                    let bg = done.record(trace).await?;
                    (bg, foreground.await.record(trace).await?)
                }
                done = &mut foreground => {
                    let fg = done.record(trace).await?;
                    (scene.await.record(trace).await?, fg)
                }
            };
            (bg, Some((task, fg, d.failure)))
        } else {
            (scene.await.record(trace).await?, None)
        };
        let result = match background {
            Ok((value, schema)) => {
                let result = selection.accept(value, &schema);
                if let Err(e) = &result {
                    trace
                        .record_validation_stage("adv_validation", format!("{e:#}"))
                        .await?;
                }
                result
            }
            Err(e) => Err(e),
        };
        let mut decision = match result {
            Ok(selected) => selected,
            Err(error) if binding.failure() == Failure::Neutral => {
                tracing::warn!(%error,"ADV selection unavailable, using neutral background");
                CheckedTrack::unavailable(&snapshot.adv)
            }
            Err(e) => return Err(e),
        };
        let mut expression_issue = None;
        if let Some((task, result, failure)) = foreground {
            let checked = match result {
                Ok((value, schema)) => {
                    let result = task.accept(value, &schema, &mut decision);
                    if let Err(e) = &result {
                        trace
                            .record_validation_stage("adv_direction_validation", format!("{e:#}"))
                            .await?;
                    }
                    result
                }
                Err(e) => Err(e),
            };
            match checked {
                Ok(Some(reason)) => {
                    trace
                        .record_validation_stage("adv_expression_validation", &reason)
                        .await?;
                    tracing::warn!(%reason, "ADV expressions rejected, retaining camera direction");
                    expression_issue = Some(reason);
                }
                Ok(None) => {}
                Err(error) if failure == Failure::Abort => return Err(error),
                Err(error) => {
                    tracing::warn!(%error,"ADV direction unavailable, retaining text and scenery");
                    decision.without_direction();
                }
            }
        }
        let mut summary = decision.summary();
        if let Some(reason) = expression_issue {
            summary.push_str("\n本轮表情指令未采用，保留分镜。");
            summary.push_str(&reason);
        }
        trace
            .record_local_stage(
                LocalDiagnosticStage::AdvDecision,
                "adv",
                serde_json::to_string(&serde_json::json!({
                    "summary":summary, "track":decision.details()
                }))?,
            )
            .await?;
        Ok(Some(decision))
    }
}

use nekos_inference::types::{NativeOutput, StructuredRequest};
use serde_json::Value;

struct Completion {
    stage: String,
    backend: String,
    model: String,
    input: String,
    schema: Value,
    result: nekos_inference::Result<NativeOutput<Value>>,
}

async fn invoke(
    client: &dyn StructuredClient,
    lanes: &nekos_inference::SessionLanes,
    request: StructuredRequest,
) -> Completion {
    let client = BoundClient::new(client, lanes);
    let backend = client.backend_name().to_owned();
    let model = client.model_name().to_owned();
    tracing::info!(backend,model,stage=%request.name,"directing ADV");
    Completion {
        stage: request.name.clone(),
        backend,
        model,
        input: request.input.text().into_owned(),
        schema: request.schema.clone(),
        result: client.complete_native(request).await,
    }
}

impl Completion {
    // A diagnostics failure must never be treated as an optional model failure.
    async fn record(self, trace: &mut AttemptTrace<'_>) -> Result<Result<(Value, Value)>> {
        let Self {
            stage,
            backend,
            model,
            input,
            schema,
            result,
        } = self;
        match result {
            Ok(output) => {
                let mut raw = output.into_completion();
                raw.input = Some(input);
                trace
                    .record_model_stage(&stage, &backend, &model, &raw)
                    .await?;
                Ok(Ok((raw.value, schema)))
            }
            Err(mut error) => {
                // A local rejection carries its own receipt. A provider refusal
                // without one still needs the failed request's dynamic input.
                let needs_error_stage = match &mut error {
                    nekos_inference::Error::ContextLimit(ctx) => {
                        if let Some(receipt) = &mut ctx.stage_record {
                            receipt.input.get_or_insert_with(|| input.clone());
                            false
                        } else {
                            ctx.recorded_attempt.is_none()
                                && ctx.source
                                    == nekos_inference::ContextLimitSource::ProviderReported
                        }
                    }
                    _ => true,
                };
                if needs_error_stage {
                    trace
                        .record_error_stage(
                            &format!("{stage}_error"),
                            &backend,
                            &model,
                            Some(input),
                            format!("{error:#}"),
                        )
                        .await?;
                }
                Ok(Err(trace.capture_error(&stage, error.into()).await?))
            }
        }
    }
}
