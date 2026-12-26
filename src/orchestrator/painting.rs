//! Background work has one scheduling owner. Gameplay only sends committed
//! requests. Neither image completion nor cancellation can change the head.
use super::{AttemptTrace, LocalDiagnosticStage};
use crate::{
    Result,
    components::adv::{
        Cache, CacheSnapshot, Checked, ImageLease, ImageReference, Job, Painting, Policy, Timeline,
    },
};
use futures::future::{BoxFuture, OptionFuture};
use nekos_contracts::persistence::{AttemptKind, CheckedGenerationAttempt};
use nekos_inference::{backends::codex_app_server::images::ImageClient, types::ModelOutput};
use nekos_storage::{SessionOwner, Storage};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    task::JoinSet,
    time::Instant,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ImageState {
    Queued,
    Generating,
    AnotherProcess,
    Ready,
    Limited,
    ReferenceUnavailable,
    Failed,
    Cancelled,
}
impl ImageState {
    pub fn description(self) -> &'static str {
        match self {
            Self::Queued => "排队中",
            Self::AnotherProcess => "其他进程正在处理",
            Self::Generating => "生成中",
            Self::Ready => "已有图片",
            Self::Limited => "超出预算或队列容量",
            Self::ReferenceUnavailable => "底图不可用，待底图就绪后重试",
            Self::Failed => "出图失败",
            Self::Cancelled => "已取消",
        }
    }
    fn active(self) -> bool {
        matches!(self, Self::Queued | Self::Generating)
    }
}
type States = BTreeMap<Uuid, ImageState>;

// The queue watch is process-local. Other writers share only the file lease
// and the atomically published PNG. Never occupy a painting slot to observe it.
const CACHE_RECHECK: Duration = Duration::from_secs(1);
const IDLE_RECHECK_MAX: Duration = Duration::from_secs(16);

async fn scan_cache(cache: Cache, ids: BTreeSet<Uuid>) -> Result<CacheSnapshot> {
    Ok(tokio::task::spawn_blocking(move || {
        cache.snapshot(ids).unwrap_or_else(|error| {
            tracing::warn!(%error, "ADV cache unavailable");
            CacheSnapshot::default()
        })
    })
    .await?)
}

#[derive(Clone)]
pub struct ImageAccess {
    cache: Option<Cache>,
    states: Option<watch::Receiver<States>>,
    predictions: bool,
    wait: Duration,
}

// Authorization and notifications share the same fixed branch snapshot.
pub struct BranchImages {
    access: ImageAccess,
    allowed: BTreeSet<Uuid>,
    files: CacheSnapshot,
    pending: BTreeSet<Uuid>,
    handoff: BTreeSet<Uuid>,
    recheck_delay: Duration,
    scan_epoch: u64,
    recheck: Option<BoxFuture<'static, (u64, Result<CacheSnapshot>)>>,
}

impl BranchImages {
    // Return only a single read bound to the checked ID, never a cache handle.
    pub fn read(
        &self,
        id: Uuid,
    ) -> Option<impl Future<Output = Result<Option<Vec<u8>>>> + Send + use<>> {
        self.allowed
            .contains(&id)
            .then(|| self.access.clone().read(id))
    }

