//! A foreground-owned base with independent child creation and a single writer.
use super::{
    Authority, BackendResponse, ConversationLease, SessionLanes, ConversationState, Error,
    LogicalContext, Result, Runtime, StructuredRequest, attach_lane_to_context_error,
    check_backend_configuration, types,
};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio::sync::oneshot;
use tokio::task::JoinSet;
use tokio_util::task::TaskTracker;
use types::{Invocation, OptionsChecked};

type ForkReply = oneshot::Sender<Result<(String, bool)>>;
type Request = Invocation<OptionsChecked>;

enum Command {
    Warm(oneshot::Sender<Result<()>>),
    Fork(Box<Request>, ForkReply),
}

#[derive(Clone)]
pub struct ForkGroup {
    commands: mpsc::UnboundedSender<Command>,
    key: String,
    context: Arc<LogicalContext>,
}

impl ForkGroup {
    pub fn key(&self) -> &str {
        &self.key
    }
    pub async fn warm(&self) -> Result<()> {
        let (reply, ready) = oneshot::channel();
        self.commands
            .send(Command::Warm(reply))
            .map_err(|_| closed())?;
        ready.await.map_err(|_| closed())?
    }
    pub async fn execute(
        &self,
        rt: &Runtime,
        request: StructuredRequest,
        context: &LogicalContext,
    ) -> Result<BackendResponse> {
        let request = Invocation::new(request).check()?;
        let scope = context.authority.as_ref().ok_or_else(closed)?;
        let base_scope = context.base_scope.as_deref().ok_or_else(closed)?;
        let (key, _, _) = rt.ephemeral_base_target(&request, scope, base_scope)?;
        if self.key != key
            || self.context.authority.as_ref().map(Authority::boundary) != Some(scope.boundary())
            || self.context.fixed != context.fixed
            || self.context.history != context.history
        {
            return Err(Error::InvalidConfiguration(
                "fork requested for a different base snapshot".into(),
            ));
        }
        let work = async {
            check_backend_configuration(rt.backend.as_ref()).await?;
            let (reply, child) = oneshot::channel();
            self.commands
                .send(Command::Fork(Box::new(request.clone()), reply))
                .map_err(|_| closed())?;
            let (child, rebuilt) = child.await.map_err(|_| closed())??;
            rt.generate_fork(&request, context, &scope.lane, &child, rebuilt)
                .await
        };
        let result = if let Some(limit) = rt.backend.execution_timeout() {
            tokio::time::timeout(limit, work)
                .await
                .map_err(|_| Error::RequestTimeout("fork execution timed out".into()))?
        } else {
            work.await
        };
        result.map_err(|e| attach_lane_to_context_error(e, &scope.lane, rt.policy.context_limit))
    }
}
fn closed() -> Error {
    Error::Incomplete("fork group is closed".into())
}

impl Runtime {
    pub fn fork_group(
        &self,
        request: StructuredRequest,
        context: LogicalContext,
        session: &SessionLanes,
        tracker: &TaskTracker,
    ) -> Result<ForkGroup> {
        let request = Invocation::new(request).check()?;
        let scope = context.authority.as_ref().ok_or_else(closed)?;
        session.owner().check(&self.store, &scope.session_id)?;
        let (key, fingerprint, authority) = self.ephemeral_base_target(
            &request,
            scope,
            context.base_scope.as_deref().ok_or_else(closed)?,
        )?;
        let (commands, inbox) = mpsc::unbounded_channel();
        let group = ForkGroup {
            commands,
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
            let service = BaseService {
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
}

struct BaseService {
    rt: Runtime,
    request: Request,
    context: Arc<LogicalContext>,
    key: String,
    fingerprint: String,
    authority: Authority,
    lease: Arc<ConversationLease>,
}

impl BaseService {
    async fn prepare(&self, rebuild: bool) -> Result<String> {
        let work = self.synchronize(rebuild);
        if let Some(limit) = self.rt.backend.execution_timeout() {
            tokio::time::timeout(limit, work)
                .await
                .map_err(|_| Error::RequestTimeout("base synchronization timed out".into()))?
        } else {
            work.await
        }
    }

    async fn synchronize(&self, rebuild: bool) -> Result<String> {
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
            .ensure_ephemeral_base_synced(
                &self.request,
                &self.context.messages(),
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
                    .ensure_ephemeral_base_synced(
                        &self.request,
                        &self.context.messages(),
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
        mut inbox: mpsc::UnboundedReceiver<Command>,
        stop: &tokio_util::sync::CancellationToken,
    ) {
        let mut handle = None;
        let mut active = JoinSet::new();
        let mut retry = Vec::new();
        let mut rebuilt = false;
        let mut uncertain = false;
        let mut closed = false;
        loop {
            if active.is_empty() && uncertain {
                if let Ok(Some(mut record)) = self.rt.store.backend_conversation(&self.key).await {
                    record.state = ConversationState::Stale;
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
                            self.launch(&mut active, &base, req, reply);
                        }
                        handle = Some(base);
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
                    Some(Ok((request, reply, Err(error)))) if !closed && !rebuilt && self.rt.backend.missing_session(&error) => retry.push((request, reply)),
                    Some(Ok((_, reply, result))) => {
                        if result.is_err() { uncertain = true; }
                        let _ = reply.send(result.map(|id| (id, rebuilt)));
                    }
                    _ => uncertain = true,
                },
                command = inbox.recv(), if !closed && retry.is_empty() && !uncertain => {
                    let Some(mut command) = command else { closed = true; continue };
                    if handle.is_none() {
                        let cancel = async {
                            match &mut command {
                                Command::Warm(reply) => reply.closed().await,
                                Command::Fork(_, reply) => reply.closed().await,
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
                            Ok(base) => handle = Some(base),
                            Err(error) => {
                                match command {
                                    Command::Warm(reply) => { let _ = reply.send(Err(error)); }
                                    Command::Fork(_, reply) => { let _ = reply.send(Err(error)); break; }
                                }
                                continue;
                            }
                        }
                    }
                    match command {
                        Command::Warm(reply) => { let _ = reply.send(Ok(())); }
                        Command::Fork(request, reply) if !reply.is_closed() =>
                            self.launch(&mut active, handle.as_deref().expect("prepared"), *request, reply),
                        Command::Fork(_, _) => {}
                    }
                }
            }
        }
    }

    fn launch(
        &self,
        active: &mut JoinSet<(Request, ForkReply, Result<String>)>,
        base: &str,
        request: Request,
        reply: ForkReply,
    ) {
        let backend = self.rt.backend.clone();
        let base = base.to_owned();
        active.spawn(async move {
            let create = backend.create_ephemeral_fork(&request, &base);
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
            (request, reply, result)
        });
    }
}
