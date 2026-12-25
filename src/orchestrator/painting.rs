//! Background work has one scheduling owner. Gameplay only sends committed
//! requests. Neither image completion nor cancellation can change the head.
use super::{AttemptTrace, LocalDiagnosticStage};
use crate::{
    Result,
    components::adv::{Cache, Checked, ImageLease, Job, Painting, Policy},
};
use nekos_contracts::persistence::{AttemptKind, CheckedGenerationAttempt};
use nekos_inference::{backends::codex_app_server::images::ImageClient, types::ModelOutput};
use nekos_storage::{SessionOwner, Storage};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    task::JoinSet,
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
            Self::Failed => "出图失败",
            Self::Cancelled => "已取消",
        }
    }
    fn active(self) -> bool {
        matches!(self, Self::Queued | Self::Generating)
    }
}
type States = BTreeMap<Uuid, ImageState>;

#[derive(Clone)]
pub struct ImageAccess {
    cache: Option<Cache>,
    states: Option<watch::Receiver<States>>,
    wait: Duration,
}
impl ImageAccess {
    pub(super) fn new(storage: &Storage, queue: Option<&Queue>) -> Self {
        Self {
            cache: Cache::for_database(storage.path()),
            states: queue.map(|q| q.states.clone()),
            wait: queue.map_or(Duration::ZERO, |q| {
                Duration::from_secs(q.worker.settings.policy().wait_seconds().get())
            }),
        }
    }
    pub async fn read(mut self, id: Uuid) -> Result<Option<Vec<u8>>> {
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
        if self.clone().read(id).await.is_ok_and(|v| v.is_some()) {
            ImageState::Ready
        } else {
            state
                .filter(|s| *s != ImageState::Ready)
                .unwrap_or(ImageState::Failed)
        }
    }
}

struct Request {
    owner: Arc<SessionOwner>,
    retry: bool,
    head: String,
    job: Job,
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
}

struct Scheduler {
    pending: VecDeque<Request>,
    running: BTreeMap<Uuid, Running>,
    spent: usize,
    forecasts: usize,
}
impl Scheduler {
    fn enqueue(&mut self, req: Request, policy: &Policy<Checked>, status: &mut States) {
        let id = req.job.id();
        if self.running.contains_key(&id)
            || matches!(
                status.get(&id),
                Some(ImageState::Ready | ImageState::Failed)
            )
        {
            return;
        }
        if let Some(index) = self.pending.iter().position(|r| r.job.id() == id) {
            if !req.job.predicted() && !self.pending[index].retry {
                self.pending[index] = req;
            }
            return;
        }
        if self.pending.len() >= policy.capacity().get() {
            if !req.job.predicted()
                && let Some(index) = self.pending.iter().rposition(|r| r.job.predicted())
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
    fn next(&mut self) -> Option<Request> {
        let index = self
            .pending
            .iter()
            .position(|r| !r.job.predicted())
            .unwrap_or(0);
        self.pending.remove(index)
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
            while tasks.len() < policy.concurrency().get()
                && let Some(req) = scheduler.next()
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
                    },
                );
                let worker = self.clone();
                let reserve = permit_tx.clone();
                let task = tasks.spawn(async move {
                    match worker.paint(req, &stop, reserve).await {
                        Ok(state) => state,
                        Err(error) => {
                            tracing::warn!(%id,%error,"background image task failed");
                            ImageState::Failed
                        }
                    }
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
            tokio::select! {
                command=inbox.recv(),if closing.is_none()=>match command {
                    Some(Command::Enqueue(batch,accepted))=>{
                        self.status.send_modify(|map|{
                            for req in batch {
                                if req.retry && matches!(map.get(&req.job.id()),Some(ImageState::Failed|ImageState::Ready)){
                                    map.remove(&req.job.id());
                                }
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
                    let (task_id,state)=match result{
                        Ok(pair)=>pair,
                        Err(error)=>{
                            tracing::error!(%error,"image worker join failed");
                            (error.id(),ImageState::Failed)
                        }
                    };
                    if let Some(id)=owners.remove(&task_id) {
                        scheduler.running.remove(&id);
                        self.mark(id,state);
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
        req: Request,
        stop: &CancellationToken,
        permits: mpsc::Sender<(Uuid, oneshot::Sender<bool>)>,
    ) -> Result<ImageState> {
        let id = req.job.id();
        let cache = self.cache.clone();
        let (lease, ready) = tokio::task::spawn_blocking(move || -> Result<_> {
            let guard = cache.claim(id)?;
            Ok((guard, cache.read(id)?.is_some()))
        })
        .await??;
        if ready {
            return Ok(ImageState::Ready);
        }
        let Some(lease) = lease else {
            return Ok(ImageState::AnotherProcess);
        };
        if !req.retry && lease.submitted()? {
            return Ok(ImageState::Failed);
        }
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
            let outcome = self.generate(&mut trace, &req, &prompt, stop, &lease).await;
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
        stop: &CancellationToken,
        lease: &ImageLease,
    ) -> Result<(ImageState, bool)> {
        let id = req.job.id();
        let report = self
            .client
            .generate(
                prompt,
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
            "received":report.result.is_ok(),"error":failure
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
            "retry_safe":safe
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
