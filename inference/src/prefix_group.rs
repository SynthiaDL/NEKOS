//! Single-writer prefix synchronization with concurrent fan-out across all cache strategies.
use super::{
    Authority, BackendResponse, BaseSyncOutcome, CacheStrategy, ContextKind, ConversationLease,
    Error, ExplicitCacheTransport, LogicalContext, PrefixScope, Result, Runtime, SessionLanes,
    SnapshotIsolation, StructuredRequest, attach_lane_to_context_error,
    check_backend_configuration,
    cache::{self, PreparedRemoteCache},
    types,
};
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use tokio_util::task::TaskTracker;
use types::{Invocation, OptionsChecked};

type ForkReply = oneshot::Sender<Result<(String, BaseSyncOutcome, bool)>>;
type Request = Invocation<OptionsChecked>;

enum ForkCommand {
    Warm(oneshot::Sender<Result<()>>),
    Fork(Box<Request>, ForkReply),
}

enum RemoteCommand {
    Warm(oneshot::Sender<Result<()>>),
    Prepare(oneshot::Sender<Result<PreparedRemoteCache>>),
}

#[derive(Clone)]
enum PrefixGroupInner {
    IncrementalFork(mpsc::UnboundedSender<ForkCommand>),
    ImmutableHandle(mpsc::UnboundedSender<RemoteCommand>),
    Direct,
}

#[derive(Clone)]
pub struct PrefixGroup {
    inner: PrefixGroupInner,
    key: String,
    context: Arc<LogicalContext>,
}

impl PrefixGroup {
    pub fn key(&self) -> &str {
        &self.key
    }

    pub async fn warm(&self) -> Result<()> {
        match &self.inner {
            PrefixGroupInner::IncrementalFork(commands) => {
                let (reply, ready) = oneshot::channel();
                commands
                    .send(ForkCommand::Warm(reply))
                    .map_err(|_| closed())?;
                ready.await.map_err(|_| closed())?
            }
            PrefixGroupInner::ImmutableHandle(commands) => {
                let (reply, ready) = oneshot::channel();
                commands
                    .send(RemoteCommand::Warm(reply))
                    .map_err(|_| closed())?;
                ready.await.map_err(|_| closed())?
            }
            PrefixGroupInner::Direct => Ok(()),
        }
    }

    pub async fn execute(
        &self,
        rt: &Runtime,
        request: StructuredRequest,
        context: &LogicalContext,
    ) -> Result<BackendResponse> {
        let checked = Invocation::new(request.clone()).check()?;
        let scope = context.authority.as_ref().ok_or_else(closed)?;
        if self.context.authority.as_ref().map(Authority::boundary) != Some(scope.boundary())
            || self.context.fixed != context.fixed
            || self.context.history != context.history
            || self.context.compaction != context.compaction
            || self.context.required_from_entry_id != context.required_from_entry_id
        {
            return Err(Error::InvalidConfiguration(
                "prefix group execute requested for a different logical context".into(),
            ));
        }

        match &self.inner {
            PrefixGroupInner::IncrementalFork(commands) => {
                let (key, _, _) = rt.fork_base_target(&checked, context, scope)?;
                if self.key != key {
                    return Err(Error::InvalidConfiguration(
                        "fork requested for a different base snapshot".into(),
                    ));
                }
                let work = async {
                    check_backend_configuration(rt.backend.as_ref()).await?;
                    let (reply, child) = oneshot::channel();
                    commands
                        .send(ForkCommand::Fork(Box::new(checked.clone()), reply))
                        .map_err(|_| closed())?;
                    let (child, sync_outcome, rebuilt) = child.await.map_err(|_| closed())??;
                    rt.generate_fork(&checked, context, &scope.lane, &child, &sync_outcome, rebuilt)
                        .await
                };
                let result = if let Some(limit) = rt.backend.execution_timeout() {
                    tokio::time::timeout(limit, work)
                        .await
                        .map_err(|_| Error::RequestTimeout("fork execution timed out".into()))?
                } else {
                    work.await
                };
                result.map_err(|e| {
                    attach_lane_to_context_error(e, &scope.lane, rt.policy.context_limit)
                })
            }
            PrefixGroupInner::ImmutableHandle(commands) => {
                let key = cache::explicit_remote_storage_key(
                    &rt.identity,
                    scope,
                    checked.request(),
                    context,
                );
                if self.key != key {
                    return Err(Error::InvalidConfiguration(
                        "explicit remote prefix requested for a different prefix key".into(),
                    ));
                }
                let work = async {
                    check_backend_configuration(rt.backend.as_ref()).await?;
                    let (reply, prepared) = oneshot::channel();
                    commands
                        .send(RemoteCommand::Prepare(reply))
                        .map_err(|_| closed())?;
                    let prepared = prepared.await.map_err(|_| closed())??;
                    rt.execute_immutable_with_prepared(&checked, context, scope, prepared)
                        .await
                };
                let result = if let Some(limit) = rt.backend.execution_timeout() {
                    tokio::time::timeout(limit, work)
                        .await
                        .map_err(|_| {
                            Error::RequestTimeout("explicit prefix execution timed out".into())
                        })?
                } else {
                    work.await
                };
                result.map_err(|e| {
                    attach_lane_to_context_error(e, &scope.lane, rt.policy.context_limit)
                })
            }
            PrefixGroupInner::Direct => rt.execute(request, context).await,
        }
    }
}

