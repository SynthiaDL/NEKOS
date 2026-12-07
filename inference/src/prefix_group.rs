//! Single-writer prefix synchronization with concurrent fan-out across all cache strategies.
use super::{
    Authority, BackendResponse, BaseSyncOutcome, CacheStrategy, ContextKind, ConversationLease,
    EphemeralForkCloseGuard, Error, LogicalContext, PrefixScope, Result, Runtime, SessionLanes,
    SnapshotIsolation, StructuredRequest, attach_lane_to_context_error, check_backend_configuration,
    types,
};
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use tokio_util::task::TaskTracker;
use types::{Invocation, OptionsChecked};

type ForkReply = oneshot::Sender<Result<(String, EphemeralForkCloseGuard, BaseSyncOutcome, bool)>>;
type ForkTaskResult = (
    Request,
    ForkReply,
    BaseSyncOutcome,
    Result<(String, EphemeralForkCloseGuard)>,
);
type Request = Invocation<OptionsChecked>;

enum ForkCommand {
    Warm(oneshot::Sender<Result<()>>),
    Fork(Box<Request>, ForkReply),
}

impl ForkCommand {
    fn fail(self, error: Error) {
        match self {
            Self::Warm(reply) => {
                let _ = reply.send(Err(error));
            }
            Self::Fork(_, reply) => {
                let _ = reply.send(Err(error));
            }
        }
    }
}

#[derive(Clone)]
enum PrefixGroupInner {
    IncrementalFork(mpsc::UnboundedSender<ForkCommand>),
    Direct(SessionLanes),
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
            PrefixGroupInner::Direct(_) => Ok(()),
        }
    }

    pub async fn execute(
        &self,
        rt: &Runtime,
        request: StructuredRequest,
        context: &LogicalContext,
    ) -> Result<BackendResponse> {
        let checked = rt.check_invocation(request, context)?;
        let scope = context.authority.as_ref().ok_or_else(closed)?;
        if self.context.authority.as_ref().map(Authority::boundary) != Some(scope.boundary())
            || self.context.kind != context.kind
            || self.context.prefix_scope != context.prefix_scope
            || self.context.fixed != context.fixed
            || self.context.history != context.history
            || self.context.compaction != context.compaction
            || !required_from_satisfied(&self.context, context)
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
                    let (child, guard, sync_outcome, rebuilt) = child.await.map_err(|_| closed())??;
                    rt.generate_fork(
                        &checked,
                        context,
                        &scope.lane,
                        &child,
                        guard,
                        &sync_outcome,
                        rebuilt,
                    )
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
            PrefixGroupInner::Direct(session) => {
                rt.with_session(session)
                    .execute_checked(&checked, context)
                    .await
            }
        }
    }
}

fn closed() -> Error {
    Error::Incomplete("prefix group is closed".into())
}

fn required_from_satisfied(group: &LogicalContext, caller: &LogicalContext) -> bool {
    let Some(caller_id) = caller.required_from_entry_id.as_deref() else {
        return true;
    };
    if group.required_from_entry_id.as_deref() == Some(caller_id) {
        return true;
    }
    let Some(caller_idx) = group.history.iter().position(|entry| entry.id == caller_id) else {
        return true;
    };
    match group.compaction.retain_turns() {
        None => true,
        Some(retain_turns) => {
            let retain_idx = group.history.len().saturating_sub(retain_turns);
            let group_pin_idx = group
                .required_from_entry_id
                .as_deref()
                .and_then(|id| group.history.iter().position(|entry| entry.id == id));
            let guaranteed_idx = group_pin_idx.map_or(retain_idx, |pin| pin.min(retain_idx));
            guaranteed_idx <= caller_idx
        }
    }
}