    pub fn ready(&self) -> impl DoubleEndedIterator<Item = Uuid> + '_ {
        self.files.ready.iter().copied()
    }

    pub fn pending(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.pending.iter().copied()
    }

    // A completed local job can race a disk scan. Never clear its ready
    // flag when merging an older scan, or announce it a second time.
    fn refresh(&mut self, scan: Option<CacheSnapshot>) -> bool {
        let count = self.files.ready.len();
        let checked_disk = scan.is_some();
        if let Some(scan) = scan {
            self.files.ready.extend(scan.ready);
            self.files.busy = scan.busy;
            self.handoff.clear();
        }
        let current = self
            .access
            .states
            .as_mut()
            .map(watch::Receiver::borrow_and_update);
        let mut changed = false;
        let mut entered_handoff = false;
        for id in &self.allowed {
            let state = current.as_ref().and_then(|map| map.get(id)).copied();
            if state == Some(ImageState::Ready) {
                self.files.ready.insert(*id);
            }
            let active = state.is_some_and(ImageState::active) || self.files.busy.contains(id);
            // When a queued job loses its lease, keep the existing waiting
            // node until a disk scan started after the handoff resolves it.
            let handoff = !checked_disk
                && !active
                && !self.files.ready.contains(id)
                && state == Some(ImageState::AnotherProcess)
                && self.pending.contains(id);
            if handoff {
                entered_handoff |= self.handoff.insert(*id);
            } else {
                self.handoff.remove(id);
            }
            if (active || handoff) && !self.files.ready.contains(id) {
                changed |= self.pending.insert(*id);
            } else {
                changed |= self.pending.remove(id);
            }
        }
        if entered_handoff {
            self.scan_epoch = self.scan_epoch.wrapping_add(1);
            self.recheck = None;
            self.recheck_delay = CACHE_RECHECK;
        }
        let notified = changed || self.files.ready.len() != count;
        if self.files.ready.len() == self.allowed.len() {
            self.recheck = None;
            self.recheck_delay = CACHE_RECHECK;
        } else if !self.pending.is_empty() || notified {
            if self.recheck_delay > CACHE_RECHECK {
                self.recheck = None;
            }
            self.recheck_delay = CACHE_RECHECK;
        } else if checked_disk {
            self.recheck_delay = (self.recheck_delay.saturating_mul(2)).min(IDLE_RECHECK_MAX);
        }
        notified
    }

    pub async fn wait_for_images(&mut self) {
        loop {
            // The controller repeatedly drops this wait in select! while
            // handling requests. Keep both the timer and in-flight scan.
            if self.recheck.is_none()
                && self.files.ready.len() < self.allowed.len()
                && let Some(cache) = self.access.cache.clone()
            {
                let ids = self
                    .allowed
                    .difference(&self.files.ready)
                    .copied()
                    .collect();
                let epoch = self.scan_epoch;
                let delay = tokio::time::sleep(self.recheck_delay);
                self.recheck = Some(Box::pin(async move {
                    delay.await;
                    (epoch, scan_cache(cache, ids).await)
                }));
            }
            let scan = tokio::select! {
                Some(result) = OptionFuture::from(self.access.states.as_mut().map(watch::Receiver::changed)) => {
                    if result.is_err() {
                        self.access.states = None;
                    }
                    None
                }
                Some((epoch, result)) = OptionFuture::from(self.recheck.as_mut()) => {
                    self.recheck = None;
                    if epoch != self.scan_epoch {
                        continue;
                    }
                    match result {
                        Ok(scan) => Some(scan),
                        Err(error) => {
                            tracing::warn!(%error, "ADV cache refresh failed");
                            continue;
                        }
                    }
                }
                else => std::future::pending().await,
            };
            if self.refresh(scan) {
                return;
            }
        }
    }
}

