//! Each candidate owns its concurrent, independently corrected ADV calls.
//! The caller alone decides whether to publish or discard the checked track.
use super::{
    AttemptTrace, LocalDiagnosticStage, StructuredClient, TurnProgress, clients::BoundClient,
};
use crate::{
    Result,
    components::{
        adv::{
            Binding, CheckedTrack, Decision, Directed, Direction, Protocol, Rejection, Scope,
            Selection, Timeline,
        },
        context::TurnContext,
        writing::CheckedTurnDraft,
    },
};
use futures::{StreamExt, future::BoxFuture, stream::FuturesUnordered};
use nekos_inference::{
    SessionLanes,
    types::{NativeOutput, StructuredRequest},
};
use serde_json::{Value, json};
use std::{pin::Pin, task::Poll};

pub(super) struct AdvPipeline<'a> {
    pub(super) binding: Option<&'a Binding<Box<dyn StructuredClient>>>,
    pub(super) timeline: &'a Timeline,
    pub(super) turn: TurnContext<'a>,
    pub(super) lanes: &'a SessionLanes,
    pub(super) progress: &'a (dyn Fn(TurnProgress) + Send + Sync),
}

struct Reply<'a> {
    client: &'a dyn StructuredClient,
    protocol: Protocol<'a>,
    completion: Completion,
}

pub(super) struct AdvRun<'a> {
    in_flight: FuturesUnordered<BoxFuture<'a, Reply<'a>>>,
    queued: Vec<(&'a dyn StructuredClient, Protocol<'a>)>,
    lanes: &'a SessionLanes,
    progress: &'a (dyn Fn(TurnProgress) + Send + Sync),
    background: Option<CheckedTrack>,
    foreground: Option<Directed>,
    selection_notes: Vec<String>,
    direction_notes: Vec<String>,
    selection_error: Option<crate::Error>,
    direction_error: Option<crate::Error>,
    trace_failed: bool,
}

impl<'a> AdvPipeline<'a> {
    pub(super) fn start(&self, draft: &CheckedTurnDraft) -> Result<Option<AdvRun<'a>>> {
        let Some(binding) = self.binding else {
            return Ok(None);
        };
        let Some((selection, request)) =
            Selection::prepare(self.timeline, &self.turn, draft, binding)?
        else {
            return Ok(None);
        };
        let mut queued = vec![(
            binding.client.as_ref(),
            Protocol::selection(selection, request, binding.repair()),
        )];
        if let Some(director) = binding.direction() {
            let (task, request) = Direction::prepare(self.timeline, &self.turn, draft, director);
            queued.push((
                director.client().as_ref(),
                Protocol::direction(task, request, director.repair()),
            ));
        }
        Ok(Some(AdvRun {
            in_flight: FuturesUnordered::new(),
            queued,
            lanes: self.lanes,
            progress: self.progress,
            background: None,
            foreground: None,
            selection_notes: Vec::new(),
            direction_notes: Vec::new(),
            selection_error: None,
            direction_error: None,
            trace_failed: false,
        }))
    }
}

async fn poll_pinned_ready<F: Future>(mut future: Pin<&mut F>) -> Option<F::Output> {
    std::future::poll_fn(|cx| match future.as_mut().poll(cx) {
        Poll::Ready(value) => Poll::Ready(Some(value)),
        Poll::Pending => Poll::Ready(None),
    })
    .await
}

async fn poll_ready<F: Future + Unpin>(future: &mut F) -> Option<F::Output> {
    poll_pinned_ready(Pin::new(future)).await
}

impl<'a> AdvRun<'a> {
    async fn launch_queued(&mut self, trace: &mut AttemptTrace<'_>) -> Result<()> {
        if self.selection_error.is_some() || self.direction_error.is_some() {
            self.queued.clear();
            return Ok(());
        }
        let batch = std::mem::take(&mut self.queued);
        let mut ready = Vec::new();
        for (client, protocol) in batch {
            if protocol.round() > 0 {
                tracing::info!(
                    stage = %protocol.request().name,
                    round = protocol.round(),
                    "correcting ADV output"
                );
            }
            (self.progress)(call_progress(&protocol));
            let lanes = self.lanes;
            let mut future: BoxFuture<'a, Reply<'a>> = Box::pin(async move {
                let completion = invoke(client, lanes, protocol.request().clone()).await;
                Reply {
                    client,
                    protocol,
                    completion,
                }
            });
            // Poll once with the task waker so `self.in_flight` only holds
            // started requests; `discard`/`abort` can then never launch new calls.
            match poll_ready(&mut future).await {
                Some(reply) => {
                    let failed = reply.completion.result.is_err();
                    ready.push(reply);
                    if failed {
                        break;
                    }
                }
                None => self.in_flight.push(future),
            }
        }
        if !ready.is_empty() {
            self.advance_batch(ready, trace).await?;
        }
        Ok(())
    }

