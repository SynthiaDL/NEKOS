//! Speculative recognition calls, their durable diagnostics and handoff to a turn.
use super::{Orchestrator, trace::AttemptTrace};
use crate::Result;
use crate::components::planning::prepared::{OutputOrigin, PlanningCallExecutor, PreparedOutput};
use crate::components::planning::{
    PlanningRequest, PlanningTask, WorldPlanningSession, persistence as planning_storage,
};
use futures::{StreamExt, stream::FuturesUnordered};
use nekos_contracts::persistence::{AttemptKind, CheckedGenerationAttempt};
use nekos_inference::types::StructuredClient;
use std::sync::{Arc, Weak};
use tokio::sync::{OwnedMutexGuard, oneshot};

pub(super) trait HasBoundary {
    fn boundary(&self) -> &nekos_contracts::persistence::Boundary;
}

pub(super) struct PrewarmedRecognitions {
    pub(super) boundary: nekos_contracts::persistence::Boundary,
    pub(super) outputs: PrewarmOutputs,
    pub(super) lease: Option<Weak<OwnedMutexGuard<()>>>,
    pub(super) lifecycle: PrewarmLifecycle,
}

impl HasBoundary for PrewarmedRecognitions {
    fn boundary(&self) -> &nekos_contracts::persistence::Boundary {
        &self.boundary
    }
}

pub(super) struct ReadyWish {
    pub(super) wish: crate::components::planning::drama::events::CharacterWish,
    pub(super) seed_trace: crate::components::planning::drama::wish::WishSeedTrace,
}

pub(super) struct PrewarmSlot<T> {
    ticket: Option<uuid::Uuid>,
    entry: Option<T>,
}

impl<T> Default for PrewarmSlot<T> {
    fn default() -> Self {
        Self {
            ticket: None,
            entry: None,
        }
    }
}

impl<T: HasBoundary> PrewarmSlot<T> {
    fn reserve(&mut self) -> uuid::Uuid {
        let ticket = uuid::Uuid::now_v7();
        self.ticket = Some(ticket);
        ticket
    }

    fn prepare(
        &mut self,
        ticket: uuid::Uuid,
        boundary: &nekos_contracts::persistence::Boundary,
    ) -> bool {
        if self.ticket != Some(ticket)
            || self.entry.as_ref().is_some_and(|e| e.boundary() == boundary)
        {
            return false;
        }
        self.entry.take();
        true
    }

    fn install(&mut self, ticket: uuid::Uuid, entry: T) -> bool {
        if self.ticket != Some(ticket) {
            return false;
        }
        self.entry = Some(entry);
        true
    }

    pub(super) fn take(&mut self) -> Option<T> {
        self.ticket = None;
        self.entry.take()
    }
}

pub(super) struct NativePrewarm {
    boundary: nekos_contracts::persistence::Boundary,
    ticket: uuid::Uuid,
    _interest: tokio::sync::watch::Sender<()>,
}

impl HasBoundary for NativePrewarm {
    fn boundary(&self) -> &nekos_contracts::persistence::Boundary {
        &self.boundary
    }
}

impl PrewarmSlot<NativePrewarm> {
    fn start(
        &mut self,
        ticket: uuid::Uuid,
        boundary: nekos_contracts::persistence::Boundary,
    ) -> Option<tokio::sync::watch::Receiver<()>> {
        let (interest, cancelled) = tokio::sync::watch::channel(());
        self.install(
            ticket,
            NativePrewarm {
                boundary,
                ticket,
                _interest: interest,
            },
        )
        .then_some(cancelled)
    }