impl ImageAccess {
    pub(super) fn new(storage: &Storage, queue: Option<&Queue>) -> Self {
        Self {
            cache: Cache::for_database(storage.path()),
            states: queue.map(|q| q.states.clone()),
            predictions: queue.is_some_and(|q| q.worker.settings.policy().predict()),
            wait: queue.map_or(Duration::ZERO, |q| {
                Duration::from_secs(q.worker.settings.policy().wait_seconds().get())
            }),
        }
    }
    pub async fn for_branch(self, timeline: &Timeline) -> Result<BranchImages> {
        let allowed: BTreeSet<_> = timeline.image_ids(self.predictions).collect();
        let files = if let Some(cache) = self.cache.clone().filter(|_| !allowed.is_empty()) {
            scan_cache(cache, allowed.clone()).await?
        } else {
            CacheSnapshot::default()
        };
        let mut images = BranchImages {
            access: self,
            allowed,
            files,
            pending: BTreeSet::new(),
            handoff: BTreeSet::new(),
            recheck_delay: CACHE_RECHECK,
            scan_epoch: 0,
            recheck: None,
        };
        // Include jobs that started or finished during the disk scan.
        images.refresh(None);
        Ok(images)
    }
    async fn read(mut self, id: Uuid) -> Result<Option<Vec<u8>>> {
        let Some(cache) = self.cache else {
            return Ok(None);
        };
        if let Some(states) = &mut self.states {
            let _ = tokio::time::timeout(
                self.wait,
                states.wait_for(|map| !map.get(&id).is_some_and(|s| s.active())),
            )
            .await;
        }
        tokio::task::spawn_blocking(move || cache.read(id)).await?
    }
    pub async fn state(&self, id: Uuid) -> ImageState {
        let state = self
            .states
            .as_ref()
            .and_then(|s| s.borrow().get(&id).copied());
        if let Some(active) = state.filter(|s| s.active()) {
            return active;
        }
        // A missed claim is a historical event. Recheck the lease for
        // diagnostics as well, including branches with no local job.
        let missing = state
            .filter(|s| !matches!(s, ImageState::Ready | ImageState::AnotherProcess))
            .unwrap_or(ImageState::Failed);
        let Some(cache) = self.cache.clone() else {
            return missing;
        };
        tokio::task::spawn_blocking(move || {
            if let Ok(files) = cache.snapshot([id]) {
                if files.busy.contains(&id) {
                    return ImageState::AnotherProcess;
                }
                if files.ready.contains(&id) && cache.read(id).is_ok_and(|v| v.is_some()) {
                    return ImageState::Ready;
                }
            }
            missing
        })
        .await
        .unwrap_or(missing)
    }
}

struct Request {
    owner: Arc<SessionOwner>,
    retry: bool,
    head: String,
    job: Job,
    external: Option<ReferenceWait>,
}

struct ReferenceWait {
    recheck: Instant,
    deadline: Instant,
}

impl Request {
    fn dependency(&self) -> Option<Uuid> {
        match self.job.reference() {
            Some(ImageReference::Local(id)) => Some(*id),
            _ => None,
        }
    }
}
enum Command {
    Enqueue(Vec<Request>, oneshot::Sender<()>),
    Release(String, oneshot::Sender<()>),
    Shutdown(oneshot::Sender<()>),
}

struct Worker {
    settings: Arc<Painting<Checked>>,
    client: ImageClient,
    storage: Storage,
    cache: Cache,
    status: watch::Sender<States>,
}
pub(super) struct Queue {
    worker: Arc<Worker>,
    leases: watch::Sender<BTreeMap<String, std::sync::Weak<SessionOwner>>>,
    commands: OnceLock<mpsc::Sender<Command>>,
    states: watch::Receiver<States>,
}

