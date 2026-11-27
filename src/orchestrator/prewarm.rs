//! Speculative recognition calls, their durable diagnostics and handoff to a turn.
use super::{Orchestrator, trace::AttemptTrace};
use crate::Result;
use crate::components::planning::drama::wish::ReadyWish;
use crate::components::planning::prepared::{OutputOrigin, PlanningCallExecutor, PreparedOutput};
use crate::components::planning::{PlanningRequest, PlanningTask, WorldPlanningSession};
use futures::{FutureExt, StreamExt, stream::FuturesUnordered};
use nekos_contracts::persistence::{AttemptKind, CheckedGenerationAttempt};
use nekos_inference::types::StructuredClient;
use std::sync::{Arc, Weak};
use tokio::sync::{OwnedMutexGuard, oneshot};
use tokio_util::sync::{CancellationToken, DropGuard};

/// Both the input loop and the adopting turn can observe the same worker exit.
pub type PrewarmWorker =
    futures::future::Shared<futures::future::BoxFuture<'static, Result<(), Arc<crate::Error>>>>;

fn spawn_worker(work: impl Future<Output = Result<()>> + Send + 'static) -> PrewarmWorker {
    let task = tokio::spawn(work);
    async move {
        task.await
            .map_err(crate::Error::from)
            .and_then(|result| result)
            .map_err(Arc::new)
    }
    .boxed()
    .shared()
}

#[derive(Default)]
pub(super) struct PrewarmCoordinator {
    state: std::sync::Mutex<PrewarmState>,
}

#[derive(Default)]
struct PrewarmState {
    recognition: PrewarmSlot<PrewarmedRecognitions>,
    wishes: PrewarmSlot<PrewarmedWish>,
    review: PrewarmSlot<NativePrewarm>,
    writer: PrewarmSlot<NativePrewarm>,
}

impl PrewarmCoordinator {
    fn lock(&self) -> std::sync::MutexGuard<'_, PrewarmState> {
        self.state.lock().expect("prewarm mutex poisoned")
    }

    pub(super) fn discard(&self) {
        *self.lock() = PrewarmState::default();
    }

    /// Stop work owned by the old foreground. Only an already published wish
    /// can be transferred without keeping its source session leased.
    pub(super) async fn switch_session(
        &self,
        storage: &nekos_storage::Storage,
        session: &nekos_contracts::persistence::Session,
    ) {
        let (mut entry, ticket) = {
            let mut state = self.lock();
            let mut old = std::mem::take(&mut *state);
            let Some(mut entry) = old.wishes.take() else {
                return;
            };
            if entry.poll_state() != WishPoll::Ready {
                return;
            }
            (entry, state.wishes.reserve())
        };
        let compatibility: Result<bool> = async {
            let root = storage.root_session_id(&session.id).await?;
            let history = storage
                .history_from_head(session.last_turn_id.clone(), None)
                .await?;
            Ok(entry.origin.matches(
                &session.player_character,
                &root,
                history.iter().map(|t| t.id.as_str()),
            ))
        }
        .await;
        match compatibility {
            Ok(true) => {
                self.lock().wishes.install(ticket, || {
                    if let Some(lifecycle) = entry.lifecycle.take() {
                        let _ = lifecycle.conclusion.send(PrewarmConclusion::Transferred);
                    }
                    (entry, ())
                });
            }
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(%error, "discarded wish after fork ancestry lookup failed");
            }
        }
    }

    pub(super) fn take_recognition(
        &self,
        boundary: &nekos_contracts::persistence::Boundary,
    ) -> Option<PrewarmedRecognitions> {
        self.lock()
            .recognition
            .take()
            .filter(|entry| entry.boundary == *boundary)
    }

    pub(super) fn take_wish(
        &self,
        context: &crate::components::context::StoryContext,
        root: &str,
    ) -> Option<(ReadyWish, Option<PrewarmLifecycle>)> {
        self.lock().wishes.take_ready_or_keep_pending(context, root)
    }
}

trait HasBoundary {
    fn boundary(&self) -> &nekos_contracts::persistence::Boundary;
}