fn closed() -> Error {
    Error::Incomplete("prefix group is closed".into())
}

impl Runtime {
    pub fn prefix_group(
        &self,
        request: StructuredRequest,
        context: LogicalContext,
        session: &SessionLanes,
        tracker: &TaskTracker,
    ) -> Result<PrefixGroup> {
        let request = Invocation::new(request).check()?;
        let scope = context.authority.as_ref().ok_or_else(closed)?;
        session.owner().check(&self.store, &scope.session_id)?;

        match self.backend.cache_strategy() {
            CacheStrategy::ExplicitCrossSession(ExplicitCacheTransport::IncrementalFork(_))
                if context.kind.is_snapshot()
                    && (matches!(
                        context.kind,
                        ContextKind::Snapshot {
                            isolation: SnapshotIsolation::Strict
                        }
                    ) || matches!(context.prefix_scope, PrefixScope::Shared(_)))
                    && (!context.fixed.is_empty() || !context.history.is_empty()) =>
            {
                let (key, fingerprint, authority) =
                    self.fork_base_target(&request, &context, scope)?;
                let (commands, inbox) = mpsc::unbounded_channel();
                let group = PrefixGroup {
                    inner: PrefixGroupInner::IncrementalFork(commands),
                    key: key.clone(),
                    context: Arc::new(context),
                };
                let mut isolated = self.clone();
                isolated.cleanup = TaskTracker::new();
                let sync_tasks = isolated.cleanup.clone();
                let session = session.clone();
                let context = group.context.clone();
                tracker.spawn(async move {
                    let lease = tokio::select! {
                        biased;
                        () = session.stop.cancelled() => return,
                        result = session.lease(super::LaneKey::Base(key.clone()), &key) => match result {
                            Ok(lease) => lease,
                            Err(error) => { tracing::warn!(%error, "base lease unavailable"); return; }
                        },
                    };
                    let service = ForkBaseService {
                        rt: isolated,
                        request,
                        context,
                        key,
                        fingerprint,
                        authority,
                        lease: Arc::new(lease),
                    };
                    service.run(inbox, &session.stop).await;
                    sync_tasks.close();
                    sync_tasks.wait().await;
                });
                Ok(group)
            }
            CacheStrategy::ExplicitCrossSession(ExplicitCacheTransport::ImmutableHandle(_))
                if !context.fixed.is_empty() || !context.history.is_empty() =>
            {
                let key = cache::explicit_remote_storage_key(
                    &self.identity,
                    scope,
                    request.request(),
                    &context,
                );
                let authority = scope.clone();
                let (commands, inbox) = mpsc::unbounded_channel();
                let group = PrefixGroup {
                    inner: PrefixGroupInner::ImmutableHandle(commands),
                    key: key.clone(),
                    context: Arc::new(context),
                };
                let isolated = self.clone();
                let session = session.clone();
                let context = group.context.clone();
                tracker.spawn(async move {
                    let service = RemoteCacheService {
                        rt: isolated,
                        request,
                        context,
                        authority,
                    };
                    service.run(inbox, &session.stop).await;
                });
                Ok(group)
            }
            CacheStrategy::ImplicitCrossSession(_) => {
                let key = cache::implicit_prefix_storage_key(
                    &self.identity,
                    scope,
                    request.request(),
                    &context,
                );
                Ok(PrefixGroup {
                    inner: PrefixGroupInner::Direct,
                    key,
                    context: Arc::new(context),
                })
            }
            CacheStrategy::SingleSessionOnly(_)
            | CacheStrategy::ExplicitCrossSession(_) => {
                let (_, key) = self.session_fingerprint_and_key(&request, &context, scope)?;
                Ok(PrefixGroup {
                    inner: PrefixGroupInner::Direct,
                    key,
                    context: Arc::new(context),
                })
            }
        }
    }
}