impl Queue {
    pub(super) fn new(
        storage: Storage,
        settings: Arc<Painting<Checked>>,
        client: ImageClient,
    ) -> Result<Self> {
        let cache = Cache::for_database(storage.path())
            .ok_or_else(|| anyhow::anyhow!("出图需要文件存档"))?;
        let (publisher, states) = watch::channel(States::new());
        Ok(Self {
            worker: Arc::new(Worker {
                settings,
                client,
                storage,
                cache,
                status: publisher,
            }),
            leases: watch::channel(BTreeMap::new()).0,
            commands: OnceLock::new(),
            states,
        })
    }
    pub(super) fn owner(&self, session: &str) -> Option<Arc<SessionOwner>> {
        self.leases.borrow().get(session)?.upgrade()
    }
    pub(super) async fn submit(
        &self,
        owner: &Arc<SessionOwner>,
        head: &str,
        jobs: Vec<Job>,
        retry: bool,
    ) {
        if jobs.is_empty() {
            return;
        }
        let sender = self.commands.get_or_init(|| {
            let (tx, rx) = mpsc::channel(self.worker.settings.policy().capacity().get());
            tokio::spawn(self.worker.clone().run(rx));
            tx
        });
        self.leases.send_modify(|leases| {
            leases.retain(|_, weak| weak.strong_count() > 0);
            leases.insert(owner.session_id().into(), Arc::downgrade(owner));
        });
        let entries = jobs
            .into_iter()
            .map(|job| Request {
                owner: owner.clone(),
                retry,
                head: head.into(),
                job,
                external: None,
            })
            .collect();
        let (accepted, ack) = oneshot::channel();
        if sender
            .send(Command::Enqueue(entries, accepted))
            .await
            .is_err()
            || ack.await.is_err()
        {
            tracing::warn!("image queue closed");
        }
    }
    pub(super) async fn stop(&self, session: Option<&str>) {
        if let Some(sender) = self.commands.get() {
            let (tx, rx) = oneshot::channel();
            let command = if let Some(id) = session {
                Command::Release(id.into(), tx)
            } else {
                Command::Shutdown(tx)
            };
            if sender.send(command).await.is_ok() {
                let _ = rx.await;
            }
        }
    }
}

enum Permit {
    CheckingCache,
    Waiting(oneshot::Sender<bool>),
    Decided,
}

struct Running {
    session: String,
    stop: CancellationToken,
    forecast: bool,
    permit: Permit,
    deferred_upgrade: Option<Request>,
}

struct Scheduler {
    pending: VecDeque<Request>,
    running: BTreeMap<Uuid, Running>,
    spent: usize,
    forecasts: usize,
}
impl Scheduler {
    // Pending forecasts needed by an arrival keep their forecast budget,
    // but take precedence over unrelated forecasts, including on eviction.
    fn dependencies(&self, incoming: Option<&Request>) -> BTreeSet<Uuid> {
        let parents = self
            .pending
            .iter()
            .filter_map(|r| r.dependency().map(|id| (r.job.id(), id)))
            .collect::<BTreeMap<_, _>>();
        let mut required = BTreeSet::new();
        for req in self
            .pending
            .iter()
            .chain(incoming)
            .filter(|r| !r.job.predicted())
        {
            let mut parent = req.dependency();
            while let Some(id) = parent
                && required.insert(id)
            {
                parent = parents.get(&id).copied();
            }
        }
        required
    }

    fn enqueue(&mut self, mut req: Request, policy: &Policy<Checked>, status: &mut States) {
        let id = req.job.id();
        if let Some(running) = self.running.get_mut(&id) {
            if !req.job.predicted()
                && !running.stop.is_cancelled()
                && running.session == req.owner.session_id()
                && (running.forecast || req.retry)
                && running
                    .deferred_upgrade
                    .as_ref()
                    .is_none_or(|prev| !prev.retry)
            {
                running.deferred_upgrade = Some(req);
            }
            return;
        }
        if !req.retry
            && matches!(
                status.get(&id),
                Some(ImageState::Ready | ImageState::Failed)
            )
        {
            return;
        }
        if let Some(index) = self.pending.iter().position(|r| r.job.id() == id) {
            if !req.job.predicted() && !self.pending[index].retry {
                req.external = self.pending[index].external.take();
                self.pending[index] = req;
            }
            return;
        }
        if self.pending.len() >= policy.capacity().get() {
            // Do not evict a queued base to make room for its own variation.
            let dependencies = self.dependencies(Some(&req));
            if !req.job.predicted()
                && let Some(index) = self
                    .pending
                    .iter()
                    .rposition(|r| r.job.predicted() && !dependencies.contains(&r.job.id()))
            {
                let old = self.pending.remove(index).unwrap();
                status.insert(old.job.id(), ImageState::Limited);
            } else {
                status.insert(id, ImageState::Limited);
                return;
            }
        }
        status.insert(id, ImageState::Queued);
        self.pending.push_back(req);
    }
    fn next(&mut self, status: &States, now: Instant) -> Option<Request> {
        // A local producer may be a prediction further back in this queue.
        // Leave dependents pending even at concurrency one. References are
        // checked against previous commits, so these edges are acyclic.
        let needed = self.dependencies(None);
        let (index, _) = self
            .pending
            .iter()
            .enumerate()
            .filter(|(_, req)| {
                !req.dependency()
                    .and_then(|id| status.get(&id))
                    .is_some_and(|s| s.active())
                    && req.external.as_ref().is_none_or(|wait| wait.recheck <= now)
            })
            .min_by_key(|(_, req)| (req.job.predicted(), !needed.contains(&req.job.id())))?;
        self.pending.remove(index)
    }

