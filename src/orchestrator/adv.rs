use super::{
    AttemptTrace, LocalDiagnosticStage, Orchestrator, SessionSnapshot, StructuredClient,
    TurnProgress, clients::BoundClient,
};
use crate::{
    Result,
    components::{
        adv::{CheckedTrack, Decision, Direction, Protocol, Rejection, Scope, Selection},
        context::TurnContext,
        writing::CheckedTurnDraft,
    },
};
use futures::{StreamExt, stream::FuturesUnordered};
use nekos_inference::types::{NativeOutput, StructuredRequest};
use serde_json::Value;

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
        let mut pending = vec![(
            binding.client.as_ref(),
            Protocol::selection(selection, request, binding.repair()),
        )];
        if let Some(d) = &binding.director {
            let (task, request) = Direction::prepare(&snapshot.adv, &turn, draft, &d.instructions);
            pending.push((
                d.client.as_ref(),
                Protocol::direction(task, request, &d.repair),
            ));
        }

        let mut background = None;
        let mut foreground = None;
        let mut selection_notes = Vec::new();
        let mut direction_notes = Vec::new();
        while !pending.is_empty() {
            let mut calls = FuturesUnordered::new();
            for (client, protocol) in pending.drain(..) {
                progress(call_progress(&protocol));
                calls.push(async move {
                    let completion = invoke(client, lanes, protocol.request().clone()).await;
                    (client, protocol, completion)
                });
            }
            // Persist the first receipt even if cancellation interrupts the sibling.
            // Drain the round before paying for any corrections. Accepted work stays put.
            let mut selection_error: Option<crate::Error> = None;
            let mut direction_error: Option<crate::Error> = None;
            let mut selection_retry = None;
            let mut direction_retry = None;
            while let Some((client, mut protocol, completion)) = calls.next().await {
                let is_selection = protocol.is_selection();
                let (error_slot, retry_slot, notes) = if is_selection {
                    (
                        &mut selection_error,
                        &mut selection_retry,
                        &mut selection_notes,
                    )
                } else {
                    (
                        &mut direction_error,
                        &mut direction_retry,
                        &mut direction_notes,
                    )
                };
                let raw = match completion.record(trace).await? {
                    Ok(raw) => raw,
                    Err(error) => {
                        *error_slot = Some(error);
                        continue;
                    }
                };
                match protocol.accept(&raw) {
                    Ok(Decision::Background(selected, issue)) => {
                        if protocol.round() > 0 {
                            notes.push(format!("判景纠错 {} 次后通过。", protocol.round()));
                        }
                        if let Some(reason) = issue {
                            trace
                                .record_validation_stage("adv_prediction_validation", &reason)
                                .await?;
                            tracing::warn!(%reason, "discarded invalid ADV forecast");
                            notes.push(reason);
                        }
                        background = Some(selected);
                    }
                    Ok(Decision::Foreground(directed)) => {
                        if protocol.round() > 0 {
                            notes.push(format!(
                                "分镜与表情合计纠错 {} 次后通过。",
                                protocol.round()
                            ));
                        }
                        foreground = Some(directed);
                    }
                    Err(Rejection { scope, error }) => {
                        let stage = match scope {
                            Scope::Selection => "adv_validation",
                            Scope::Direction => "adv_direction_validation",
                            Scope::Expressions => "adv_expression_validation",
                        };
                        trace
                            .record_validation_stage(stage, format!("{error:#}"))
                            .await?;
                        match protocol.correct(raw, error) {
                            Ok(()) => {
                                tracing::info!(
                                    stage,
                                    round = protocol.round(),
                                    "correcting ADV output"
                                );
                                *retry_slot = Some((client, protocol));
                            }
                            Err(error) => {
                                *error_slot = Some(error);
                            }
                        }
                    }
                }
            }
            if let Some(error) = pick_failure(selection_error, direction_error) {
                return Err(error);
            }
            if let Some(retry) = selection_retry {
                pending.push(retry);
            }
            if let Some(retry) = direction_retry {
                pending.push(retry);
            }
        }
        let mut decision = background.expect("ADV selection passed");
        if let Some(directed) = foreground {
            directed.apply(&mut decision);
        }
        let mut summary = decision.summary();
        for reason in selection_notes.into_iter().chain(direction_notes) {
            summary.push('\n');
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

fn pick_failure(
    selection: Option<crate::Error>,
    direction: Option<crate::Error>,
) -> Option<crate::Error> {
    match (selection, direction) {
        (Some(sel), Some(dir)) => {
            if super::find_context_limit_error(&sel).is_some()
                || super::find_context_limit_error(&dir).is_none()
            {
                Some(sel)
            } else {
                Some(dir)
            }
        }
        (Some(err), None) | (None, Some(err)) => Some(err),
        (None, None) => None,
    }
}

fn call_progress(protocol: &Protocol<'_>) -> TurnProgress {
    let round = protocol.round();
    let max_rounds = protocol.budget();
    match protocol.scope() {
        Scope::Selection if round == 0 => TurnProgress::AdvSelection,
        Scope::Direction if round == 0 => TurnProgress::AdvDirection,
        Scope::Selection => TurnProgress::AdvSelectionRepair { round, max_rounds },
        Scope::Direction => TurnProgress::AdvDirectionRepair { round, max_rounds },
        Scope::Expressions => TurnProgress::AdvExpressionRepair { round, max_rounds },
    }
}

struct Completion {
    stage: String,
    backend: String,
    model: String,
    input: String,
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
        result: client.complete_native(request).await,
    }
}

impl Completion {
    // The outer error stops recording. Model errors still allow sibling accounting.
    async fn record(self, trace: &mut AttemptTrace<'_>) -> Result<Result<Value>> {
        let Self {
            stage,
            backend,
            model,
            input,
            result,
        } = self;
        match result {
            Ok(output) => {
                let mut raw = output.into_completion();
                raw.input = Some(input);
                trace
                    .record_model_stage(&stage, &backend, &model, &raw)
                    .await?;
                Ok(Ok(raw.value))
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