struct RemoteCacheService {
    rt: Runtime,
    request: Request,
    context: Arc<LogicalContext>,
    authority: Authority,
}

impl RemoteCacheService {
    async fn prepare(&self) -> Result<PreparedRemoteCache> {
        let work = async {
            check_backend_configuration(self.rt.backend.as_ref()).await?;
            if self.rt.store.boundary(&self.authority.session_id).await?
                != self.authority.boundary()
            {
                return Err(Error::Incomplete("prefix boundary changed".into()));
            }
            let CacheStrategy::ExplicitCrossSession(ExplicitCacheTransport::ImmutableHandle(
                transport,
            )) = self.rt.backend.cache_strategy()
            else {
                return Err(Error::InvalidConfiguration(
                    "expected immutable explicit prefix cache backend".into(),
                ));
            };
            cache::prepare_explicit_remote(
                &self.rt.store,
                self.rt.backend.name(),
                &self.rt.identity,
                transport,
                self.request.request(),
                &self.context,
                &self.authority,
            )
            .await
        };
        if let Some(limit) = self.rt.backend.execution_timeout() {
            tokio::time::timeout(limit, work)
                .await
                .map_err(|_| Error::RequestTimeout("explicit prefix preparation timed out".into()))?
        } else {
            work.await
        }
    }

    async fn run(
        self,
        mut inbox: mpsc::UnboundedReceiver<RemoteCommand>,
        stop: &tokio_util::sync::CancellationToken,
    ) {
        let mut prepared: Option<PreparedRemoteCache> = None;
        let mut handed_out = false;
        loop {
            let command = tokio::select! {
                biased;
                () = stop.cancelled() => break,
                cmd = inbox.recv() => match cmd {
                    Some(cmd) => cmd,
                    None => break,
                }
            };
            if prepared.is_none() {
                let mut command = command;
                let cancel = async {
                    match &mut command {
                        RemoteCommand::Warm(reply) => reply.closed().await,
                        RemoteCommand::Prepare(reply) => reply.closed().await,
                    }
                };
                let ready = tokio::select! {
                    () = cancel => continue,
                    result = self.prepare() => result,
                };
                match ready {
                    Ok(cache) => prepared = Some(cache),
                    Err(error) => {
                        match command {
                            RemoteCommand::Warm(reply) => {
                                let _ = reply.send(Err(error));
                            }
                            RemoteCommand::Prepare(reply) => {
                                let _ = reply.send(Err(error));
                            }
                        }
                        continue;
                    }
                }
                match command {
                    RemoteCommand::Warm(reply) => {
                        handed_out = true;
                        let _ = reply.send(Ok(()));
                    }
                    RemoteCommand::Prepare(reply) => {
                        let out = prepared.clone().expect("prepared");
                        handed_out = true;
                        let _ = reply.send(Ok(out));
                    }
                }
                continue;
            }
            match command {
                RemoteCommand::Warm(reply) => {
                    handed_out = true;
                    let _ = reply.send(Ok(()));
                }
                RemoteCommand::Prepare(reply) => {
                    let mut out = prepared.clone().expect("prepared");
                    if handed_out && out.cache_name.is_some() {
                        out.cache_reused = true;
                    }
                    handed_out = true;
                    let _ = reply.send(Ok(out));
                }
            }
        }
    }
}

struct ForkBaseService {
    rt: Runtime,
    request: Request,
    context: Arc<LogicalContext>,
    key: String,
    fingerprint: String,
    authority: Authority,
    lease: Arc<ConversationLease>,
}

impl ForkBaseService {
    async fn prepare(&self, rebuild: bool) -> Result<BaseSyncOutcome> {
        let work = self.synchronize(rebuild);
        if let Some(limit) = self.rt.backend.execution_timeout() {
            tokio::time::timeout(limit, work)
                .await
                .map_err(|_| Error::RequestTimeout("base synchronization timed out".into()))?
        } else {
            work.await
        }
    }

    async fn synchronize(&self, rebuild: bool) -> Result<BaseSyncOutcome> {
        self.rt.cleanup.close();
        self.rt.cleanup.wait().await;
        check_backend_configuration(self.rt.backend.as_ref()).await?;
        if self.rt.store.boundary(&self.authority.session_id).await? != self.authority.boundary() {
            return Err(Error::Incomplete("base boundary changed".into()));
        }
        let existing = if rebuild {
            None
        } else {
            self.rt.store.backend_conversation(&self.key).await?
        };
        let (result, retry) = self
            .rt
            .ensure_fork_base_synced(
                &self.request,
                &self.context,
                &self.key,
                &self.fingerprint,
                &self.authority,
                &self.lease,
                existing.as_ref(),
            )
            .await;
        match result {
            Err(error) if !rebuild && retry && self.rt.backend.missing_session(&error) => {
                self.rt
                    .ensure_fork_base_synced(
                        &self.request,
                        &self.context,
                        &self.key,
                        &self.fingerprint,
                        &self.authority,
                        &self.lease,
                        None,
                    )
                    .await
                    .0
            }
            result => result,
        }
    }