    fn defer_external(
        &mut self,
        mut req: Request,
        policy: &Policy<Checked>,
        status: &mut States,
        now: Instant,
    ) {
        let deadline = req.external.as_ref().map_or_else(
            || now + Duration::from_secs(policy.timeout_seconds().get()),
            |wait| wait.deadline,
        );
        if now >= deadline {
            tracing::warn!(id = %req.job.id(), "ADV reference wait timed out");
            status.insert(req.job.id(), ImageState::ReferenceUnavailable);
            return;
        }
        req.external = Some(ReferenceWait {
            recheck: (now + CACHE_RECHECK).min(deadline),
            deadline,
        });
        self.enqueue(req, policy, status);
    }

    fn requeue_waiting(
        &mut self,
        mut req: Request,
        running: Running,
        policy: &Policy<Checked>,
        status: &mut States,
        now: Instant,
    ) {
        if running.stop.is_cancelled() {
            status.insert(req.job.id(), ImageState::Cancelled);
            return;
        }
        if let Some(mut upgraded) = running.deferred_upgrade
            && !upgraded.job.predicted()
            && (!req.retry || upgraded.retry)
        {
            upgraded.external = req.external.take();
            req = upgraded;
        }
        self.defer_external(req, policy, status, now);
    }

    fn grant_permits(&mut self, policy: &Policy<Checked>) {
        // Cache checks run in parallel. Keep a slot for each arrival until we
        // know whether it needs an attempt. A hit or a lost lease never spends it.
        let checking = self
            .running
            .values()
            .filter(|job| {
                !job.forecast
                    && !job.stop.is_cancelled()
                    && matches!(job.permit, Permit::CheckingCache)
            })
            .count();
        for (forecast, reserve) in [(false, 0), (true, checking)] {
            for job in self
                .running
                .values_mut()
                .filter(|job| job.forecast == forecast)
            {
                if !matches!(job.permit, Permit::Waiting(_)) {
                    continue;
                }
                let remaining = policy.budget().get() - self.spent;
                let allowed = !job.stop.is_cancelled()
                    && remaining > 0
                    && (!forecast || self.forecasts < policy.forecast_budget().get());
                if allowed && remaining <= reserve {
                    continue;
                }
                if let Permit::Waiting(reply) = std::mem::replace(&mut job.permit, Permit::Decided)
                    && reply.send(allowed).is_ok()
                    && allowed
                {
                    self.spent += 1;
                    self.forecasts += usize::from(forecast);
                }
            }
        }
    }

    fn clear(&mut self, session: Option<&str>, status: &mut States) {
        self.pending.retain(|r| {
            if session.is_none_or(|s| s == r.owner.session_id()) {
                status.insert(r.job.id(), ImageState::Cancelled);
                false
            } else {
                true
            }
        });
        for job in self.running.values() {
            if session.is_none_or(|s| s == job.session) {
                job.stop.cancel();
            }
        }
    }
}

