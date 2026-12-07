//! Speculative recognition calls, their durable diagnostics and handoff to a turn.
use super::{Orchestrator, trace::AttemptTrace};
use crate::Result;
use crate::components::planning::drama::wish::ReadyWish;
use crate::components::planning::prepared::{OutputOrigin, PlanningCallExecutor, PreparedOutput};
use crate::components::planning::{
    PlanningRequest, PlanningTask, ReadySetup, WorldPlanningSession,
};
use crate::components::review::requests::{ReviewBaseClientRef, review_base_prewarm_targets};
use futures::{FutureExt, StreamExt, stream::FuturesUnordered};
use nekos_contracts::persistence::Boundary;
use nekos_contracts::persistence::{AttemptKind, CheckedGenerationAttempt};
use nekos_inference::types::StructuredClient;
use std::sync::Arc;
pub(super) type ReviewGroups =
    std::collections::BTreeMap<ReviewBaseClientRef, nekos_inference::PrefixGroup>;
use tokio::sync::oneshot;
use tokio_util::sync::{CancellationToken, DropGuard};

#[derive(Debug, PartialEq, Eq)]
enum DedupScope {
    Shared(String),
    PrivateLane(String),
}

#[derive(Debug, PartialEq, Eq)]
struct PrefixGroupDedupKey {
    backend: &'static str,
    model: String,
    identity: String,
    scope: DedupScope,
    compaction: nekos_inference::CompactionPolicy,
    fixed: Vec<nekos_inference::types::ModelContent>,
    instructions: String,
    schema: serde_json::Value,
}

fn prefix_group_dedup_key(
    rt: &nekos_inference::Runtime,
    request: &nekos_inference::types::StructuredRequest,
    context: &nekos_inference::LogicalContext,
) -> Option<PrefixGroupDedupKey> {
    use nekos_inference::{CacheStrategy, PrefixScope};
    match rt.backend().cache_strategy() {
        CacheStrategy::ExplicitCrossSession(_) => {}
        CacheStrategy::SingleSessionOnly(_) => return None,
    }
    let scope = match &context.prefix_scope {
        PrefixScope::Shared(name) => DedupScope::Shared(name.clone()),
        PrefixScope::Private => DedupScope::PrivateLane(
            context
                .authority
                .as_ref()
                .map_or(request.name.as_str(), |a| a.lane.as_str())
                .to_owned(),
        ),
    };
    Some(PrefixGroupDedupKey {
        backend: rt.backend().name(),
        model: rt.backend().model().to_owned(),
        identity: rt.identity(),
        scope,
        compaction: context.compaction,
        fixed: context.fixed.clone(),
        instructions: request.instructions.clone(),
        schema: request.schema.clone(),
    })
}

fn merge_earliest_required_entry(
    current: &mut Option<String>,
    candidate: Option<&str>,
    history: &[nekos_inference::HistoryEntry],
) {
    let Some(candidate) = candidate else {
        return;
    };
    let Some(existing) = current.as_deref() else {
        *current = Some(candidate.to_owned());
        return;
    };
    if existing == candidate {
        return;
    }
    let existing_pos = history.iter().rposition(|entry| entry.id == existing);
    let candidate_pos = history.iter().rposition(|entry| entry.id == candidate);
    if match (existing_pos, candidate_pos) {
        (Some(e), Some(c)) => c < e,
        (None, Some(_)) => true,
        _ => false,
    } {
        *current = Some(candidate.to_owned());
    }
}

enum PendingGroupMember {
    Review(ReviewBaseClientRef),
    Background,
}

struct PendingPrefixGroup<'a> {
    key: PrefixGroupDedupKey,
    rt: &'a nekos_inference::Runtime,
    request: nekos_inference::types::StructuredRequest,
    context: nekos_inference::LogicalContext,
    members: Vec<PendingGroupMember>,
}

fn register_pending_prefix_group<'a>(
    pending: &mut Vec<PendingPrefixGroup<'a>>,
    key: PrefixGroupDedupKey,
    rt: &'a nekos_inference::Runtime,
    request: nekos_inference::types::StructuredRequest,
    context: nekos_inference::LogicalContext,
    member: PendingGroupMember,
) {
    if let Some(existing) = pending.iter_mut().find(|group| group.key == key) {
        merge_earliest_required_entry(
            &mut existing.context.required_from_entry_id,
            context.required_from_entry_id.as_deref(),
            &existing.context.history,
        );
        existing.request.logical_context = Some(existing.context.clone());
        existing.members.push(member);
    } else {
        pending.push(PendingPrefixGroup {
            key,
            rt,
            request,
            context,
            members: vec![member],
        });
    }
}

/// Generation completion can be observed independently of foreground settlement.
pub type PrewarmWorker =
    futures::future::Shared<futures::future::BoxFuture<'static, Result<(), Arc<crate::Error>>>>;

fn spawn_worker(
    session: &ForegroundSession,
    work: impl Future<Output = Result<()>> + Send + 'static,
) -> PrewarmWorker {
    let owner = session.lanes.clone();
    let task = session.tasks.spawn(async move {
        let _owner = owner;
        work.await
    });
    async move {
        task.await
            .map_err(crate::Error::from)
            .and_then(|result| result)
            .map_err(Arc::new)
    }
    .boxed()
    .shared()
}