    // One owner writes the trace. No detached work can outlive this candidate.
    pub(super) async fn during<F: Future>(
        &mut self,
        checks: F,
        round: usize,
        max_rounds: usize,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<F::Output> {
        tokio::pin!(checks);
        loop {
            // Check whether verification has already finished before launching
            // initial calls or scheduling a new repair for a rejected revision.
            if let Some(result) = poll_pinned_ready(checks.as_mut()).await {
                return Ok(result);
            }
            if let Err(error) = self.launch_queued(trace).await {
                self.trace_failed = true;
                return Err(error);
            }
            if !self.queued.is_empty() {
                continue;
            }
            if self.in_flight.is_empty() {
                if let Some(result) = poll_pinned_ready(checks.as_mut()).await {
                    return Ok(result);
                }
                (self.progress)(TurnProgress::Revision { round, max_rounds });
                return Ok(checks.await);
            }
            tokio::select! {
                biased;
                result = &mut checks => return Ok(result),
                Some(reply) = self.in_flight.next() => {
                    if let Err(error) = self.advance(reply, trace).await {
                        self.trace_failed = true;
                        return Err(error);
                    }
                }
            }
        }
    }

    async fn advance(&mut self, first: Reply<'a>, trace: &mut AttemptTrace<'_>) -> Result<()> {
        self.advance_batch(vec![first], trace).await
    }

    async fn advance_batch(
        &mut self,
        initial: Vec<Reply<'a>>,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<()> {
        // A sibling may already have failed. Collect only replies available
        // right now, never wait for a slower call before queuing a correction.
        let mut repairs = Vec::new();
        for reply in initial {
            if let Some(repair) = self.record(reply, trace).await? {
                repairs.push(repair);
            }
        }
        loop {
            let mut next = self.in_flight.next();
            let Some(Some(reply)) = poll_ready(&mut next).await else {
                break;
            };
            if let Some(repair) = self.record(reply, trace).await? {
                repairs.push(repair);
            }
        }
        if self.selection_error.is_none() && self.direction_error.is_none() {
            self.queued.extend(repairs);
        } else {
            self.queued.clear();
        }
        Ok(())
    }

    async fn record(
        &mut self,
        reply: Reply<'a>,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<Option<(&'a dyn StructuredClient, Protocol<'a>)>> {
        let Reply {
            client,
            mut protocol,
            completion,
        } = reply;
        let sibling_failed = self.selection_error.is_some() || self.direction_error.is_some();
        let (error_slot, notes) = if protocol.is_selection() {
            (&mut self.selection_error, &mut self.selection_notes)
        } else {
            (&mut self.direction_error, &mut self.direction_notes)
        };
        // A trace write failure always propagates. A model error only applies
        // to this candidate, and never hides another completed receipt.
        let raw = match completion.record(trace).await? {
            Ok(raw) => raw,
            Err(error) => {
                *error_slot = Some(error);
                return Ok(None);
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
                self.background = Some(selected);
            }
            Ok(Decision::Foreground(directed)) => {
                if protocol.round() > 0 {
                    notes.push(format!(
                        "分镜与表情合计纠错 {} 次后通过。",
                        protocol.round()
                    ));
                }
                self.foreground = Some(directed);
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
                if sibling_failed {
                    return Ok(None);
                }
                match protocol.correct(raw, error) {
                    Ok(()) => return Ok(Some((client, protocol))),
                    Err(error) => *error_slot = Some(error),
                }
            }
        }
        Ok(None)
    }

    async fn drain_ready_receipts(&mut self, trace: &mut AttemptTrace<'_>) -> Result<()> {
        // The checks may have finished while a receipt was becoming available.
        // Record only the model receipts without validating or queuing repairs.
        loop {
            let mut next = self.in_flight.next();
            let Some(Some(reply)) = poll_ready(&mut next).await else {
                break;
            };
            let _ = reply.completion.record(trace).await?;
        }
        Ok(())
    }

    pub(super) async fn discard(
        mut self,
        round: usize,
        trace: &mut AttemptTrace<'_>,
    ) -> Result<()> {
        self.drain_ready_receipts(trace).await?;
        let pending = self.in_flight.len();
        drop(self);
        let summary = if pending == 0 {
            format!("第 {round} 版返修稿未通过，已放弃该版演出。")
        } else {
            format!("第 {round} 版返修稿未通过，已放弃该版演出，停止等待 {pending} 个在途请求。")
        };
        trace
            .record_local_stage(
                LocalDiagnosticStage::AdvDiscarded,
                "adv",
                json!({
                    "round": round,
                    "pending": pending,
                    "summary": summary,
                })
                .to_string(),
            )
            .await
    }

    pub(super) async fn abort(mut self, trace: &mut AttemptTrace<'_>) -> Result<()> {
        if self.trace_failed {
            return Ok(());
        }
        self.drain_ready_receipts(trace).await
    }

    pub(super) async fn finish(mut self, trace: &mut AttemptTrace<'_>) -> Result<CheckedTrack> {
        loop {
            self.launch_queued(trace).await?;
            if !self.queued.is_empty() {
                continue;
            }
            let Some(reply) = self.in_flight.next().await else {
                break;
            };
            self.advance(reply, trace).await?;
        }
        if let Some(error) = pick_failure(self.selection_error, self.direction_error) {
            return Err(error);
        }
        let mut decision = self.background.expect("ADV selection passed");
        if let Some(directed) = self.foreground {
            directed.apply(&mut decision);
        }
        let mut summary = decision.summary();
        for reason in self.selection_notes.into_iter().chain(self.direction_notes) {
            summary.push('\n');
            summary.push_str(&reason);
        }
        trace
            .record_local_stage(
                LocalDiagnosticStage::AdvDecision,
                "adv",
                json!({
                    "summary": summary,
                    "track": decision.details(),
                })
                .to_string(),
            )
            .await?;
        Ok(decision)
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