enum Preparation {
    Finished(ImageState),
    WaitingForWriter,
    Generate(ImageLease, Option<Vec<u8>>),
}

// Resolve only the checked, branch-local reference, after the target cache
// hit and submission checks but before requesting a generation permit.
fn prepare_image(
    cache: &Cache,
    id: Uuid,
    retry: bool,
    reference: Option<&ImageReference>,
) -> Result<Preparation> {
    let lease = cache.claim(id)?;
    if cache.read(id)?.is_some() {
        return Ok(Preparation::Finished(ImageState::Ready));
    }
    let Some(lease) = lease else {
        return Ok(Preparation::Finished(ImageState::AnotherProcess));
    };
    if !retry && lease.submitted()? {
        return Ok(Preparation::Finished(ImageState::Failed));
    }
    let Some(source) = reference else {
        return Ok(Preparation::Generate(lease, None));
    };
    if let ImageReference::Local(base) = source
        && cache.snapshot([*base])?.busy.contains(base)
    {
        return Ok(Preparation::WaitingForWriter);
    }
    match cache.reference(source) {
        Ok(Some(bytes)) => Ok(Preparation::Generate(lease, Some(bytes))),
        missing => {
            tracing::warn!(%id, error=?missing.err(), "ADV reference unavailable");
            Ok(Preparation::Finished(ImageState::ReferenceUnavailable))
        }
    }
}

impl Worker {
    fn mark(&self, id: Uuid, state: ImageState) {
        self.status.send_modify(|map| {
            map.insert(id, state);
        });
        tracing::debug!(%id,?state,"image queue state");
    }
    async fn run(self: Arc<Self>, mut inbox: mpsc::Receiver<Command>) {
        let policy = self.settings.policy();
        let mut tasks = JoinSet::new();
        let mut owners = BTreeMap::new();
        let mut scheduler = Scheduler {
            pending: VecDeque::new(),
            running: BTreeMap::new(),
            spent: 0,
            forecasts: 0,
        };
        let (permit_tx, mut reservations) =
            mpsc::channel::<(Uuid, oneshot::Sender<bool>)>(policy.concurrency().get());
        let mut closing = None;
        let mut draining: Vec<(String, oneshot::Sender<()>)> = Vec::new();
        loop {
            let now = Instant::now();
            while tasks.len() < policy.concurrency().get()
                && let Some(req) = scheduler.next(&self.status.borrow(), now)
            {
                let id = req.job.id();
                let stop = CancellationToken::new();
                scheduler.running.insert(
                    id,
                    Running {
                        session: req.owner.session_id().to_owned(),
                        stop: stop.clone(),
                        forecast: req.job.predicted(),
                        permit: Permit::CheckingCache,
                        deferred_upgrade: None,
                    },
                );
                let worker = self.clone();
                let reserve = permit_tx.clone();
                let task = tasks.spawn(async move {
                    let state = match worker.paint(&req, &stop, reserve).await {
                        Ok(state) => state,
                        Err(error) => {
                            tracing::warn!(%id,%error,"background image task failed");
                            ImageState::Failed
                        }
                    };
                    (state, req)
                });
                owners.insert(task.id(), id);
            }
            scheduler.grant_permits(policy);
            let mut index = 0;
            while index < draining.len() {
                if scheduler
                    .running
                    .values()
                    .any(|job| job.session == draining[index].0)
                {
                    index += 1;
                } else {
                    let (_, done) = draining.swap_remove(index);
                    let _ = done.send(());
                }
            }
            if closing.is_some() && tasks.is_empty() {
                break;
            }
            // Use the dispatch timestamp here too so an expiring wait cannot
            // slip between dispatch and timer registration.
            let wake = scheduler
                .pending
                .iter()
                .filter_map(|req| req.external.as_ref().map(|wait| wait.recheck))
                .filter(|time| *time > now)
                .min();
            tokio::select! {
                Some(())=OptionFuture::from(wake.map(tokio::time::sleep_until))=>{}
                command=inbox.recv(),if closing.is_none()=>match command {
                    Some(Command::Enqueue(batch,accepted))=>{
                        self.status.send_modify(|map|{
                            for req in batch {
                                scheduler.enqueue(req,policy,map);
                            }
                        });
                        let _=accepted.send(());
                    },
                    Some(Command::Release(session,done))=>{
                        self.status.send_modify(|map|scheduler.clear(Some(&session),map));
                        draining.push((session,done));
                    },
                    command=>{
                        self.status.send_modify(|map|scheduler.clear(None,map));
                        closing=Some(if let Some(Command::Shutdown(done))=command{Some(done)}else{None});
                    }
                },
                Some((id,reply))=reservations.recv()=>{
                    if let Some(job)=scheduler.running.get_mut(&id) {
                        job.permit=Permit::Waiting(reply);
                    }
                }
                Some(result)=tasks.join_next_with_id()=>{
                    let (task_id,state,waiting)=match result{
                        Ok((task_id,(state,req)))=>(task_id,state,(state == ImageState::Queued).then_some(req)),
                        Err(error)=>{
                            tracing::error!(%error,"image worker join failed");
                            (error.id(),ImageState::Failed,None)
                        }
                    };
                    if let Some(id)=owners.remove(&task_id) {
                        let running = scheduler.running.remove(&id).expect("registered task");
                        if let Some(req) = waiting {
                            if running.stop.is_cancelled() {
                                self.mark(id, ImageState::Cancelled);
                            } else {
                                self.status.send_modify(|map| {
                                    scheduler.requeue_waiting(
                                        req,
                                        running,
                                        policy,
                                        map,
                                        Instant::now(),
                                    );
                                });
                            }
                        } else {
                            self.mark(id,state);
                        }
                    }
                }
            }
        }
        if let Some(Some(done)) = closing {
            let _ = done.send(());
        }
    }