    async fn run(
        self,
        mut inbox: mpsc::UnboundedReceiver<ForkCommand>,
        stop: &tokio_util::sync::CancellationToken,
    ) {
        let mut synced: Option<BaseSyncOutcome> = None;
        let mut active = JoinSet::new();
        let mut retry = Vec::new();
        let mut rebuilt = false;
        let mut uncertain = false;
        let mut closed = false;
        loop {
            if active.is_empty() && uncertain {
                if let Ok(Some(mut record)) = self.rt.store.backend_conversation(&self.key).await {
                    record.state = super::ConversationState::Stale;
                    if let Err(error) = self.rt.save(record).await {
                        tracing::error!(%error, "failed to invalidate uncertain fork base");
                    }
                }
                break;
            }
            retry.retain(|(_, reply): &(Request, ForkReply)| !reply.is_closed());
            if active.is_empty() && !retry.is_empty() {
                rebuilt = true;
                match self.prepare(true).await {
                    Ok(base) => {
                        for (req, reply) in retry.drain(..) {
                            self.launch(&mut active, base.clone(), req, reply);
                        }
                        synced = Some(base);
                    }
                    Err(error) => {
                        if let Some((_, reply)) = retry.pop() {
                            let _ = reply.send(Err(error));
                        }
                        break;
                    }
                }
            }
            if closed && active.is_empty() {
                break;
            }
            tokio::select! {
                () = stop.cancelled(), if !closed => { closed = true; inbox.close(); retry.clear(); }
                completed = active.join_next(), if !active.is_empty() => match completed {
                    Some(Ok((request, reply, _, Err(error)))) if !closed && !rebuilt && self.rt.backend.missing_session(&error) => retry.push((request, reply)),
                    Some(Ok((_, reply, outcome, result))) => {
                        if result.is_err() { uncertain = true; }
                        let _ = reply.send(result.map(|id| (id, outcome, rebuilt)));
                    }
                    _ => uncertain = true,
                },
                command = inbox.recv(), if !closed && retry.is_empty() && !uncertain => {
                    let Some(mut command) = command else { closed = true; continue };
                    if synced.is_none() {
                        let cancel = async {
                            match &mut command {
                                ForkCommand::Warm(reply) => reply.closed().await,
                                ForkCommand::Fork(_, reply) => reply.closed().await,
                            }
                        };
                        let prepared = tokio::select! {
                            () = cancel => {
                                self.rt.cleanup.close();
                                self.rt.cleanup.wait().await;
                                continue;
                            }
                            result = self.prepare(false) => result,
                        };
                        match prepared {
                            Ok(base) => synced = Some(base),
                            Err(error) => {
                                match command {
                                    ForkCommand::Warm(reply) => { let _ = reply.send(Err(error)); }
                                    ForkCommand::Fork(_, reply) => { let _ = reply.send(Err(error)); break; }
                                }
                                continue;
                            }
                        }
                    }
                    match command {
                        ForkCommand::Warm(reply) => { let _ = reply.send(Ok(())); }
                        ForkCommand::Fork(request, reply) if !reply.is_closed() =>
                            self.launch(&mut active, synced.clone().expect("prepared"), *request, reply),
                        ForkCommand::Fork(_, _) => {}
                    }
                }
            }
        }
    }

    fn launch(
        &self,
        active: &mut JoinSet<(Request, ForkReply, BaseSyncOutcome, Result<String>)>,
        base: BaseSyncOutcome,
        request: Request,
        reply: ForkReply,
    ) {
        let backend = self.rt.backend.clone();
        active.spawn(async move {
            let create = async {
                let CacheStrategy::ExplicitCrossSession(ExplicitCacheTransport::IncrementalFork(
                    transport,
                )) = backend.cache_strategy()
                else {
                    return Err(Error::InvalidConfiguration(
                        "expected incremental fork backend".into(),
                    ));
                };
                transport.create_ephemeral_fork(&request, &base.handle).await
            };
            let result = if let Some(limit) = backend.execution_timeout() {
                tokio::time::timeout(limit, create)
                    .await
                    .unwrap_or_else(|_| {
                        Err(Error::RequestTimeout(
                            "fork acknowledgement timed out".into(),
                        ))
                    })
            } else {
                create.await
            };
            (request, reply, base, result)
        });
    }
}