pub struct ForegroundSession {
    pub(super) cache: super::session_cache::SessionStorageCache,
    pub(super) groups: ReviewGroups,
    pub(super) background_group: Option<nekos_inference::PrefixGroup>,
    tasks: tokio_util::task::TaskTracker,
    pub(super) lanes: nekos_inference::SessionLanes,
    group_boundary: Option<Boundary>,
    group_tasks: tokio_util::task::TaskTracker,
    recognition: Option<PrewarmedRecognitions>,
    wishes: Option<PrewarmedWish>,
    setups: Option<PrewarmedSetup>,
    review: Option<NativePrewarm>,
    writer: Option<NativePrewarm>,
}

impl ForegroundSession {
    pub fn claim(owner: Arc<nekos_storage::SessionOwner>) -> Result<Self> {
        Ok(Self {
            cache: super::session_cache::SessionStorageCache::default(),
            lanes: nekos_inference::SessionLanes::new(owner)?,
            groups: ReviewGroups::new(),
            background_group: None,
            tasks: tokio_util::task::TaskTracker::new(),
            group_boundary: None,
            group_tasks: tokio_util::task::TaskTracker::new(),
            recognition: None,
            wishes: None,
            setups: None,
            review: None,
            writer: None,
        })
    }
    pub fn owner(&self) -> &Arc<nekos_storage::SessionOwner> {
        self.lanes.owner()
    }
    pub(super) fn checked_owner(
        &self,
        storage: &nekos_storage::Storage,
    ) -> Result<Arc<nekos_storage::SessionOwner>> {
        self.owner().check(storage, self.session_id())?;
        Ok(self.owner().clone())
    }
    pub fn session_id(&self) -> &str {
        self.owner().session_id()
    }
    fn discard_prewarm(&mut self) {
        self.recognition.take();
        self.wishes.take();
        self.setups.take();
        self.groups.clear();
        self.background_group = None;
        self.group_boundary = None;
        self.review.take();
        self.writer.take();
    }
    pub async fn close(mut self) {
        self.drain_prewarm().await;
        self.lanes.close().await;
    }
    pub(super) async fn drain_prewarm(&mut self) {
        self.discard_prewarm();
        self.drain_groups().await;
        self.tasks.close();
        self.tasks.wait().await;
    }
    pub(super) async fn drain_groups(&mut self) {
        self.groups.clear();
        self.background_group = None;
        self.group_boundary = None;
        self.review.take();
        self.group_tasks.close();
        self.group_tasks.wait().await;
    }
    pub async fn transfer_wish(
        &mut self,
        target: &mut Self,
        storage: &nekos_storage::Storage,
    ) -> Result<()> {
        self.checked_owner(storage)?;
        target.checked_owner(storage)?;
        let Some(entry) = self.wishes.as_mut() else {
            return Ok(());
        };
        if entry.poll_state() == WishPoll::Ready {
            let session = storage.get_session(target.session_id()).await?;
            let root = storage.root_session_id(&session.id).await?;
            let compatible = if entry.origin.root_session_id != root
                || entry.origin.player_character != session.player_character
            {
                false
            } else if entry.origin.origin_head.is_none()
                || entry.origin.origin_head == session.last_turn_id
            {
                true
            } else {
                let history = storage
                    .history_from_head(session.last_turn_id, None)
                    .await?;
                entry.origin.matches(
                    &session.player_character,
                    &root,
                    history.iter().map(|t| t.id.as_str()),
                )
            };
            if compatible {
                let mut entry = self.wishes.take().expect("ready wish");
                if let Some(lifecycle) = entry.lifecycle.take() {
                    lifecycle.settle(PrewarmConclusion::Transferred).await;
                }
                target.wishes = Some(entry);
            }
        }
        Ok(())
    }
    pub(super) fn writer_worker(&mut self, boundary: &Boundary) -> Option<PrewarmWorker> {
        let writer = self.writer.as_ref()?;
        let worker = writer.worker.clone();
        if writer.boundary != *boundary {
            self.writer.take(); // Cancel obsolete history preparation, then drain before writing.
        }
        Some(worker)
    }
    pub(super) fn take_recognition(
        &mut self,
        boundary: &nekos_contracts::persistence::Boundary,
    ) -> Option<PrewarmedRecognitions> {
        self.recognition.take().filter(|e| e.boundary == *boundary)
    }
    pub(super) fn take_wish(
        &mut self,
        context: &crate::components::context::StoryContext,
        root: &str,
    ) -> Option<(ReadyWish, Option<PrewarmLifecycle>)> {
        let entry = self.wishes.as_mut()?;
        if entry.origin.is_compatible(context, root) {
            match entry.poll_state() {
                WishPoll::Ready => return self.wishes.take().map(PrewarmedWish::into_ready),
                WishPoll::Pending => return None,
                WishPoll::Closed => {}
            }
        }
        self.wishes.take();
        None
    }
    pub(super) fn take_setup(&mut self, boundary: &Boundary) -> Option<PrewarmedSetup> {
        self.setups
            .take()
            .filter(|entry| entry.boundary == *boundary)
    }
}
pub(super) struct PrewarmedRecognitions {
    boundary: nekos_contracts::persistence::Boundary,
    pub(super) outputs: PrewarmOutputs,
    pub(super) lifecycle: PrewarmLifecycle,
}
struct NativePrewarm {
    boundary: nekos_contracts::persistence::Boundary,
    worker: PrewarmWorker,
    _interest: DropGuard,
}
impl NativePrewarm {
    fn reusable(&self, boundary: &nekos_contracts::persistence::Boundary) -> bool {
        self.boundary == *boundary && !matches!(self.worker.clone().now_or_never(), Some(Err(_)))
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
        ancestors: impl DoubleEndedIterator<Item = &'a str>,
    ) -> bool {
        self.root_session_id == root
            && self.player_character == player
            && self
                .origin_head
                .as_deref()
                .is_none_or(|head| ancestors.rev().any(|id| id == head))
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

pub(super) type SetupReceiver = oneshot::Receiver<Result<ReadySetup>>;

pub(super) struct PrewarmedSetup {
    boundary: Boundary,
    pub(super) result: SetupReceiver,
    pub(super) lifecycle: PrewarmLifecycle,
}

pub(super) struct SubmittedRecognitions {
    pub(super) submitted_at: std::time::Instant,
    pub(super) outputs: PrewarmOutputs,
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

struct PrewarmAttempt {
    id: String,
    storage: nekos_storage::Storage,
    cleanup: nekos_inference::SessionReuseCleanupGuard,
    invalidate_lanes: Vec<&'static str>,
}

impl PrewarmAttempt {
    async fn deliver(
        self,
        failure: Option<String>,
        cancelled: bool,
        delivery: oneshot::Sender<PrewarmReceipt>,
        tasks: tokio_util::task::TaskTracker,
    ) -> Result<()> {
        if failure.is_some() || cancelled {
            return self.settle(PrewarmConclusion::Discarded, failure).await;
        }
        if let Err(mut receipt) = delivery.send(PrewarmReceipt {
            attempt: Some(self),
            cleanup_tasks: tasks,
            executor: tokio::runtime::Handle::current(),
        }) {
            receipt.settle(PrewarmConclusion::Discarded).await?;
        }
        Ok(())
    }
    async fn settle(self, conclusion: PrewarmConclusion, failure: Option<String>) -> Result<()> {
        if self.invalidate_lanes.is_empty() {
            self.cleanup.finish(conclusion.completion()).await;
        } else {
            let outcomes: Vec<_> = self
                .invalidate_lanes
                .iter()
                .map(|lane| nekos_inference::HistoryLaneOutcome::Invalidate { lane })
                .collect();
            self.cleanup
                .finish_with_history(conclusion.completion(), &outcomes)
                .await;
        }
        if let Some(error) = failure {
            self.storage.fail_attempt(&self.id, &error).await?;
        } else if matches!(conclusion, PrewarmConclusion::Discarded) {
            self.storage.cancel_attempt(&self.id).await?;
        } else {
            self.storage.complete_read_only_attempt(&self.id).await?;
        }
        Ok(())
    }
}

// Moving this value transfers the obligation to finish the durable attempt.
// A dropped receiver or cancelled foreground still schedules exactly one settlement.
struct PrewarmReceipt {
    executor: tokio::runtime::Handle,
    attempt: Option<PrewarmAttempt>,
    cleanup_tasks: tokio_util::task::TaskTracker,
}

impl PrewarmReceipt {
    fn settle(&mut self, conclusion: PrewarmConclusion) -> tokio::task::JoinHandle<()> {
        let attempt = self.attempt.take().expect("attempt settled once");
        self.cleanup_tasks.spawn_on(
            async move {
                if let Err(error) = attempt.settle(conclusion, None).await {
                    tracing::warn!(%error, "failed to settle prewarm attempt");
                }
            },
            &self.executor,
        )
    }
}

impl Drop for PrewarmReceipt {
    fn drop(&mut self) {
        if self.attempt.is_some() {
            self.settle(PrewarmConclusion::Discarded);
        }
    }
}

pub(super) struct PrewarmLifecycle {
    receipt: oneshot::Receiver<PrewarmReceipt>,
    tasks: tokio_util::task::TaskTracker,
    worker: PrewarmWorker,
}
impl PrewarmLifecycle {
    async fn settle(self, conclusion: PrewarmConclusion) {
        // Keep the selected outcome even if the caller leaves while delivery is pending.
        let settlement = self.tasks.spawn(async move {
            if let Ok(mut receipt) = self.receipt.await
                && let Err(error) = receipt.settle(conclusion).await
            {
                tracing::warn!(%error, "prewarm settlement task failed");
            }
            if let Err(error) = self.worker.await {
                tracing::warn!(%error, "prewarm worker failed");
            }
        });
        if let Err(error) = settlement.await {
            tracing::warn!(%error, "foreground prewarm settlement failed");
        }
    }

    pub(super) async fn finish(self, turn: Option<&str>) {
        self.settle(turn.map_or(PrewarmConclusion::Discarded, |id| {
            PrewarmConclusion::Committed(id.into())
        }))
        .await;
    }
}

pub(super) struct PrewarmReceiver {
    pub(super) input: String,
    result: oneshot::Receiver<RecognitionDelivery>,
}

struct RecognitionDelivery {
    published_at: std::time::Instant,
    result: Result<PreparedOutput>,
}

impl PrewarmReceiver {
    pub(super) async fn adopt(
        self,
        submitted_at: std::time::Instant,
    ) -> Result<Option<PreparedOutput>> {
        let delivery = self.result.await.map_err(|_| {
            anyhow::anyhow!("adopted prewarm worker stopped before reporting its result")
        })?;
        match delivery.result {
            Err(error)
                if delivery.published_at < submitted_at
                    && matches!(
                        error.downcast_ref::<nekos_inference::Error>(),
                        Some(nekos_inference::Error::RequestTimeout(_))
                    ) =>
            {
                tracing::debug!(%error, "retrying recognition that timed out before submission");
                Ok(None)
            }
            result => result.map(Some),
        }
    }
}

impl<W: StructuredClient, R: StructuredClient, P: StructuredClient> Orchestrator<W, R, P> {
    pub(super) async fn prepare_groups(
        &self,
        session: &mut ForegroundSession,
        context: &crate::components::context::StoryContext,
    ) -> Result<()> {
        let boundary = context.session.boundary();
        if session.group_boundary.as_ref() == Some(&boundary) {
            return Ok(());
        }
        session.drain_groups().await;
        let mut pending: Vec<PendingPrefixGroup<'_>> = Vec::new();
        for mut target in
            review_base_prewarm_targets(&self.review, context, &uuid::Uuid::now_v7().to_string())?
        {
            let client: &dyn StructuredClient = match &target.client {
                ReviewBaseClientRef::Audit(id) => &self.clients.audits[id],
                ReviewBaseClientRef::Verification => &self.clients.verification,
                ReviewBaseClientRef::RevisionContinuity => &self.clients.revision_continuity,
                ReviewBaseClientRef::Repetition => {
                    let Some(c) = self.clients.repetition.as_deref() else {
                        continue;
                    };
                    c
                }
                ReviewBaseClientRef::ExpressionTask(id) => {
                    let Some(c) = self.clients.expression_tasks.get(id).map(Box::as_ref) else {
                        continue;
                    };
                    c
                }
            };
            let Some(rt) = client.runtime() else {
                continue;
            };
            let Some(key) = prefix_group_dedup_key(rt, &target.request, &target.context) else {
                continue;
            };
            target.request.options = client.effective_options(target.request.options);
            register_pending_prefix_group(
                &mut pending,
                key,
                rt,
                target.request,
                target.context,
                PendingGroupMember::Review(target.client),
            );
        }
        if let Some(planner) = &self.planner
            && let Some((mut request, logical)) = planner
                .background_base_prewarm_target(context, &uuid::Uuid::now_v7().to_string())?
            && let Some(client) = self.clients.planning.get(&PlanningTask::Background)
            && let Some(rt) = client.runtime()
            && let Some(key) = prefix_group_dedup_key(rt, &request, &logical)
        {
            request.options = client.effective_options(request.options);
            register_pending_prefix_group(
                &mut pending,
                key,
                rt,
                request,
                logical,
                PendingGroupMember::Background,
            );
        }
        for group in pending {
            let prefix_group = group.rt.prefix_group(
                group.request,
                group.context,
                &session.lanes,
                &session.group_tasks,
            )?;
            for member in group.members {
                match member {
                    PendingGroupMember::Review(client) => {
                        session.groups.insert(client, prefix_group.clone());
                    }
                    PendingGroupMember::Background => {
                        session.background_group = Some(prefix_group.clone());
                    }
                }
            }
        }
        session.group_boundary = Some(boundary);
        Ok(())
    }
}
impl<W: StructuredClient + 'static, R: StructuredClient + 'static, P: StructuredClient + 'static>
    Orchestrator<W, R, P>
{
    /// Register every in-flight result before returning control to the input loop.
    pub async fn prewarm_world_recognition(
        self: &Arc<Self>,
        session: &mut ForegroundSession,
    ) -> Result<Option<PrewarmWorker>> {
        let owner = session.checked_owner(&self.storage)?;
        let session_id = owner.session_id();
        let Some(config) = &self.planner else {
            return Ok(None);
        };
        let snapshot = self.foreground_snapshot(session).await?;
        let context = snapshot.story.clone();
        let boundary = context.session.boundary();
        if session
            .recognition
            .as_ref()
            .is_some_and(|r| r.boundary == boundary)
        {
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
        let id = uuid::Uuid::now_v7().to_string();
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
        let (delivery, receipt) = oneshot::channel();
        let cleanup_tasks = session.tasks.clone();
        if self.storage.boundary(session_id).await? != boundary {
            return Ok(None);
        }
        let entry_boundary = boundary.clone();
        let runtime = self.clone();
        let lanes = session.lanes.clone();
        let work = async move {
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
                &lanes,
            );
            let (cancelled, failure) = runtime.run_prewarm_calls(jobs, &id, &lanes).await;
            let storage = runtime.storage.clone();
            drop(runtime);
            let attempt = PrewarmAttempt {
                id,
                storage,
                cleanup,
                invalidate_lanes: Vec::new(),
            };
            attempt
                .deliver(failure, cancelled, delivery, cleanup_tasks)
                .await
        };
        let worker = spawn_worker(session, work);
        session.recognition = Some(PrewarmedRecognitions {
            boundary: entry_boundary,
            outputs,
            lifecycle: PrewarmLifecycle {
                receipt,
                tasks: session.tasks.clone(),
                worker: worker.clone(),
            },
        });
        Ok(Some(worker))
    }
    async fn run_prewarm_calls(
        &self,
        jobs: Vec<(PlanningRequest, oneshot::Sender<RecognitionDelivery>)>,
        id: &str,
        lanes: &nekos_inference::SessionLanes,
    ) -> (bool, Option<String>) {
        let mut trace = AttemptTrace::new(&self.storage, id, id);
        let mut pending: FuturesUnordered<_> = jobs
            .into_iter()
            .map(|(task, mut sender)| {
                let client = &self.clients.planning[&task.task];
                async move {
                    let bound = super::clients::BoundClient::new(client, lanes);
                    let call = PlanningCallExecutor {
                        client: &bound,
                        storage: &self.storage,
                        protocol_correction: self
                            .planner
                            .as_ref()
                            .expect("recognition prewarm requires checked planning config")
                            .protocol_correction(),
                    };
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
        let mut failures = Vec::new();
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
                failures.push(format!("{error:#}"));
            }
            cancelled |= sender
                .send(RecognitionDelivery {
                    published_at: std::time::Instant::now(),
                    result,
                })
                .is_err();
        }
        (
            cancelled,
            (!failures.is_empty()).then(|| failures.join("\n")),
        )
    }

    pub async fn prewarm_review_bases(
        &self,
        session: &mut ForegroundSession,
    ) -> Result<Option<PrewarmWorker>> {
        session.checked_owner(&self.storage)?;
        let snapshot = self.foreground_snapshot(session).await?;
        if snapshot.story.require_player().is_err() {
            return Ok(None);
        }
        self.prepare_groups(session, &snapshot.story).await?;
        let boundary = snapshot.story.session.boundary();
        if (session.groups.is_empty() && session.background_group.is_none())
            || session
                .review
                .as_ref()
                .is_some_and(|w| w.reusable(&boundary))
        {
            return Ok(None);
        }
        let mut requests = FuturesUnordered::new();
        let mut seen = std::collections::BTreeSet::new();
        for group in session
            .groups
            .values()
            .chain(session.background_group.iter())
        {
            if seen.insert(group.key()) {
                let group = group.clone();
                requests.push(async move { group.warm().await });
            }
        }
        let cancelled = CancellationToken::new();
        let interest = cancelled.clone().drop_guard();
        let worker = spawn_worker(session, async move {
            let mut failure = None;
            while let Some(result) = tokio::select! {
                result = requests.next() => result,
                () = cancelled.cancelled() => None,
            } {
                if let Err(error) = result {
                    failure = Some(error);
                }
            }
            failure.map_or(Ok(()), |err| Err(err.into()))
        });
        session.review = Some(NativePrewarm {
            boundary,
            worker: worker.clone(),
            _interest: interest,
        });
        Ok(Some(worker))
    }

    /// Speculatively seed/advance the `writer_draft` native history session (`SingleSessionOnly`
    /// or `ExplicitCrossSession` with `supports_history_fork`) for the current committed boundary
    /// when not already warm. No-op when unsupported or already synced.
    pub async fn prewarm_writer_draft(
        self: &Arc<Self>,
        session: &mut ForegroundSession,
    ) -> Result<Option<PrewarmWorker>> {
        let owner = session.checked_owner(&self.storage)?;
        let Some(rt) = self.clients.draft.runtime() else {
            return Ok(None);
        };
        let supports_history_prewarm = match rt.backend().cache_strategy() {
            nekos_inference::CacheStrategy::SingleSessionOnly(_) => true,
            nekos_inference::CacheStrategy::ExplicitCrossSession(transport) => {
                transport.supports_history_fork()
            }
        };
        if !supports_history_prewarm {
            return Ok(None);
        }
        let snapshot = self.foreground_snapshot(session).await?;
        let context = snapshot.story.clone();
        if context.require_player().is_err() {
            return Ok(None);
        }
        let boundary = context.session.boundary();
        if session
            .writer
            .as_ref()
            .is_some_and(|w| w.reusable(&boundary))
        {
            return Ok(None);
        }
        let id = uuid::Uuid::now_v7().to_string();
        let turn = crate::components::context::TurnContext::new(&context, "", &id, &id);
        let writing = crate::components::writing::Writing {
            client: &self.clients.draft,
            history: &snapshot.writer_history,
            config: &self.writer,
        };
        let (mut request, logical_context) = writing.prewarm_draft_request(&turn)?;
        request.options = self.clients.draft.effective_options(request.options);
        let cancelled = CancellationToken::new();
        let interest = cancelled.clone().drop_guard();
        if let Some(previous) = session.writer.take() {
            let worker = previous.worker.clone();
            drop(previous);
            let _ = worker.await;
        }
        let rt = rt.with_session(&session.lanes);
        let worker = spawn_worker(session, async move {
            let _owner = owner;
            match rt
                .prewarm_history(request, &logical_context, cancelled)
                .await
            {
                Ok(true) => tracing::debug!("prewarmed writer draft history session"),
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(%error, "writer draft history prewarm failed");
                    return Err(error.into());
                }
            }
            Ok(())
        });
        session.writer = Some(NativePrewarm {
            boundary,
            worker: worker.clone(),
            _interest: interest,
        });
        Ok(Some(worker))
    }

    /// Generate one background dormant wish into a boundary-bound slot when idle pool needs refill.
    /// Publish once; the foreground owns settlement after delivery.
    pub async fn prewarm_wish_generation(
        self: &Arc<Self>,
        session: &mut ForegroundSession,
        on_published: impl FnOnce(&str) + Send + 'static,
    ) -> Result<Option<PrewarmWorker>> {
        let owner = session.checked_owner(&self.storage)?;
        let session_id = owner.session_id();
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
        let snapshot = self.foreground_snapshot(session).await?;
        let context = snapshot.story.clone();
        let boundary = context.session.boundary();
        if context.require_player().is_err() {
            return Ok(None);
        }
        let root = self.storage.root_session_id(session_id).await?;
        if let Some(entry) = session.wishes.as_mut()
            && entry.origin.is_compatible(&context, &root)
            && entry.poll_state() != WishPoll::Closed
        {
            return Ok(None);
        }
        session.wishes.take();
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
        let id = uuid::Uuid::now_v7().to_string();
        plan.request.bind(planner.context(), &id, &id)?;
        let (delivery, receipt) = oneshot::channel();
        let cleanup_tasks = session.tasks.clone();
        if self.storage.boundary(session_id).await? != boundary {
            return Ok(None);
        }
        let (mut publish, ready) = oneshot::channel();
        let runtime = self.clone();
        let lanes = session.lanes.clone();
        let work = async move {
            enum CallOutcome {
                Aborted,
                TimedOut,
                Finished(Box<Result<PreparedOutput>>),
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
                &lanes,
            );
            let mut trace = AttemptTrace::new(&runtime.storage, &id, &id);
            let storage = runtime.storage.clone();
            let bound = super::clients::BoundClient::new(client, &lanes);
            let call = PlanningCallExecutor {
                client: &bound,
                storage: &runtime.storage,
                protocol_correction: runtime
                    .planner
                    .as_ref()
                    .expect("wish prewarm requires checked planning config")
                    .protocol_correction(),
            };
            let outcome = tokio::select! {
                biased;
                () = publish.closed() => {
                    CallOutcome::Aborted
                }
                res = tokio::time::timeout(
                    std::time::Duration::from_secs(plan.timeout_seconds),
                    call.start(&plan.request),
                ) => match res {
                    Ok(inner) => CallOutcome::Finished(Box::new(inner)),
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
                CallOutcome::Finished(outcome) => match *outcome {
                    Err(err) => {
                        if let Err(record_error) = trace
                            .record_context_limit_error(&plan.request.request.name, &err)
                            .await
                        {
                            tracing::error!(attempt_id = %id, error = %record_error, "failed to persist wish prewarm context limit diagnostic stage");
                        }
                        failure = Some(format!("{err:#}"));
                    }
                    Ok(raw) => {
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
                                .record_local_stage(
                                    super::trace::LocalDiagnosticStage::DramaWishSeed,
                                    "wish-seed-v1",
                                    serde_json::to_string(&ready.seed_trace)?,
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
                },
            }
            drop(runtime);
            let attempt = PrewarmAttempt {
                id,
                storage,
                cleanup,
                invalidate_lanes: Vec::new(),
            };
            attempt
                .deliver(failure, cancelled, delivery, cleanup_tasks)
                .await
        };
        let worker = spawn_worker(session, work);
        session.wishes = Some(PrewarmedWish::new(
            origin,
            ready,
            PrewarmLifecycle {
                receipt,
                tasks: session.tasks.clone(),
                worker: worker.clone(),
            },
        ));
        Ok(Some(worker))
    }

    /// Scan the latest committed turn for optional setup hooks in idle prewarm while hook pool has capacity.
    pub async fn prewarm_setups(
        self: &Arc<Self>,
        session: &mut ForegroundSession,
        on_published: impl FnOnce(&str) + Send + 'static,
    ) -> Result<Option<PrewarmWorker>> {
        let owner = session.checked_owner(&self.storage)?;
        let session_id = owner.session_id();
        let Some(config) = &self.planner else {
            return Ok(None);
        };
        if config.drama().is_none() || !self.clients.planning.contains_key(&PlanningTask::Setups) {
            return Ok(None);
        }
        let snapshot = self.foreground_snapshot(session).await?;
        let context = snapshot.story.clone();
        let boundary = context.session.boundary();
        if context.require_player().is_err() || context.transcript.is_empty() {
            return Ok(None);
        }
        if session
            .setups
            .as_ref()
            .is_some_and(|entry| entry.boundary == boundary)
        {
            return Ok(None);
        }
        session.setups.take();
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
        let Some(mut plan) = planner.setup_generation_plan()? else {
            return Ok(None);
        };
        let id = uuid::Uuid::now_v7().to_string();
        plan.request.bind(planner.context(), &id, &id)?;
        let (delivery, receipt) = oneshot::channel();
        let cleanup_tasks = session.tasks.clone();
        if self.storage.boundary(session_id).await? != boundary {
            return Ok(None);
        }
        let (mut publish, ready) = oneshot::channel();
        let runtime = self.clone();
        let lanes = session.lanes.clone();
        let attempt_boundary = boundary.clone();
        let work = async move {
            runtime
                .storage
                .start_attempt(CheckedGenerationAttempt::running(
                    id.clone(),
                    attempt_boundary.session_id,
                    id.clone(),
                    attempt_boundary.head,
                    AttemptKind::Prewarm,
                ))
                .await?;
            let client = &runtime.clients.planning[&PlanningTask::Setups];
            let cleanup = nekos_inference::SessionReuseCleanupGuard::new(
                client.runtime().into_iter().cloned().collect(),
                id.clone(),
                &lanes,
            );
            let mut trace = AttemptTrace::new(&runtime.storage, &id, &id);
            let storage = runtime.storage.clone();
            let bound = super::clients::BoundClient::new(client, &lanes);
            let call = PlanningCallExecutor {
                client: &bound,
                storage: &runtime.storage,
                protocol_correction: runtime
                    .planner
                    .as_ref()
                    .expect("setup prewarm requires checked planning config")
                    .protocol_correction(),
            };
            let mut events = Vec::new();
            let outcome = tokio::select! {
                biased;
                () = publish.closed() => None,
                result = tokio::time::timeout(
                    std::time::Duration::from_secs(plan.timeout_seconds),
                    call.execute(&plan.request, &mut events, |raw| plan.accept_checked(raw)),
                ) => Some(match result {
                    Ok(result) => result,
                    Err(_) => Err(nekos_inference::Error::RequestTimeout(format!(
                        "{} exceeded {}s", plan.request.request.name, plan.timeout_seconds
                    )).into()),
                }),
            };
            let cancelled = outcome.is_none();
            let recorded = super::planning::record_events(client, events, &mut trace).await;
            let result = trace
                .capture(
                    &plan.request.request.name,
                    recorded.and_then(|()| outcome.transpose()),
                )
                .await;
            let (failure, invalidate_lanes) = match result {
                Ok(Some(setup)) => {
                    let invalidate_lanes = if setup.is_empty() {
                        tracing::debug!(
                            attempt_id = %id,
                            scanned_turn = setup.scanned_turn,
                            lane = PlanningTask::Setups.label(),
                            "invalidating setup conversation after empty proposal result"
                        );
                        vec![PlanningTask::Setups.label()]
                    } else {
                        Vec::new()
                    };
                    if publish.send(Ok(setup)).is_ok() {
                        on_published(&id);
                    }
                    (None, invalidate_lanes)
                }
                Ok(None) => (None, Vec::new()),
                Err(err) => {
                    let failure = format!("{err:#}");
                    let _ = publish.send(Err(err));
                    (Some(failure), Vec::new())
                }
            };
            drop(runtime);
            let attempt = PrewarmAttempt {
                id,
                storage,
                cleanup,
                invalidate_lanes,
            };
            attempt
                .deliver(failure, cancelled, delivery, cleanup_tasks)
                .await
        };
        let worker = spawn_worker(session, work);
        session.setups = Some(PrewarmedSetup {
            boundary,
            result: ready,
            lifecycle: PrewarmLifecycle {
                receipt,
                tasks: session.tasks.clone(),
                worker: worker.clone(),
            },
        });
        Ok(Some(worker))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_error_after_recognition_takeover_is_returned_to_the_foreground() {
        let (sender, result) = oneshot::channel();
        let mut adopted = Box::pin(
            PrewarmReceiver {
                input: String::new(),
                result,
            }
            .adopt(std::time::Instant::now()),
        );
        assert!(adopted.as_mut().now_or_never().is_none());
        assert!(
            sender
                .send(RecognitionDelivery {
                    published_at: std::time::Instant::now(),
                    result: Err(
                        nekos_inference::Error::RequestTimeout("in-flight failure".into()).into()
                    )
                })
                .is_ok()
        );
        assert!(
            matches!(adopted.await, Err(error) if matches!(error.downcast_ref::<nekos_inference::Error>(), Some(nekos_inference::Error::RequestTimeout(_))))
        );
    }

    #[test]
    fn merge_earliest_required_entry_keeps_earliest_pin_across_members() {
        let history = vec![
            nekos_inference::HistoryEntry::user_text("t1", "first"),
            nekos_inference::HistoryEntry::user_text("t2", "second"),
            nekos_inference::HistoryEntry::user_text("t3", "third"),
            nekos_inference::HistoryEntry::user_text("t4", "fourth"),
        ];
        let mut required = None;
        merge_earliest_required_entry(&mut required, Some("t3"), &history);
        assert_eq!(required.as_deref(), Some("t3"));
        merge_earliest_required_entry(&mut required, None, &history);
        assert_eq!(required.as_deref(), Some("t3"));
        merge_earliest_required_entry(&mut required, Some("t4"), &history);
        assert_eq!(required.as_deref(), Some("t3"));
        merge_earliest_required_entry(&mut required, Some("t2"), &history);
        assert_eq!(required.as_deref(), Some("t2"));
        merge_earliest_required_entry(&mut required, Some("missing"), &history);
        assert_eq!(required.as_deref(), Some("t2"));
        let mut missing_first = Some("missing".to_owned());
        merge_earliest_required_entry(&mut missing_first, Some("t4"), &history);
        assert_eq!(missing_first.as_deref(), Some("t4"));
    }

    #[tokio::test]
    async fn prefix_group_dedup_key_ignores_required_from_and_compares_fixed_directly() {
        use nekos_inference::{
            Authority, Backend, BackendFuture, BackendResponse, BaseSyncInput, CacheStrategy,
            CompactionPolicy, ContextLimitPolicy, HistoryEntry, IncrementalForkTransport,
            LogicalContext, PrefixScope, Runtime, SessionEvents, SessionPolicy,
            types::{
                CallOptions, Invocation, ModelContent, ModelOutput, OptionsChecked,
                StructuredRequest,
            },
        };
        use serde_json::{Value, json};

        struct DummyForkBackend;
        impl IncrementalForkTransport for DummyForkBackend {
            fn sync_base_thread<'a>(
                &'a self,
                _: &'a Invocation<OptionsChecked>,
                _: Option<&'a str>,
                _: &'a BaseSyncInput,
                _: &'a mut dyn SessionEvents,
            ) -> BackendFuture<'a, ModelOutput<Value, String>> {
                unreachable!()
            }
            fn create_ephemeral_fork<'a>(
                &'a self,
                _: &'a Invocation<OptionsChecked>,
                _: &'a str,
            ) -> BackendFuture<'a, String> {
                unreachable!()
            }
            fn generate_ephemeral_fork<'a>(
                &'a self,
                _: &'a Invocation<OptionsChecked>,
                _: &'a str,
                _: &'a str,
            ) -> BackendFuture<'a, BackendResponse> {
                unreachable!()
            }
            fn generate_linear<'a>(
                &'a self,
                _: &'a Invocation<OptionsChecked>,
                _: &'a LogicalContext,
                _: Option<&'a str>,
                _: &'a [HistoryEntry],
                _: &'a mut dyn SessionEvents,
            ) -> BackendFuture<'a, BackendResponse> {
                unreachable!()
            }
        }
        impl Backend for DummyForkBackend {
            fn cache_strategy(&self) -> CacheStrategy<'_> {
                CacheStrategy::ExplicitCrossSession(self)
            }
            fn name(&self) -> &'static str {
                "dummy-fork"
            }
            fn model(&self) -> &'static str {
                "dummy-model"
            }
            fn identity(&self) -> String {
                "dummy-identity".into()
            }
            fn policy(&self) -> SessionPolicy {
                SessionPolicy::new(ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap())
            }
        }

        let storage = nekos_storage::Storage::open_in_memory().await.unwrap();
        let rt = Runtime::new(Arc::new(DummyForkBackend), storage);
        let request = StructuredRequest {
            logical_context: None,
            name: "audit".into(),
            instructions: "shared instructions".into(),
            input: "".into(),
            schema: json!({"type": "object", "properties": {"ok": {"type": "boolean"}}}),
            options: CallOptions::default(),
        };
        let authority = Authority {
            session_id: "s1".into(),
            lane: "audit:a".into(),
            context_revision: 0,
            parent_turn_id: None,
            attempt_id: None,
            request_id: "r1".into(),
            committed_turn_ids: vec!["t1".into(), "t2".into()],
        };
        let mut ctx_a = LogicalContext::snapshot("".into(), Some(authority));
        ctx_a.prefix_scope = PrefixScope::Shared("review_full".into());
        ctx_a.compaction = CompactionPolicy::compact(40_000, 4).unwrap();
        ctx_a.fixed = vec![ModelContent::user_text("scene-a")];
        ctx_a.history = vec![
            HistoryEntry::user_text("t1", "first"),
            HistoryEntry::user_text("t2", "second"),
        ];
        ctx_a.required_from_entry_id = Some("t1".into());

        let mut ctx_b = ctx_a.clone();
        ctx_b.required_from_entry_id = Some("t2".into());

        let key_a = prefix_group_dedup_key(&rt, &request, &ctx_a).unwrap();
        let key_b = prefix_group_dedup_key(&rt, &request, &ctx_b).unwrap();
        assert_eq!(
            key_a, key_b,
            "different required_from_entry_id must deduplicate to the same fork base key"
        );

        let mut ctx_c = ctx_a.clone();
        ctx_c.fixed = vec![ModelContent::user_text("scene-b")];
        let key_c = prefix_group_dedup_key(&rt, &request, &ctx_c).unwrap();
        assert_ne!(
            key_a, key_c,
            "distinct fixed context must not share a prefix group"
        );
    }

    #[test]
    fn wish_origin_matches_checks_ancestors_from_tail() {
        let origin = WishOrigin {
            root_session_id: "root-1".into(),
            origin_head: Some("t3".into()),
            player_character: "嘉祥".into(),
        };
        let chain = ["t1", "t2", "t3", "t4"];
        assert!(origin.matches("嘉祥", "root-1", chain.iter().copied()));
        assert!(!origin.matches("时雨", "root-1", chain.iter().copied()));
        assert!(!origin.matches("嘉祥", "root-2", chain.iter().copied()));
        assert!(!origin.matches("嘉祥", "root-1", ["t1", "t2"].iter().copied()));

        let initial_origin = WishOrigin {
            root_session_id: "root-1".into(),
            origin_head: None,
            player_character: "嘉祥".into(),
        };
        assert!(initial_origin.matches("嘉祥", "root-1", std::iter::empty()));
    }
}