impl Runtime {
    pub fn prefix_group(
        &self,
        request: StructuredRequest,
        context: LogicalContext,
        session: &SessionLanes,
        tracker: &TaskTracker,
    ) -> Result<PrefixGroup> {
        let request = self.check_invocation(request, &context)?;
        let scope = context.authority.as_ref().ok_or_else(closed)?;
        session.owner().check(&self.store, &scope.session_id)?;

        match self.backend.cache_strategy() {
            CacheStrategy::ExplicitCrossSession(_)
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
                let fork_cleanup = self.cleanup.clone();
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
                        fork_cleanup,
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
            CacheStrategy::SingleSessionOnly(_) | CacheStrategy::ExplicitCrossSession(_) => {
                let (_, key) = self.session_fingerprint_and_key(&request, &context, scope)?;
                Ok(PrefixGroup {
                    inner: PrefixGroupInner::Direct(session.clone()),
                    key,
                    context: Arc::new(context),
                })
            }
        }
    }
}

struct ForkBaseService {
    rt: Runtime,
    fork_cleanup: TaskTracker,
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
            Err(error) if !rebuild && retry && self.rt.backend.requires_session_rebuild(&error) => {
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
        let mut base_limit: Option<Box<super::ContextLimitError>> = None;
        let mut rebuilt = false;
        let mut uncertain = false;
        let mut closed = false;
        loop {
            if active.is_empty() && uncertain {
                if let Ok(Some(mut record)) = self.rt.store.backend_conversation(&self.key).await {
                    record.state = super::ConversationState::Stale;
                    let handle = record.handle.clone();
                    if let Err(error) = self.rt.save(record.clone()).await {
                        tracing::error!(%error, "failed to invalidate uncertain fork base");
                    }
                    if let Some(handle) = handle {
                        match self.rt.backend.close(&handle).await {
                            Ok(()) => {
                                record.handle = None;
                                if let Err(error) = self.rt.save(record).await {
                                    tracing::error!(
                                        %error,
                                        "failed to clear closed uncertain fork base handle"
                                    );
                                }
                            }
                            Err(error) => {
                                tracing::warn!(
                                    %error,
                                    "failed to close uncertain fork base handle"
                                );
                            }
                        }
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
                    Err(Error::ContextLimit(limit)) => {
                        for (_, reply) in retry.drain(..) {
                            let _ = reply.send(Err(Error::ContextLimit(limit.clone())));
                        }
                        base_limit = Some(limit);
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
                    Some(Ok((request, reply, _, Err(error)))) if !closed && !rebuilt && self.rt.backend.requires_session_rebuild(&error) => retry.push((request, reply)),
                    Some(Ok((_, reply, outcome, result))) => {
                        if result.is_err() { uncertain = true; }
                        let _ = reply.send(result.map(|(id, guard)| (id, guard, outcome, rebuilt)));
                    }
                    _ => uncertain = true,
                },
                command = inbox.recv(), if !closed && retry.is_empty() && !uncertain => {
                    let Some(mut command) = command else { closed = true; continue };
                    if let Some(limit) = &base_limit {
                        command.fail(Error::ContextLimit(limit.clone()));
                        continue;
                    }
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
                            Err(Error::ContextLimit(limit)) => {
                                base_limit = Some(limit.clone());
                                command.fail(Error::ContextLimit(limit));
                                continue;
                            }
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
        active: &mut JoinSet<ForkTaskResult>,
        base: BaseSyncOutcome,
        request: Request,
        reply: ForkReply,
    ) {
        let backend = self.rt.backend.clone();
        let cleanup = self.fork_cleanup.clone();
        active.spawn(async move {
            let create = async {
                let CacheStrategy::ExplicitCrossSession(transport) = backend.cache_strategy()
                else {
                    return Err(Error::InvalidConfiguration(
                        "expected incremental fork backend".into(),
                    ));
                };
                let closes = transport.closes_ephemeral_forks();
                let fork = transport.create_ephemeral_fork(&request, &base.handle).await?;
                let guard = EphemeralForkCloseGuard {
                    handle: closes.then(|| fork.clone()),
                    backend: backend.clone(),
                    cleanup,
                    executor: tokio::runtime::Handle::current(),
                };
                Ok((fork, guard))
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