    async fn paint(
        &self,
        req: &Request,
        stop: &CancellationToken,
        permits: mpsc::Sender<(Uuid, oneshot::Sender<bool>)>,
    ) -> Result<ImageState> {
        let id = req.job.id();
        let cache = self.cache.clone();
        let source = req.job.reference().cloned();
        let retry = req.retry;
        let check =
            tokio::task::spawn_blocking(move || prepare_image(&cache, id, retry, source.as_ref()))
                .await??;
        let (lease, reference) = match check {
            Preparation::Finished(state) => return Ok(state),
            Preparation::WaitingForWriter => return Ok(ImageState::Queued),
            Preparation::Generate(lease, reference) => (lease, reference),
        };
        let policy = self.settings.policy();
        let prompt = self.settings.prompt(&req.job);
        for index in 1..=policy.max_attempts().get() {
            if stop.is_cancelled() {
                return Ok(ImageState::Cancelled);
            }
            let (tx, rx) = oneshot::channel();
            permits
                .send((id, tx))
                .await
                .map_err(|_| anyhow::anyhow!("image queue stopped"))?;
            if !rx.await? {
                return Ok(if stop.is_cancelled() {
                    ImageState::Cancelled
                } else {
                    ImageState::Limited
                });
            }
            self.mark(id, ImageState::Generating);
            let attempt = Uuid::now_v7().to_string();
            let request = Uuid::now_v7().to_string();
            self.storage
                .start_attempt(CheckedGenerationAttempt::running(
                    attempt.clone(),
                    req.owner.session_id().to_owned(),
                    request.clone(),
                    Some(req.head.clone()),
                    AttemptKind::Prewarm,
                ))
                .await?;
            tracing::info!(%id,%attempt,index,prediction=req.job.predicted(),"starting image generation");
            let mut trace = AttemptTrace::new(&self.storage, &attempt, &request);
            let outcome = self
                .generate(&mut trace, req, &prompt, reference.as_deref(), stop, &lease)
                .await;
            match outcome {
                Ok((ImageState::Ready, _)) => {
                    self.storage.complete_read_only_attempt(&attempt).await?;
                    return Ok(ImageState::Ready);
                }
                Ok((ImageState::Cancelled, _)) => {
                    self.storage.cancel_attempt(&attempt).await?;
                    return Ok(ImageState::Cancelled);
                }
                Ok((_, retry_safe)) => {
                    self.storage
                        .fail_attempt(&attempt, "ADV 出图失败，详见阶段记录")
                        .await?;
                    if !retry_safe || index == policy.max_attempts().get() {
                        return Ok(ImageState::Failed);
                    }
                    tokio::select! {
                        ()=stop.cancelled()=>return Ok(ImageState::Cancelled),
                        ()=tokio::time::sleep(Duration::from_secs(policy.retry_seconds().get()))=>()
                    }
                }
                Err(error) => {
                    self.storage
                        .fail_attempt(&attempt, "ADV 图片校验、缓存或诊断失败")
                        .await?;
                    return Err(error);
                }
            }
        }
        Ok(ImageState::Failed)
    }

