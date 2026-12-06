//! Owned inference lanes.
use std::{collections::HashMap, sync::Arc};

/// Explicit ownership shared by one foreground and its inference tasks.
#[derive(Clone)]
pub struct SessionLanes {
    owner: Arc<nekos_storage::ForegroundOwner>,
    registry: Arc<std::sync::OnceLock<tokio::sync::mpsc::UnboundedSender<LaneEvent>>>,
    tasks: tokio_util::task::TaskTracker,
    pub(crate) finalizers: tokio_util::task::TaskTracker,
    pub(crate) stop: tokio_util::sync::CancellationToken,
}

struct CachedWorker {
    key: String,
    worker: crate::LiveWorker,
}
struct LaneGrant {
    cached: Option<CachedWorker>,
    returned: tokio::sync::oneshot::Sender<Option<CachedWorker>>,
    cleanup: tokio_util::task::TaskTracker,
}
type Waiter = tokio::sync::oneshot::Sender<LaneGrant>;
#[derive(Clone, Hash, PartialEq, Eq)]
pub(crate) enum LaneKey {
    Component(String),
    Base(String),
}
enum LaneEvent {
    Acquire(LaneKey, Waiter),
    Empty(LaneKey, u64),
    MarkEphemeralAttempt(String),
    TakeEphemeralAttempt(String, tokio::sync::oneshot::Sender<bool>),
}
type Queue = tokio::sync::mpsc::UnboundedSender<(u64, Waiter)>;

/// Each lane transfers its state to exactly one request at a time, including
/// cancellation cleanup. A cancelled waiter leaves the previous worker intact.
async fn serve_lane(
    mut requests: tokio::sync::mpsc::UnboundedReceiver<(u64, Waiter)>,
    lane: LaneKey,
    registry: tokio::sync::mpsc::WeakUnboundedSender<LaneEvent>,
) {
    let mut completed = None;
    let mut cached: Option<CachedWorker> = None;
    let cleanup = tokio_util::task::TaskTracker::new();
    cleanup.close();
    loop {
        cleanup.wait().await;
        if cached.is_none()
            && let Some(sequence) = completed.take()
            && let Some(registry) = registry.upgrade()
        {
            let _ = registry.send(LaneEvent::Empty(lane.clone(), sequence));
        }
        let waiter = if let Some(worker) = &mut cached {
            tokio::select! {
                biased;
                _ = worker.worker.generation.changed() => { cached.take(); continue; }
                next = requests.recv() => next,
            }
        } else {
            requests.recv().await
        };
        let Some((sequence, waiter)) = waiter else {
            break;
        };
        completed = Some(sequence);
        let (returned, finished) = tokio::sync::oneshot::channel();
        let grant = LaneGrant {
            cached,
            returned,
            cleanup: cleanup.clone(),
        };
        cached = match waiter.send(grant) {
            Ok(()) => finished.await.unwrap_or(None),
            Err(unused) => unused.cached,
        };
    }
    drop(cached);
    cleanup.wait().await;
}

impl SessionLanes {
    pub fn new(owner: Arc<nekos_storage::SessionOwner>) -> crate::Result<Self> {
        Ok(Self::for_owner(Arc::new(
            nekos_storage::ForegroundOwner::claim(owner)?,
        )))
    }

    fn for_owner(owner: Arc<nekos_storage::ForegroundOwner>) -> Self {
        Self {
            owner,
            registry: Arc::default(),
            tasks: tokio_util::task::TaskTracker::new(),
            finalizers: tokio_util::task::TaskTracker::new(),
            stop: tokio_util::sync::CancellationToken::new(),
        }
    }

    pub fn owner(&self) -> &Arc<nekos_storage::SessionOwner> {
        self.owner.owner()
    }

    pub async fn reset(&mut self) {
        let fresh = Self::for_owner(self.owner.clone());
        std::mem::replace(self, fresh).close().await;
    }

    pub async fn close(self) {
        self.finalizers.close();
        self.finalizers.wait().await;
        self.stop.cancel();
        self.tasks.close();
        self.tasks.wait().await;
    }