    fn failed(&mut self, ticket: uuid::Uuid) {
        if self.entry.as_ref().is_some_and(|entry| entry.ticket == ticket) {
            self.entry.take();
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WishOrigin {
    pub(super) root_session_id: String,
    pub(super) origin_head: Option<String>,
    pub(super) player_character: String,
}

impl WishOrigin {
    pub(super) fn is_compatible(
        &self,
        context: &crate::components::context::StoryContext,
        root_session_id: &str,
    ) -> bool {
        if self.root_session_id != root_session_id
            || self.player_character != context.session.player_character
        {
            return false;
        }
        match self.origin_head.as_deref() {
            Some(head) => context.transcript.iter().any(|turn| turn.turn.id == head),
            None => true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WishPoll {
    Pending,
    Ready,
    Closed,
}

enum WishState {
    Pending(oneshot::Receiver<ReadyWish>),
    Ready(Box<ReadyWish>),
}

pub(super) struct PrewarmedWish {
    origin: WishOrigin,
    state: WishState,
    lifecycle: PrewarmLifecycle,
}

impl PrewarmedWish {
    fn new(
        origin: WishOrigin,
        ready: oneshot::Receiver<ReadyWish>,
        lifecycle: PrewarmLifecycle,
    ) -> Self {
        Self {
            origin,
            state: WishState::Pending(ready),
            lifecycle,
        }
    }

    fn poll_state(&mut self) -> WishPoll {
        match &mut self.state {
            WishState::Ready(_) => WishPoll::Ready,
            WishState::Pending(rx) => match rx.try_recv() {
                Ok(ready) => {
                    self.state = WishState::Ready(Box::new(ready));
                    WishPoll::Ready
                }
                Err(oneshot::error::TryRecvError::Empty) => WishPoll::Pending,
                Err(oneshot::error::TryRecvError::Closed) => WishPoll::Closed,
            },
        }
    }

    fn into_ready(self) -> (ReadyWish, PrewarmLifecycle) {
        match self.state {
            WishState::Ready(ready) => (*ready, self.lifecycle),
            WishState::Pending(_) => unreachable!("into_ready called before Ready"),
        }
    }
}

#[derive(Default)]
pub(super) struct WishPrewarmSlot {
    ticket: Option<uuid::Uuid>,
    entry: Option<PrewarmedWish>,
}

impl WishPrewarmSlot {
    fn reserve_if_needed(
        &mut self,
        context: &crate::components::context::StoryContext,
        root_session_id: &str,
    ) -> Option<uuid::Uuid> {
        if let Some(entry) = self.entry.as_mut() {
            if entry.origin.is_compatible(context, root_session_id)
                && entry.poll_state() != WishPoll::Closed
            {
                return None;
            }
            self.entry.take();
        }
        let ticket = uuid::Uuid::now_v7();
        self.ticket = Some(ticket);
        Some(ticket)
    }

    fn install(&mut self, ticket: uuid::Uuid, entry: PrewarmedWish) -> bool {
        if self.ticket != Some(ticket) {
            return false;
        }
        self.entry = Some(entry);
        true
    }

    pub(super) fn take_ready_or_keep_pending(
        &mut self,
        context: &crate::components::context::StoryContext,
        root_session_id: &str,
    ) -> Option<(ReadyWish, PrewarmLifecycle)> {
        let state = {
            let entry = self.entry.as_mut()?;
            if !entry.origin.is_compatible(context, root_session_id) {
                self.ticket = None;
                self.entry.take();
                return None;
            }
            entry.poll_state()
        };
        match state {
            WishPoll::Ready => {
                self.ticket = None;
                self.entry.take().map(PrewarmedWish::into_ready)
            }
            WishPoll::Pending => None,
            WishPoll::Closed => {
                self.ticket = None;
                self.entry.take();
                None
            }
        }
    }

    pub(super) fn take(&mut self) -> Option<PrewarmedWish> {
        self.ticket = None;
        self.entry.take()
    }
}

pub(super) type PrewarmOutputs = std::collections::BTreeMap<PlanningTask, PrewarmReceiver>;

pub(super) struct PrewarmLifecycle {
    conclusion: oneshot::Sender<Option<String>>,
    finished: oneshot::Receiver<()>,
}
impl PrewarmLifecycle {
    pub(super) async fn finish(self, turn: Option<&str>) {
        let _ = self.conclusion.send(turn.map(str::to_owned));
        let _ = self.finished.await;
    }
}

pub(super) struct PrewarmReceiver {
    pub(super) input: String,
    pub(super) result: oneshot::Receiver<Result<PreparedOutput>>,
}

impl<W: StructuredClient + 'static, R: StructuredClient + 'static, P: StructuredClient + 'static>
    Orchestrator<W, R, P>
{
    /// Register every in-flight result before returning control to the input loop.
    pub async fn prewarm_world_recognition(
        self: &Arc<Self>,
        session_id: &str,
    ) -> Result<Option<tokio::task::JoinHandle<Result<()>>>> {
        let owner = self.own_session(session_id)?;
        let Some(config) = &self.planner else {
            return Ok(None);
        };
        let slot = || self.prewarm.lock().expect("prewarm mutex poisoned");
        let ticket = slot().reserve();
        let context =
            crate::components::context::persistence::load_context(&self.storage, session_id)
                .await?;
        let boundary = context.session.boundary();
        if !slot().prepare(ticket, &boundary) {
            return Ok(None);
        }
        if context.require_player().is_err() {
            return Ok(None);
        }
        let root = self.storage.root_session_id(session_id).await?;
        let seed = context.session.branch_sampling_key(&root);
        let planner = WorldPlanningSession::new(
            planning_storage::planning_state(&self.storage, &boundary).await?,
            config,
            context,
            String::new(),
            seed,
        )?;
        let tasks = planner.recognition_tasks()?;
        if tasks.is_empty() {
            return Ok(None);
        }
        let id = ticket.to_string();
        let mut outputs = std::collections::BTreeMap::new();
        let mut jobs = Vec::new();
        for mut task in tasks {
            task.bind(planner.context(), &id, &id)?;
            let (sender, result) = oneshot::channel();
            outputs.insert(
                task.task,
                PrewarmReceiver {
                    input: task.request.input.text().into_owned(),
                    result,
                },
            );
            jobs.push((task, sender));
        }
        let lease = nekos_inference::lock_session_reuse(&self.inference_runtimes(), session_id)
            .await
            .map(Arc::new);
        let (conclusion, adopted) = oneshot::channel::<Option<String>>();
        let (finished, settled) = oneshot::channel();
        if self.storage.boundary(session_id).await? != boundary {
            return Ok(None);
        }
        if !slot().install(
            ticket,
            PrewarmedRecognitions {
                boundary: boundary.clone(),
                outputs,
                lease: lease.as_ref().map(Arc::downgrade),
                lifecycle: PrewarmLifecycle {
                    conclusion,
                    finished: settled,
                },
            },
        ) {
            return Ok(None);
        }
        let runtime = self.clone();
        Ok(Some(tokio::spawn(async move {
            let worker_owner = owner;
            runtime
                .storage
                .start_attempt(CheckedGenerationAttempt::running(
                    id.clone(),
                    boundary.session_id,
                    id.clone(),
                    boundary.head,
                    AttemptKind::Prewarm,
                ))
                .await?;
            let cleanup = nekos_inference::SessionReuseCleanupGuard::new(
                runtime.inference_runtimes().into_iter().cloned().collect(),
                id.clone(),
                worker_owner.clone(),
            );
            let (cancelled, failure) = runtime.run_prewarm_calls(jobs, &id).await;
            // An adopter can share this lease while recognition is in flight.
            // Release it as soon as recognition finishes.
            let storage = runtime.storage.clone();
            drop(runtime);
            drop(lease);
            let committed = if failure.is_none() && !cancelled {
                adopted.await.ok().flatten()
            } else {
                None
            };
            cleanup
                .finish(committed.as_deref().map_or(
                    nekos_inference::AttemptCompletion::Aborted,
                    nekos_inference::AttemptCompletion::TurnCommitted,
                ))
                .await;
            if let Some(error) = failure {
                storage.fail_attempt(&id, &error).await?;
            } else if committed.is_none() {
                storage.cancel_attempt(&id).await?;
            } else {
                storage.complete_read_only_attempt(&id).await?;
            }
            let _ = finished.send(());
            Ok(())
        })))
    }
    async fn run_prewarm_calls(
        &self,
        jobs: Vec<(PlanningRequest, oneshot::Sender<Result<PreparedOutput>>)>,
        id: &str,
    ) -> (bool, Option<String>) {
        let mut trace = AttemptTrace::new(&self.storage, id, id);
        let mut pending: FuturesUnordered<_> = jobs
            .into_iter()
            .map(|(task, mut sender)| {
                let client = &self.clients.planning[&task.task];
                let call = PlanningCallExecutor {
                    client,
                    storage: &self.storage,
                };
                async move {
                    let result = tokio::select! {
                        biased;
                        value = call.start(&task) => Some(value),
                        () = sender.closed() => None,
                    };
                    (task, client, sender, result)
                }
            })
            .collect();
        let mut cancelled = false;
        let mut failure = None;
        while let Some((task, client, sender, result)) = pending.next().await {
            let Some(result) = result else {
                cancelled = true;
                continue;
            };
            let result = async {
                let mut raw = result?;
                if matches!(raw.origin, OutputOrigin::Model) {
                    trace
                        .record_model_stage(
                            &task.request.name,
                            client.backend_name(),
                            client.model_name(),
                            &raw.output,
                        )
                        .await?;
                    raw.origin = OutputOrigin::PrewarmReplay;
                }
                Ok(raw)
            }
            .await;
            if let Err(error) = &result {
                failure = Some(format!("{error:#}"));
            }
            cancelled |= sender.send(result).is_err();
        }
        (cancelled, failure)
    }

    /// Speculatively advance shared ephemeral review base threads for the current committed boundary
    /// so the next turn's audits can fork immediately after `writer_draft` without waiting on base sync.
    pub async fn prewarm_review_bases(
        self: &Arc<Self>,
        session_id: &str,
    ) -> Result<Option<tokio::task::JoinHandle<Result<()>>>> {
        let owner = self.own_session(session_id)?;
        use crate::components::review::requests::{
            ReviewBaseClientRef, review_base_prewarm_targets,
        };
        let slot = || {
            self.review_base_prewarm
                .lock()
                .expect("native prewarm mutex poisoned")
        };
        let ticket = slot().reserve();
        let context =
            crate::components::context::persistence::load_context(&self.storage, session_id)
                .await?;
        if context.require_player().is_err() {
            return Ok(None);
        }
        let boundary = context.session.boundary();
        if !slot().prepare(ticket, &boundary) {
            return Ok(None);
        }
        let id = uuid::Uuid::now_v7().to_string();
        let targets = review_base_prewarm_targets(&self.review, &context, &id)?;
        let mut seen = std::collections::HashSet::new();
        let mut jobs = Vec::new();
        for target in targets {
            let client = match &target.client {
                ReviewBaseClientRef::Audit(audit_id) => self.clients.audits.get(audit_id),
                ReviewBaseClientRef::Verification => Some(&self.clients.verification),
                ReviewBaseClientRef::RevisionContinuity => Some(&self.clients.revision_continuity),
            };
            let Some(rt) = client.and_then(StructuredClient::runtime) else {
                continue;
            };
            if !rt.backend().supports_ephemeral_fork() {
                continue;
            }
            let dedup_key = (
                rt.backend().name(),
                rt.backend().model().to_owned(),
                rt.identity(),
                target.base_scope.clone(),
                nekos_inference::types::configuration_fingerprint(&(
                    &target.request.instructions,
                    &target.request.schema,
                )),
            );
            if seen.insert(dedup_key) {
                jobs.push((rt.clone(), target));
            }
        }
        if jobs.is_empty() {
            return Ok(None);
        }
        let Some(cancelled) = slot().start(ticket, boundary) else {
            return Ok(None);
        };
        let runtime = self.clone();
        Ok(Some(tokio::spawn(async move {
            let _owner = owner;
            let mut pending: FuturesUnordered<_> = jobs
                .into_iter()
                .map(|(rt, target)| {
                    let cancelled = cancelled.clone();
                    async move {
                        let name = target.request.name.clone();
                        let scope = target.base_scope;
                        let res = rt
                            .prewarm_ephemeral_base(target.request, &target.context, cancelled)
                            .await;
                        (name, scope, res)
                    }
                })
                .collect();
            let mut any_failed = false;
            while let Some((name, scope, res)) = pending.next().await {
                match res {
                    Ok(true) => {
                        tracing::debug!(lane = %name, base_scope = %scope, "prewarmed ephemeral base thread")
                    }
                    Ok(false) => {}
                    Err(error) => {
                        any_failed = true;
                        tracing::warn!(lane = %name, base_scope = %scope, %error, "ephemeral base prewarm failed");
                    }
                }
            }
            if any_failed {
                runtime
                    .review_base_prewarm
                    .lock()
                    .expect("native prewarm mutex poisoned")
                    .failed(ticket);
            }
            Ok(())
        })))
    }

    /// Speculatively cold-seed the `writer_draft` native history session for the current committed
    /// boundary when no compatible warm session exists (e.g. after a revision invalidated the prior
    /// draft session). No-op when the backend does not support history prewarm or the session is
    /// already warm.
    pub async fn prewarm_writer_draft(
        self: &Arc<Self>,
        session_id: &str,
    ) -> Result<Option<tokio::task::JoinHandle<Result<()>>>> {
        let owner = self.own_session(session_id)?;
        let Some(rt) = self.clients.draft.runtime() else {
            return Ok(None);
        };
        if !rt.backend().supports_history_prewarm() {
            return Ok(None);
        }
        let slot = || {
            self.writer_prewarm
                .lock()
                .expect("native prewarm mutex poisoned")
        };
        let ticket = slot().reserve();
        let context =
            crate::components::context::persistence::load_context(&self.storage, session_id)
                .await?;
        if context.require_player().is_err() {
            return Ok(None);
        }
        let boundary = context.session.boundary();
        if !slot().prepare(ticket, &boundary) {
            return Ok(None);
        }
        let id = uuid::Uuid::now_v7().to_string();
        let turn = crate::components::context::TurnContext::new(&context, "", &id, &id);
        let writing = crate::components::writing::Writing {
            client: &self.clients.draft,
            storage: &self.storage,
            config: &self.writer,
        };
        let (request, logical_context) = writing.prewarm_draft_request(&turn).await?;
        let Some(cancelled) = slot().start(ticket, boundary) else {
            return Ok(None);
        };
        let rt = rt.clone();
        let runtime = self.clone();
        Ok(Some(tokio::spawn(async move {
            let _owner = owner;
            match rt
                .prewarm_history(request, &logical_context, cancelled)
                .await
            {
                Ok(true) => tracing::debug!("prewarmed writer draft history session"),
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(%error, "writer draft history prewarm failed");
                    runtime
                        .writer_prewarm
                        .lock()
                        .expect("native prewarm mutex poisoned")
                        .failed(ticket);
                }
            }
            Ok(())
        })))
    }

    /// Generate one background dormant wish into a boundary-bound slot when idle pool needs refill.
    /// Notify the caller after publication. The worker settles after adoption or cancellation.
    pub async fn prewarm_wish_generation(
        self: &Arc<Self>,
        session_id: &str,
        on_published: impl FnOnce(&str) + Send + 'static,
    ) -> Result<Option<tokio::task::JoinHandle<Result<()>>>> {
        let owner = self.own_session(session_id)?;
        let Some(config) = &self.planner else {
            return Ok(None);
        };
        if !config
            .drama()
            .is_some_and(|d| d.event_designer().wish.enabled)
        {
            return Ok(None);
        }
        if !self
            .clients
            .planning
            .contains_key(&PlanningTask::WishGeneration)
        {
            return Ok(None);
        }
        let context =
            crate::components::context::persistence::load_context(&self.storage, session_id)
                .await?;
        let boundary = context.session.boundary();
        if context.require_player().is_err() {
            return Ok(None);
        }
        let root = self.storage.root_session_id(session_id).await?;
        let slot = || {
            self.wish_prewarm
                .lock()
                .expect("wish prewarm mutex poisoned")
        };
        let Some(ticket) = slot().reserve_if_needed(&context, &root) else {
            return Ok(None);
        };
        let seed = context.session.branch_sampling_key(&root);
        let origin = WishOrigin {
            root_session_id: root,
            origin_head: boundary.head.clone(),
            player_character: context.session.player_character.clone(),
        };
        let planner = WorldPlanningSession::new(
            planning_storage::planning_state(&self.storage, &boundary).await?,
            config,
            context,
            String::new(),
            seed,
        )?;
        let Some(mut plan) = planner.wish_generation_plan()? else {
            return Ok(None);
        };
        let id = ticket.to_string();
        plan.request.bind(planner.context(), &id, &id)?;
        let (conclusion, mut adopted) = oneshot::channel::<Option<String>>();
        let (finished, settled) = oneshot::channel();
        if self.storage.boundary(session_id).await? != boundary {
            return Ok(None);
        }
        let (publish, ready) = oneshot::channel();
        if !slot().install(
            ticket,
            PrewarmedWish::new(
                origin,
                ready,
                PrewarmLifecycle {
                    conclusion,
                    finished: settled,
                },
            ),
        ) {
            return Ok(None);
        }
        let runtime = self.clone();
        let completion = tokio::spawn(async move {
            let worker_owner = owner;
            enum CallOutcome {
                Aborted,
                TimedOut,
                Finished(Result<PreparedOutput>),
            }
            runtime
                .storage
                .start_attempt(CheckedGenerationAttempt::running(
                    id.clone(),
                    boundary.session_id,
                    id.clone(),
                    boundary.head,
                    AttemptKind::Prewarm,
                ))
                .await?;
            let client = &runtime.clients.planning[&PlanningTask::WishGeneration];
            let cleanup = nekos_inference::SessionReuseCleanupGuard::new(
                client.runtime().into_iter().cloned().collect(),
                id.clone(),
                worker_owner.clone(),
            );
            let mut trace = AttemptTrace::new(&runtime.storage, &id, &id);
            let storage = runtime.storage.clone();
            let call = PlanningCallExecutor {
                client,
                storage: &runtime.storage,
            };
            let outcome = tokio::select! {
                biased;
                msg = &mut adopted => {
                    let _ = msg;
                    CallOutcome::Aborted
                }
                res = tokio::time::timeout(
                    std::time::Duration::from_secs(plan.timeout_seconds),
                    call.start(&plan.request),
                ) => match res {
                    Ok(inner) => CallOutcome::Finished(inner),
                    Err(_) => CallOutcome::TimedOut,
                },
            };
            let mut failure = None;
            let mut cancelled = false;
            match outcome {
                CallOutcome::Aborted => {
                    cancelled = true;
                }
                CallOutcome::TimedOut => {
                    failure = Some(format!(
                        "{} exceeded {}s",
                        plan.request.request.name, plan.timeout_seconds
                    ));
                }
                CallOutcome::Finished(Err(err)) => {
                    failure = Some(format!("{err:#}"));
                }
                CallOutcome::Finished(Ok(raw)) => {
                    let stage_res = if matches!(raw.origin, OutputOrigin::Model) {
                        trace
                            .record_model_stage(
                                &plan.request.request.name,
                                client.backend_name(),
                                client.model_name(),
                                &raw.output,
                            )
                            .await
                    } else {
                        Ok(())
                    };
                    if let Err(err) = stage_res {
                        failure = Some(format!("{err:#}"));
                    } else {
                        let generated: Result<
                            crate::components::planning::drama::events::WishGenerationOutput,
                        > = serde_json::from_value(raw.output.value).map_err(Into::into);
                        match generated {
                            Ok(generated) => {
                                let seed_res = trace
                                    .record_stage(
                                        "drama_wish_seed",
                                        "local",
                                        "wish-seed-v1",
                                        serde_json::to_string(&plan.seed_trace)?,
                                        nekos_inference::types::ModelMetrics::default(),
                                    )
                                    .await;
                                if let Err(err) = seed_res {
                                    failure = Some(format!("{err:#}"));
                                } else {
                                    let wish = crate::components::planning::drama::events::CharacterWish {
                                        id: plan.wish_id,
                                        owner: plan.target.owner,
                                        facet_id: plan.target.facet.id,
                                        preferred_partner: plan.target.preferred_partner,
                                        wish: generated.wish,
                                        why_now: generated.why_now,
                                        origin_turn: plan.origin_turn,
                                        status: crate::components::planning::drama::events::WishStatus::Dormant,
                                        surfaced_turn: None,
                                        unperformed_attempts: 0,
                                        closed_reason: None,
                                    };
                                    if publish
                                        .send(ReadyWish {
                                            wish,
                                            seed_trace: plan.seed_trace,
                                        })
                                        .is_ok()
                                    {
                                        on_published(&id);
                                    }
                                }
                            }
                            Err(err) => {
                                failure = Some(format!("{err:#}"));
                            }
                        }
                    }
                }
            }
            drop(runtime);
            let committed = if !cancelled && failure.is_none() {
                adopted.await.ok().flatten()
            } else {
                None
            };
            cleanup
                .finish(committed.as_deref().map_or(
                    nekos_inference::AttemptCompletion::Aborted,
                    nekos_inference::AttemptCompletion::TurnCommitted,
                ))
                .await;
            if let Some(error) = failure {
                storage.fail_attempt(&id, &error).await?;
            } else if committed.is_none() {
                storage.cancel_attempt(&id).await?;
            } else {
                storage.complete_read_only_attempt(&id).await?;
            }
            let _ = finished.send(());
            Ok(())
        });
        Ok(Some(completion))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nekos_contracts::persistence::Boundary;

    fn recognition_entry(revision: u64) -> PrewarmedRecognitions {
        PrewarmedRecognitions {
            boundary: Boundary {
                session_id: "test".into(),
                head: None,
                context_revision: revision,
            },
            outputs: PrewarmOutputs::new(),
            lease: None,
            lifecycle: PrewarmLifecycle {
                conclusion: oneshot::channel().0,
                finished: oneshot::channel().1,
            },
        }
    }

    #[test]
    fn stale_prewarm_preparation_cannot_evict_or_replace_a_new_entry() {
        let mut slot = PrewarmSlot::<PrewarmedRecognitions>::default();
        let old = slot.reserve();
        let old_entry = recognition_entry(1);
        assert!(slot.prepare(old, &old_entry.boundary));

        let new = slot.reserve();
        let new_entry = recognition_entry(2);
        let current_boundary = new_entry.boundary.clone();
        assert!(slot.prepare(new, &current_boundary));
        assert!(slot.install(new, new_entry));

        assert!(!slot.prepare(old, &old_entry.boundary));
        assert!(!slot.install(old, old_entry));
        let duplicate = slot.reserve();
        assert!(!slot.prepare(duplicate, &current_boundary));
        assert_eq!(slot.take().unwrap().boundary, current_boundary);
    }

    #[test]
    fn replacing_or_discarding_native_prewarm_cancels_only_its_worker() {
        let mut slot = PrewarmSlot::<NativePrewarm>::default();
        let first = slot.reserve();
        let old = slot.start(first, recognition_entry(1).boundary).unwrap();

        let next = slot.reserve();
        let boundary = recognition_entry(2).boundary;
        assert!(slot.prepare(next, &boundary));
        assert!(old.has_changed().is_err());
        let current = slot.start(next, boundary).unwrap();
        slot.failed(first);
        assert!(matches!(current.has_changed(), Ok(false)));
        drop(slot.take());
        assert!(current.has_changed().is_err());
    }

    #[test]
    fn discarding_a_preparation_invalidates_its_ticket_on_the_same_boundary() {
        let mut slot = PrewarmSlot::<PrewarmedRecognitions>::default();
        let old = slot.reserve();
        let prepared = recognition_entry(1);
        assert!(slot.prepare(old, &prepared.boundary));
        assert!(slot.take().is_none());
        assert!(!slot.install(old, prepared));

        let retry = slot.reserve();
        let prepared = recognition_entry(1);
        assert!(slot.prepare(retry, &prepared.boundary));
        assert!(slot.install(retry, prepared));
    }
}