pub(super) struct PrewarmedRecognitions {
    boundary: nekos_contracts::persistence::Boundary,
    pub(super) outputs: PrewarmOutputs,
    lease: Option<Weak<OwnedMutexGuard<()>>>,
    pub(super) lifecycle: PrewarmLifecycle,
}

/// Share the live recognition lease or acquire fresh exclusivity without
/// extending the lifetime of an idle cached result.
pub(super) async fn acquire_turn_lease(
    recognition: Option<&PrewarmedRecognitions>,
    runtimes: &[&nekos_inference::Runtime],
    session: &str,
    cancel: Option<&mut oneshot::Receiver<()>>,
) -> Result<Option<Arc<OwnedMutexGuard<()>>>, super::TurnCancelled> {
    if let Some(lease) = recognition.and_then(|entry| entry.lease.as_ref()?.upgrade()) {
        return Ok(Some(lease));
    }
    let acquire = nekos_inference::lock_session_reuse(runtimes, session);
    let lease = if let Some(cancel) = cancel {
        tokio::select! {
            biased;
            _ = cancel => return Err(super::TurnCancelled),
            lease = acquire => lease,
        }
    } else {
        acquire.await
    };
    Ok(lease.map(Arc::new))
}

impl HasBoundary for PrewarmedRecognitions {
    fn boundary(&self) -> &nekos_contracts::persistence::Boundary {
        &self.boundary
    }
}

struct PrewarmSlot<T> {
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

impl<T> PrewarmSlot<T> {
    fn reserve(&mut self) -> uuid::Uuid {
        let ticket = uuid::Uuid::now_v7();
        self.ticket = Some(ticket);
        ticket
    }

    fn prepare(
        &mut self,
        ticket: uuid::Uuid,
        boundary: &nekos_contracts::persistence::Boundary,
    ) -> bool
    where
        T: HasBoundary,
    {
        if self.ticket != Some(ticket)
            || self
                .entry
                .as_ref()
                .is_some_and(|e| e.boundary() == boundary)
        {
            return false;
        }
        self.entry.take();
        true
    }

    fn start_worker(
        &mut self,
        ticket: uuid::Uuid,
        work: impl Future<Output = Result<()>> + Send + 'static,
        entry: impl FnOnce(PrewarmWorker) -> T,
    ) -> Option<PrewarmWorker> {
        self.install(ticket, || {
            let worker = spawn_worker(work);
            (entry(worker.clone()), worker)
        })
    }

    fn install<R>(&mut self, ticket: uuid::Uuid, build: impl FnOnce() -> (T, R)) -> Option<R> {
        if self.ticket != Some(ticket) {
            return None;
        }
        let (entry, result) = build();
        self.entry = Some(entry);
        Some(result)
    }

    pub(super) fn take(&mut self) -> Option<T> {
        self.ticket = None;
        self.entry.take()
    }
}

struct NativePrewarm {
    boundary: nekos_contracts::persistence::Boundary,
    ticket: uuid::Uuid,
    _interest: DropGuard,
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
    ) -> Option<CancellationToken> {
        self.install(ticket, || {
            let cancelled = CancellationToken::new();
            (
                NativePrewarm {
                    boundary,
                    ticket,
                    _interest: cancelled.clone().drop_guard(),
                },
                cancelled,
            )
        })
    }