    async fn generate(
        &self,
        trace: &mut AttemptTrace<'_>,
        req: &Request,
        prompt: &str,
        reference: Option<&[u8]>,
        stop: &CancellationToken,
        lease: &ImageLease,
    ) -> Result<(ImageState, bool)> {
        let id = req.job.id();
        let report = self
            .client
            .generate(
                prompt,
                reference,
                Duration::from_secs(self.settings.policy().timeout_seconds().get()),
                Cache::LIMIT,
                stop,
                || lease.mark_submitted(),
            )
            .await;
        let failure = report.result.as_ref().err().map(|error| match error {
            nekos_inference::Error::ContextLimit(_) => "图片请求上下文超限",
            nekos_inference::Error::RequestTimeout(_) => "图片请求超时",
            _ if stop.is_cancelled() => "图片请求已取消",
            _ if !report.submitted => "图片进程或线程启动失败",
            _ => "已提交但未收到有效图片",
        });
        let summary = serde_json::json!({
            "asset":id,"predicted":req.job.predicted(),"submitted":report.submitted,
            "received":report.result.is_ok(),"error":failure,
            "reference":req.job.reference_id()
        });
        trace
            .record_model_stage(
                if failure.is_some() && report.usage.total_tokens == 0 {
                    "adv_image_error"
                } else {
                    "adv_image"
                },
                "codex-app-server",
                self.settings.model(),
                &ModelOutput {
                    input: Some(prompt.into()),
                    value: summary,
                    usage: report.usage,
                    metrics: report.metrics,
                    context: (),
                },
            )
            .await?;
        let (state, safe) =
            if let Err(error @ nekos_inference::Error::ContextLimit(_)) = report.result {
                trace
                    .record_context_limit_error("adv_image", &error.into())
                    .await?;
                (ImageState::Failed, false)
            } else if stop.is_cancelled() {
                (ImageState::Cancelled, false)
            } else if let Ok(bytes) = report.result {
                let cache = self.cache.clone();
                tokio::task::spawn_blocking(move || cache.install(id, &bytes)).await??;
                (ImageState::Ready, false)
            } else {
                (ImageState::Failed, !report.submitted)
            };
        let diagnostic = serde_json::json!({
            "summary":format!("{} · {}",req.job.title(),failure.unwrap_or_else(||state.description())),
            "retry_safe":safe,
            "reference":req.job.reference_id()
        });
        trace
            .record_local_stage(
                LocalDiagnosticStage::AdvDecision,
                "adv_image",
                diagnostic.to_string(),
            )
            .await?;
        Ok((state, safe))
    }
}

#[cfg(test)]
#[path = "painting_tests.rs"]
mod tests;