    fn registry_sender(&self) -> crate::Result<&tokio::sync::mpsc::UnboundedSender<LaneEvent>> {
        use tokio::sync::mpsc;
        if self.stop.is_cancelled() {
            return Err(crate::Error::Incomplete("session lanes closed".into()));
        }
        Ok(self.registry.get_or_init(|| {
            let (tx, mut incoming) = mpsc::unbounded_channel::<LaneEvent>();
            let registry = tx.downgrade();
            let tasks = self.tasks.clone();
            let stop = self.stop.clone();
            let owner = self.owner.clone();
            tasks.clone().spawn(async move {
                let mut entries: HashMap<LaneKey, (u64, Queue)> = HashMap::new();
                let mut ephemeral_attempts = std::collections::HashSet::<String>::new();
                let mut sequence = 0;
                while let Some(event) = tokio::select! { biased; () = stop.cancelled() => None, e = incoming.recv() => e } {
                    match event {
                        LaneEvent::Acquire(lane, waiter) => {
                            sequence += 1;
                            let (latest, queue) = entries.entry(lane.clone()).or_insert_with(|| {
                                let (queue, requests) = mpsc::unbounded_channel();
                                let owner = owner.clone();
                                let registry = registry.clone();
                                tasks.spawn(async move {
                                    let _owner = owner;
                                    serve_lane(requests, lane, registry).await;
                                });
                                (sequence, queue)
                            });
                            *latest = sequence;
                            let _ = queue.send((sequence, waiter));
                        }
                        // A queued successor still needs this lane, even if its
                        // predecessor returned no process. Retire only after both agree.
                        LaneEvent::Empty(lane, completed) => {
                            if entries.get(&lane).is_some_and(|(latest, _)| *latest == completed) {
                                entries.remove(&lane);
                            }
                        }
                        LaneEvent::MarkEphemeralAttempt(key) => {
                            ephemeral_attempts.insert(key);
                        }
                        LaneEvent::TakeEphemeralAttempt(key, reply) => {
                            let _ = reply.send(ephemeral_attempts.remove(&key));
                        }
                    }
                }
            });
            tx
        }))
    }

    pub(crate) fn mark_ephemeral_attempt(&self, key: String) {
        if let Ok(registry) = self.registry_sender() {
            let _ = registry.send(LaneEvent::MarkEphemeralAttempt(key));
        }
    }

    pub(crate) async fn take_ephemeral_attempt(&self, key: &str) -> bool {
        let Some(registry) = self.registry.get() else {
            return false;
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        if registry
            .send(LaneEvent::TakeEphemeralAttempt(key.to_owned(), tx))
            .is_err()
        {
            return false;
        }
        rx.await.unwrap_or(false)
    }

    pub(crate) async fn lease(&self, lane: LaneKey, key: &str) -> crate::Result<ConversationLease> {
        let registry = self.registry_sender()?;
        let (waiter, grant) = tokio::sync::oneshot::channel();
        registry
            .send(LaneEvent::Acquire(lane, waiter))
            .map_err(|_| crate::Error::Incomplete("session lanes closed".into()))?;
        let grant = grant
            .await
            .map_err(|_| crate::Error::Incomplete("lane closed".into()))?;
        Ok(ConversationLease {
            _owner: self.owner.clone(),
            grant: Some(grant),
            key: key.into(),
            release_notice: None,
        })
    }
}

pub(crate) struct ConversationLease {
    _owner: Arc<nekos_storage::ForegroundOwner>,
    grant: Option<LaneGrant>,
    key: String,
    pub(crate) release_notice: Option<tokio::sync::oneshot::Sender<()>>,
}
impl ConversationLease {
    pub(crate) fn cleanup(&self) -> tokio_util::task::TaskTracker {
        self.grant.as_ref().expect("checked out").cleanup.clone()
    }
    pub(crate) async fn begin_call(&mut self) {
        if let Some(grant) = self.grant.as_mut() {
            grant.cached.take_if(|w| w.key != self.key);
            grant.cleanup.wait().await;
        }
    }
    pub(crate) fn take_worker(&mut self) -> Option<crate::LiveWorker> {
        self.grant
            .as_mut()?
            .cached
            .take()
            .filter(|w| w.key == self.key && !w.worker.generation.has_changed().unwrap_or(true))
            .map(|w| w.worker)
    }
    pub(crate) fn return_worker(&mut self, worker: crate::LiveWorker) {
        self.grant.as_mut().expect("checked out").cached = Some(CachedWorker {
            key: self.key.clone(),
            worker,
        });
    }
    pub(crate) fn invalidate(&mut self) {
        if let Some(grant) = self.grant.as_mut() {
            grant.cached.take_if(|worker| worker.key == self.key);
        }
    }
}
impl Drop for ConversationLease {
    fn drop(&mut self) {
        if let Some(grant) = self.grant.take() {
            let _ = grant.returned.send(grant.cached);
        }
    }
}