    fn failed(&mut self, ticket: uuid::Uuid) {
        if self
            .entry
            .as_ref()
            .is_some_and(|entry| entry.ticket == ticket)
        {
            self.entry.take();
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WishOrigin {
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
        self.matches(
            &context.session.player_character,
            root_session_id,
            context
                .transcript
                .iter()
                .map(|entry| entry.turn.id.as_str()),
        )
    }

    fn matches<'a>(
        &self,
        player: &str,
        root: &str,
        mut ancestors: impl Iterator<Item = &'a str>,
    ) -> bool {
        self.root_session_id == root
            && self.player_character == player
            && self
                .origin_head
                .as_deref()
                .is_none_or(|head| ancestors.any(|id| id == head))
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

struct PrewarmedWish {
    origin: WishOrigin,
    state: WishState,
    lifecycle: Option<PrewarmLifecycle>,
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
            lifecycle: Some(lifecycle),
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

    fn into_ready(self) -> (ReadyWish, Option<PrewarmLifecycle>) {
        match self.state {
            WishState::Ready(ready) => (*ready, self.lifecycle),
            WishState::Pending(_) => unreachable!("into_ready called before Ready"),
        }
    }
}

impl PrewarmSlot<PrewarmedWish> {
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
        Some(self.reserve())
    }

    pub(super) fn take_ready_or_keep_pending(
        &mut self,
        context: &crate::components::context::StoryContext,
        root_session_id: &str,
    ) -> Option<(ReadyWish, Option<PrewarmLifecycle>)> {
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
}

pub(super) type PrewarmOutputs = std::collections::BTreeMap<PlanningTask, PrewarmReceiver>;

enum PrewarmConclusion {
    Committed(String),
    Transferred,
    Discarded,
}
impl PrewarmConclusion {
    fn completion(&self) -> nekos_inference::AttemptCompletion<'_> {
        match self {
            Self::Committed(id) => nekos_inference::AttemptCompletion::TurnCommitted(id),
            Self::Transferred => nekos_inference::AttemptCompletion::ReadOnlyCompleted,
            Self::Discarded => nekos_inference::AttemptCompletion::Aborted,
        }
    }
}

pub(super) struct PrewarmLifecycle {
    conclusion: oneshot::Sender<PrewarmConclusion>,
    worker: PrewarmWorker,
}
impl PrewarmLifecycle {
    pub(super) async fn finish(self, turn: Option<&str>) {
        let _ = self
            .conclusion
            .send(turn.map_or(PrewarmConclusion::Discarded, |id| {
                PrewarmConclusion::Committed(id.into())
            }));
        if let Err(error) = self.worker.await {
            tracing::warn!(%error, "adopted prewarm worker failed to settle");
        }
    }
}

pub(super) struct PrewarmReceiver {
    pub(super) input: String,
    result: oneshot::Receiver<Result<PreparedOutput>>,
}

impl PrewarmReceiver {
    /// A failure predating adoption is a cache miss. A call taken over while
    /// in flight is now the foreground invocation and retains its own failure.
    pub(super) async fn adopt(mut self) -> Result<Option<PreparedOutput>> {
        use oneshot::error::TryRecvError;
        match self.result.try_recv() {
            Ok(result) => Ok(result.ok()),
            Err(TryRecvError::Closed) => Ok(None),
            Err(TryRecvError::Empty) => self
                .result
                .await
                .map_err(|_| {
                    anyhow::anyhow!("adopted prewarm worker stopped before reporting its result")
                })?
                .map(Some),
        }
    }
}

impl<W: StructuredClient + 'static, R: StructuredClient + 'static, P: StructuredClient + 'static>
    Orchestrator<W, R, P>
{
    /// Register every in-flight result before returning control to the input loop.
    pub async fn prewarm_world_recognition(
        self: &Arc<Self>,
        session_id: &str,
    ) -> Result<Option<PrewarmWorker>> {
        let owner = self.own_session(session_id)?;
        let Some(config) = &self.planner else {
            return Ok(None);
        };
        let ticket = self.prewarm.lock().recognition.reserve();
        let snapshot = self.session_snapshot(session_id).await?;
        let context = snapshot.story.clone();
        let boundary = context.session.boundary();
        if !self.prewarm.lock().recognition.prepare(ticket, &boundary) {
            return Ok(None);
        }
        if context.require_player().is_err() {
            return Ok(None);
        }
        let root = self.storage.root_session_id(session_id).await?;
        let seed = context.session.branch_sampling_key(&root);
        let planner = WorldPlanningSession::new(
            snapshot
                .planning
                .as_deref()
                .expect("enabled planner has loaded state")
                .clone(),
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
        let (conclusion, adopted) = oneshot::channel::<PrewarmConclusion>();
        if self.storage.boundary(session_id).await? != boundary {
            return Ok(None);
        }
        let shared_lease = lease.as_ref().map(Arc::downgrade);
        let entry_boundary = boundary.clone();
        let runtime = self.clone();
        let work = async move {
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
            let conclusion = if failure.is_none() && !cancelled {
                adopted.await.unwrap_or(PrewarmConclusion::Discarded)
            } else {
                PrewarmConclusion::Discarded
            };
            cleanup.finish(conclusion.completion()).await;
            if let Some(error) = failure {
                storage.fail_attempt(&id, &error).await?;
            } else if matches!(conclusion, PrewarmConclusion::Discarded) {
                storage.cancel_attempt(&id).await?;
            } else {
                storage.complete_read_only_attempt(&id).await?;
            }
            Ok(())
        };
        Ok(self
            .prewarm
            .lock()
            .recognition
            .start_worker(ticket, work, |worker| PrewarmedRecognitions {
                boundary: entry_boundary,
                outputs,
                lease: shared_lease,
                lifecycle: PrewarmLifecycle { conclusion, worker },
            }))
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
            let result = trace.capture(&task.request.name, result).await;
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
    ) -> Result<Option<PrewarmWorker>> {
        let owner = self.own_session(session_id)?;
        use crate::components::review::requests::{
            ReviewBaseClientRef, review_base_prewarm_targets,
        };
        let ticket = self.prewarm.lock().review.reserve();
        let snapshot = self.session_snapshot(session_id).await?;
        let context = snapshot.story.clone();
        if context.require_player().is_err() {
            return Ok(None);
        }
        let boundary = context.session.boundary();
        if !self.prewarm.lock().review.prepare(ticket, &boundary) {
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
        let Some(cancelled) = self.prewarm.lock().review.start(ticket, boundary) else {
            return Ok(None);
        };
        let runtime = self.clone();
        Ok(Some(spawn_worker(async move {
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
                runtime.prewarm.lock().review.failed(ticket);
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
    ) -> Result<Option<PrewarmWorker>> {
        let owner = self.own_session(session_id)?;
        let Some(rt) = self.clients.draft.runtime() else {
            return Ok(None);
        };
        if !rt.backend().supports_history_prewarm() {
            return Ok(None);
        }
        let ticket = self.prewarm.lock().writer.reserve();
        let snapshot = self.session_snapshot(session_id).await?;
        let context = snapshot.story.clone();
        if context.require_player().is_err() {
            return Ok(None);
        }
        let boundary = context.session.boundary();
        if !self.prewarm.lock().writer.prepare(ticket, &boundary) {
            return Ok(None);
        }
        let id = uuid::Uuid::now_v7().to_string();
        let turn = crate::components::context::TurnContext::new(&context, "", &id, &id);
        let writing = crate::components::writing::Writing {
            client: &self.clients.draft,
            history: &snapshot.writer_history,
            config: &self.writer,
        };
        let (request, logical_context) = writing.prewarm_draft_request(&turn)?;
        let Some(cancelled) = self.prewarm.lock().writer.start(ticket, boundary) else {
            return Ok(None);
        };
        let rt = rt.clone();
        let runtime = self.clone();
        Ok(Some(spawn_worker(async move {
            let _owner = owner;
            match rt
                .prewarm_history(request, &logical_context, cancelled)
                .await
            {
                Ok(true) => tracing::debug!("prewarmed writer draft history session"),
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(%error, "writer draft history prewarm failed");
                    runtime.prewarm.lock().writer.failed(ticket);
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
    ) -> Result<Option<PrewarmWorker>> {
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
        let snapshot = self.session_snapshot(session_id).await?;
        let context = snapshot.story.clone();
        let boundary = context.session.boundary();
        if context.require_player().is_err() {
            return Ok(None);
        }
        let root = self.storage.root_session_id(session_id).await?;
        let Some(ticket) = self
            .prewarm
            .lock()
            .wishes
            .reserve_if_needed(&context, &root)
        else {
            return Ok(None);
        };
        let seed = context.session.branch_sampling_key(&root);
        let origin = WishOrigin {
            root_session_id: root,
            origin_head: boundary.head.clone(),
            player_character: context.session.player_character.clone(),
        };
        let planner = WorldPlanningSession::new(
            snapshot
                .planning
                .as_deref()
                .expect("enabled planner has loaded state")
                .clone(),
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
        let (conclusion, mut adopted) = oneshot::channel::<PrewarmConclusion>();
        if self.storage.boundary(session_id).await? != boundary {
            return Ok(None);
        }
        let (publish, ready) = oneshot::channel();
        let runtime = self.clone();
        let work = async move {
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
                    if let Err(record_error) = trace
                        .record_context_limit_error(&plan.request.request.name, &err)
                        .await
                    {
                        tracing::error!(attempt_id = %id, error = %record_error, "failed to persist wish prewarm context limit diagnostic stage");
                    }
                    failure = Some(format!("{err:#}"));
                }
                CallOutcome::Finished(Ok(raw)) => {
                    let accepted: Result<ReadyWish> = async {
                        if matches!(raw.origin, OutputOrigin::Model) {
                            trace
                                .record_model_stage(
                                    &plan.request.request.name,
                                    client.backend_name(),
                                    client.model_name(),
                                    &raw.output,
                                )
                                .await?;
                        }
                        let ready = plan.accept(raw.output.value)?;
                        trace
                            .record_stage(
                                "drama_wish_seed",
                                "local",
                                "wish-seed-v1",
                                serde_json::to_string(&ready.seed_trace)?,
                                nekos_inference::types::ModelMetrics::default(),
                            )
                            .await?;
                        Ok(ready)
                    }
                    .await;
                    match accepted {
                        Ok(ready) => {
                            if publish.send(ready).is_ok() {
                                on_published(&id);
                            }
                        }
                        Err(err) => failure = Some(format!("{err:#}")),
                    }
                }
            }
            drop(runtime);
            let conclusion = if !cancelled && failure.is_none() {
                adopted.await.unwrap_or(PrewarmConclusion::Discarded)
            } else {
                PrewarmConclusion::Discarded
            };
            cleanup.finish(conclusion.completion()).await;
            if let Some(error) = failure {
                storage.fail_attempt(&id, &error).await?;
            } else if matches!(conclusion, PrewarmConclusion::Discarded) {
                storage.cancel_attempt(&id).await?;
            } else {
                storage.complete_read_only_attempt(&id).await?;
            }
            Ok(())
        };
        Ok(self
            .prewarm
            .lock()
            .wishes
            .start_worker(ticket, work, |worker| {
                PrewarmedWish::new(origin, ready, PrewarmLifecycle { conclusion, worker })
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nekos_contracts::persistence::Boundary;

    #[tokio::test]
    async fn an_error_after_recognition_takeover_is_returned_to_the_foreground() {
        let (sender, result) = oneshot::channel();
        let mut adopted = Box::pin(
            PrewarmReceiver {
                input: String::new(),
                result,
            }
            .adopt(),
        );
        assert!(adopted.as_mut().now_or_never().is_none());
        assert!(
            sender
                .send(Err(anyhow::anyhow!("in-flight failure")))
                .is_ok()
        );
        assert!(matches!(adopted.await, Err(error) if error.to_string() == "in-flight failure"));
    }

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
                worker: futures::future::ready(Ok(())).boxed().shared(),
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
        assert!(slot.install(new, || (new_entry, ())).is_some());

        assert!(!slot.prepare(old, &old_entry.boundary));
        assert!(slot.install(old, || (old_entry, ())).is_none());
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
        assert!(old.is_cancelled());
        let current = slot.start(next, boundary).unwrap();
        slot.failed(first);
        assert!(!current.is_cancelled());
        drop(slot.take());
        assert!(current.is_cancelled());
    }

    #[test]
    fn discarding_a_preparation_invalidates_its_ticket_on_the_same_boundary() {
        let mut slot = PrewarmSlot::<PrewarmedRecognitions>::default();
        let old = slot.reserve();
        let prepared = recognition_entry(1);
        assert!(slot.prepare(old, &prepared.boundary));
        assert!(slot.take().is_none());
        assert!(slot.install(old, || (prepared, ())).is_none());

        let retry = slot.reserve();
        let prepared = recognition_entry(1);
        assert!(slot.prepare(retry, &prepared.boundary));
        assert!(slot.install(retry, || (prepared, ())).is_some());
    }
}
