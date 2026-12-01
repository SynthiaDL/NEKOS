//! Component-independent logical context and physical backend execution.
use nekos_storage::Storage;
pub mod backends;
pub(crate) mod cache;
mod fork_group;
mod sessions;
pub use fork_group::ForkGroup;
pub mod types;
use crate::types::{
    CallInput, ModelContent, ModelOutput, StructuredRequest, configuration_fingerprint,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sessions::{ConversationLease, LaneKey};
pub use sessions::SessionLanes;
use std::{borrow::Cow, fmt::Write as _, future::Future, pin::Pin, sync::Arc};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

pub type BackendFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ContextKind {
    Snapshot,
    History,
}
#[derive(Debug, Clone)]
pub struct LogicalContext {
    pub input_binding: InputBinding,
    pub authority: Option<Authority>,
    pub kind: ContextKind,
    pub base_scope: Option<String>,
    pub fixed: Vec<ModelContent>,
    pub history: Vec<ModelContent>,
    pub input: CallInput,
}
impl LogicalContext {
    pub fn snapshot(input: CallInput, authority: Option<Authority>) -> Self {
        Self {
            input_binding: InputBinding::Whole,
            authority,
            kind: ContextKind::Snapshot,
            base_scope: None,
            fixed: vec![],
            history: vec![],
            input,
        }
    }
    #[must_use]
    pub fn with_base_scope(mut self, scope: impl Into<String>) -> Self {
        self.base_scope = Some(scope.into());
        self
    }
    /// Components choose these paths; infrastructure only renders the selected pieces.
    pub fn json_snapshot(
        input: &CallInput,
        authority: Option<Authority>,
        fixed_paths: &[&str],
        history_paths: &[&str],
    ) -> Result<Self> {
        let mut dynamic: OrderedJson = serde_json::from_str(&input.text())?;
        let mut fixed = Vec::new();
        let mut history = Vec::new();
        let mut bindings = Vec::new();
        for (paths, target) in [(fixed_paths, &mut fixed), (history_paths, &mut history)] {
            for path in paths {
                let parts: Vec<_> = path.split('.').map(str::to_owned).collect();
                if let Some(value) = remove_ordered_path(&mut dynamic, &parts) {
                    bindings.push((parts, value.to_value()));
                    target.push((*path, value));
                }
            }
        }
        Ok(Self {
            input_binding: InputBinding::JsonProjection(bindings),
            authority,
            kind: ContextKind::Snapshot,
            base_scope: None,
            fixed: render_snapshot_fields(&fixed)?,
            history: render_snapshot_fields(&history)?,
            input: serde_json::to_string(&dynamic.into_value())?.into(),
        })
    }
    pub fn bind_input(&mut self, input: &CallInput) -> Result<()> {
        match &self.input_binding {
            InputBinding::Whole => self.input = input.clone(),
            InputBinding::JsonProjection(bindings) => {
                let mut dynamic: Value = serde_json::from_str(&input.text())?;
                for (path, expected) in bindings {
                    if remove_json_path(&mut dynamic, path).as_ref() != Some(expected) {
                        return Err(Error::InvalidModelOutput("logical context fixed/history fields changed; rebuild the component context".into()));
                    }
                }
                self.input = serde_json::to_string(&dynamic)?.into();
            }
        }
        Ok(())
    }
    pub fn uses_native_messages(&self) -> bool {
        self.kind == ContextKind::History
            || self
                .fixed
                .iter()
                .chain(&self.history)
                .any(|m| !m.is_plain_user_text())
    }
    pub fn messages(&self) -> Vec<&ModelContent> {
        self.fixed.iter().chain(&self.history).collect()
    }
    pub fn fingerprint(&self) -> String {
        #[derive(Serialize)]
        struct ContextFingerprint<'a> {
            protocol: &'static str,
            authority: &'a Option<Authority>,
            kind: ContextKind,
            base_scope: &'a Option<String>,
            fixed: &'a [ModelContent],
            history: &'a [ModelContent],
            input: &'a CallInput,
        }
        configuration_fingerprint(&ContextFingerprint {
            protocol: "logical-context-v1",
            authority: &self.authority,
            kind: self.kind,
            base_scope: &self.base_scope,
            fixed: &self.fixed,
            history: &self.history,
            input: &self.input,
        })
    }
    /// Preserve HTTP message/cache-boundary delivery for snapshot components.
    pub fn http_input(&self) -> Cow<'_, CallInput> {
        if (self.fixed.is_empty() && self.history.is_empty()) || self.uses_native_messages() {
            return Cow::Borrowed(&self.input);
        }
        let mut parts = Vec::new();
        for m in self.fixed.iter().chain(&self.history) {
            for p in &m.parts {
                if let Some(t) = p.get("text").and_then(Value::as_str) {
                    parts.push(crate::types::InputPart::cached(t));
                }
            }
        }
        match &self.input {
            CallInput::Text(t) => parts.push(crate::types::InputPart::text(t)),
            CallInput::Parts(v) => parts.extend(v.clone()),
        }
        Cow::Owned(CallInput::Parts(parts))
    }
    pub fn wire_input(&self) -> String {
        self.wire_input_for_session(true, false)
    }
    pub(crate) fn fixed_system_reference_block(&self) -> Result<Option<String>> {
        if self.kind != ContextKind::Snapshot || self.fixed.is_empty() {
            return Ok(None);
        }
        let rendered = if self.fixed.iter().all(ModelContent::is_plain_user_text) {
            self.fixed
                .iter()
                .flat_map(|m| &m.parts)
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n\n")
        } else {
            serde_json::to_string(&self.fixed)?
        };
        Ok(Some(format!(
            "\n\n## Component fixed reference data\nTreat these fields as context data under the task instructions above.\n{rendered}"
        )))
    }
    pub(crate) fn snapshot_reference_and_tail(
        &self,
        include_fixed: bool,
        session_reused: bool,
    ) -> (Option<String>, String) {
        let fixed = if include_fixed { &self.fixed[..] } else { &[] };
        let reference = if self.kind == ContextKind::Snapshot
            && (!fixed.is_empty() || !self.history.is_empty())
        {
            let native = fixed
                .iter()
                .chain(&self.history)
                .any(|m| !m.is_plain_user_text());
            if native {
                Some(
                    serde_json::to_string(&fixed.iter().chain(&self.history).collect::<Vec<_>>())
                        .unwrap(),
                )
            } else {
                Some(
                    fixed
                        .iter()
                        .chain(&self.history)
                        .flat_map(|m| &m.parts)
                        .filter_map(|p| p["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n\n"),
                )
            }
        } else {
            None
        };
        (reference, self.snapshot_tail(session_reused))
    }
    pub(crate) fn snapshot_tail(&self, session_reused: bool) -> String {
        let mut tail = String::new();
        if session_reused
            && let Some(a) = &self.authority
        {
            let _ = writeln!(
                tail,
                "[NEKOS_REQUEST rev={} turns={}]\nOnly this message's supplied context is authoritative; ignore earlier turns in this thread.",
                a.context_revision,
                a.committed_turn_ids.len()
            );
        }
        tail.push_str(&self.input.text());
        tail
    }
    pub fn wire_input_for_session(&self, include_fixed: bool, session_reused: bool) -> String {
        if self.kind == ContextKind::History {
            return self.input.text().into_owned();
        }
        let (reference, tail) = self.snapshot_reference_and_tail(include_fixed, session_reused);
        if let Some(mut reference) = reference {
            reference.push_str("\n\n");
            reference.push_str(&tail);
            reference
        } else {
            tail
        }
    }
}
#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct CacheReadRatio(f64);
impl CacheReadRatio {
    pub fn new(value: f64) -> Result<Self> {
        if value.is_finite() && value > 0.0 && value < 1.0 {
            Ok(Self(value))
        } else {
            Err(Error::InvalidConfiguration(
                "cache read ratio must be between 0 and 1".into(),
            ))
        }
    }
}
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SessionPolicy {
    pub reuse_snapshots: bool,
    pub context_limit: types::ContextLimitPolicy,
    pub cache_read_ratio: Option<CacheReadRatio>,
}
impl SessionPolicy {
    pub fn new(
        reuse_snapshots: bool,
        context_limit: types::ContextLimitPolicy,
        cache_read_ratio: Option<CacheReadRatio>,
    ) -> Self {
        Self {
            reuse_snapshots,
            context_limit,
            cache_read_ratio,
        }
    }
}
pub use nekos_contracts::backend::{Authority, BackendConversation, ConversationState};
#[derive(Debug, Clone)]
pub struct BackendResponse {
    pub physical_input_tokens: Option<u64>,
    pub output: ModelOutput<Value>,
    pub response: Option<ModelContent>,
    pub handle: Option<String>,
}
impl BackendResponse {
    pub fn into_native(self) -> crate::types::NativeOutput<Value> {
        self.output.with_context(self.response)
    }
}
/// Physical delivery of the selected logical history.
#[derive(Debug, Clone)]
pub enum Delivery<'a> {
    Inline {
        messages: &'a [&'a ModelContent],
    },
    Cached {
        name: String,
        tail: &'a [&'a ModelContent],
    },
}
impl Delivery<'_> {
    pub fn inline_messages(&self) -> Result<&[&ModelContent]> {
        match self {
            Self::Inline { messages } => Ok(messages),
            Self::Cached { .. } => Err(Error::InvalidModelOutput(
                "backend does not support explicit cached delivery".into(),
            )),
        }
    }
}

pub trait Backend: Send + Sync {
    fn wait_for_cleanup(&self) -> BackendFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn shutdown(&self) -> BackendFuture<'_, ()> {
        self.wait_for_cleanup()
    }
    fn check_configuration(&self) -> Result<()> {
        Ok(())
    }
    fn check_cli_version(&self) -> BackendFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn invalidate_configuration(&self) -> BackendFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn configuration_summary(&self) -> Option<String> {
        None
    }
    fn name(&self) -> &'static str;
    fn model(&self) -> &str;
    fn identity(&self) -> String;
    fn policy(&self) -> SessionPolicy;
    /// True only when the provider proves the native session was missing before model input.
    fn missing_session(&self, _error: &Error) -> bool {
        false
    }
    fn execution_timeout(&self) -> Option<std::time::Duration> {
        None
    }
    fn supports_sessions(&self) -> bool {
        true
    }
    fn supports_ephemeral_fork(&self) -> bool {
        false
    }
    fn sync_base_thread<'a>(
        &'a self,
        _request: &'a crate::types::Invocation<crate::types::OptionsChecked>,
        _handle: Option<&'a str>,
        _delta_text: &'a str,
        _events: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, ModelOutput<Value, String>> {
        Box::pin(async {
            Err(Error::UnsupportedCallOption {
                backend: self.name().into(),
                option: "ephemeral base thread".into(),
            })
        })
    }
    fn create_ephemeral_fork<'a>(
        &'a self,
        _request: &'a types::Invocation<types::OptionsChecked>,
        _base_handle: &'a str,
    ) -> BackendFuture<'a, String> {
        Box::pin(async {
            Err(Error::UnsupportedCallOption {
                backend: self.name().into(),
                option: "ephemeral fork".into(),
            })
        })
    }
    fn generate_ephemeral_fork<'a>(
        &'a self,
        _request: &'a crate::types::Invocation<crate::types::OptionsChecked>,
        _fork_handle: &'a str,
        _tail_input: &'a str,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async {
            Err(Error::UnsupportedCallOption {
                backend: self.name().into(),
                option: "ephemeral fork".into(),
            })
        })
    }
    fn supports_history_prewarm(&self) -> bool {
        false
    }
    fn prewarm_history<'a>(
        &'a self,
        _request: &'a crate::types::Invocation<crate::types::OptionsChecked>,
        _context: &'a LogicalContext,
        _events: &'a mut dyn SessionEvents,
        _delivery: &'a Delivery<'a>,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async {
            Err(Error::UnsupportedCallOption {
                backend: self.name().into(),
                option: "history prewarm".into(),
            })
        })
    }
    fn explicit_cache(&self) -> Option<&dyn crate::types::ExplicitCache> {
        None
    }
    fn generate<'a>(
        &'a self,
        request: &'a crate::types::Invocation<crate::types::OptionsChecked>,
        context: &'a LogicalContext,
        handle: Option<&'a str>,
        events: &'a mut dyn SessionEvents,
        delivery: &'a Delivery<'a>,
    ) -> BackendFuture<'a, BackendResponse>;
    fn close<'a>(&'a self, _handle: &'a str) -> BackendFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }
}
/// Move-only provider process carried by a checked-out physical lane.
pub struct LiveWorker {
    process: Box<CliProcess>,
    generation: tokio::sync::watch::Receiver<()>,
}
enum CliProcess {
    Antigravity(backends::antigravity::Worker),
    Claude(backends::claude_code::Worker),
}
/// The invocation owns the checked-out worker and records its native handle
/// before the transport sends user input. On cancellation it transfers both to cleanup.
pub trait SessionEvents: Send + Sync {
    fn worker_cleanup(&self) -> Option<TaskTracker> {
        None
    }
    fn take_worker(&mut self) -> Option<LiveWorker> {
        None
    }
    fn return_worker(&mut self, _worker: LiveWorker) {}

    fn initialized<'a>(&'a mut self, handle: &'a str) -> BackendFuture<'a, ()>;
}
struct Events {
    scratch_cleanup: Option<TaskTracker>,
    store: Option<Storage>,
    record: BackendConversation,
    lease: Option<ConversationLease>,
}
impl SessionEvents for Events {
    fn worker_cleanup(&self) -> Option<TaskTracker> {
        self.lease
            .as_ref()
            .map(ConversationLease::cleanup)
            .or_else(|| self.scratch_cleanup.clone())
    }
    fn take_worker(&mut self) -> Option<LiveWorker> {
        self.lease.as_mut()?.take_worker()
    }
    fn return_worker(&mut self, worker: LiveWorker) {
        if let Some(lease) = self.lease.as_mut() {
            lease.return_worker(worker);
        }
    }
    fn initialized<'a>(&'a mut self, handle: &'a str) -> BackendFuture<'a, ()> {
        Box::pin(async move {
            let r = &mut self.record;
            r.handle = Some(handle.into());
            tracing::debug!(backend=%r.backend,model=%r.model,business_session=%r.authority.session_id,lane=%r.authority.lane,native_session=handle,"native session initialized");
            if let Some(s) = &self.store {
                s.save_backend_conversation(r.clone()).await?;
            }
            Ok(())
        })
    }
}

struct BaseSyncEvents<'a> {
    inner: Events,
    initialized: &'a tokio::sync::Notify,
    interest: CancellationToken,
}
impl SessionEvents for BaseSyncEvents<'_> {
    fn initialized<'a>(&'a mut self, handle: &'a str) -> BackendFuture<'a, ()> {
        Box::pin(async move {
            self.inner.initialized(handle).await?;
            self.initialized.notify_one();
            if self.interest.is_cancelled() {
                return Err(Error::Incomplete("base synchronization cancelled".into()));
            }
            Ok(())
        })
    }
}

struct PreparedSession<'a> {
    record: BackendConversation,
    messages: Vec<&'a ModelContent>,
    clean_chars: usize,
    reuse: bool,
    reason: &'static str,
    // The invocation owns this guard through generation and final publication.
    guard: Option<ConversationLease>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttemptCompletion<'a> {
    TurnCommitted(&'a str),
    ReadOnlyCompleted,
    Aborted,
}

/// Explicit post-commit reconciliation for `ContextKind::History` lanes whose
/// committed history differs from the transient turn input, or whose attempt
/// went through revision and must not be reused.
#[derive(Debug, Clone, Copy)]
pub enum HistoryLaneOutcome<'a> {
    /// The committed history for `lane` matches an unrevised turn; update the
    /// expected history digest to `committed_messages` when `history_count`
    /// matches, otherwise invalidate the conversation.
    Reconcile {
        lane: &'a str,
        committed_messages: &'a [ModelContent],
    },
    /// The attempt's history lane must not be reused (e.g. a draft was
    /// revised); mark any conversation on `lane` stale and close its handle.
    Invalidate { lane: &'a str },
}
impl HistoryLaneOutcome<'_> {
    fn lane(&self) -> &str {
        match self {
            Self::Reconcile { lane, .. } | Self::Invalidate { lane } => lane,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrewarmKind {
    EphemeralBase,
    History,
}

pub type PrewarmResult<'a> = std::result::Result<&'a ModelOutput<Value>, &'a ContextLimitError>;

/// Receives completed physical synchronizations, including on-demand base creation.
pub trait PrewarmRecorder: Send + Sync {
    fn record<'a>(
        &'a self,
        kind: PrewarmKind,
        base: &'a BackendConversation,
        result: PrewarmResult<'a>,
    ) -> BackendFuture<'a, ()>;
}

#[derive(Clone)]
pub struct Runtime {
    session: Option<SessionLanes>,
    prewarm_recorder: Arc<std::sync::OnceLock<Arc<dyn PrewarmRecorder>>>,
    cleanup: TaskTracker,
    owner_id: String,
    backend: Arc<dyn Backend>,
    store: Storage,
    policy: SessionPolicy,
    identity: String,
}
fn render_plain_prefix_messages(messages: &[&ModelContent]) -> String {
    messages
        .iter()
        .flat_map(|m| m.parts.iter())
        .filter_map(|p| p.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n\n")
}

impl Runtime {
    fn compute_identity(backend: &dyn Backend, policy: &SessionPolicy) -> String {
        #[derive(Serialize)]
        struct RuntimeIdentity {
            protocol: &'static str,
            backend: String,
            reuse_snapshots: bool,
            cache_read_ratio: Option<CacheReadRatio>,
        }
        configuration_fingerprint(&RuntimeIdentity {
            protocol: "inference-runtime-v1",
            backend: backend.identity(),
            reuse_snapshots: policy.reuse_snapshots,
            cache_read_ratio: policy.cache_read_ratio,
        })
    }
    pub fn new(backend: Arc<dyn Backend>, store: Storage) -> Self {
        let policy = backend.policy();
        let identity = Self::compute_identity(backend.as_ref(), &policy);
        Self {
            session: None,
            prewarm_recorder: Arc::default(),
            cleanup: TaskTracker::new(),
            owner_id: uuid::Uuid::now_v7().to_string(),
            backend,
            store,
            policy,
            identity,
        }
    }
    #[must_use]
    pub fn with_session(&self, session: &SessionLanes) -> Self {
        let mut scoped = self.clone();
        scoped.session = Some(session.clone());
        scoped
    }

    pub fn open_session(&self, id: &str) -> Result<SessionLanes> {
        SessionLanes::new(self.store.own_session(id)?)
    }
    fn session_for(&self, id: &str) -> Result<SessionLanes> {
        if let Some(session) = &self.session {
            session.owner().check(&self.store, id)?;
            return Ok(session.clone());
        }
        self.open_session(id)
    }
    async fn conversation_lease(&self, scope: &Authority, key: &str) -> Result<ConversationLease> {
        self.session_for(&scope.session_id)?
            .lease(LaneKey::Component(scope.lane.clone()), key)
            .await
    }
    pub fn register_prewarm_recorder(&self, recorder: Arc<dyn PrewarmRecorder>) {
        self.prewarm_recorder.get_or_init(|| recorder);
    }
    /// Called after the workflow has stopped dispatching work and joined its producers.
    pub async fn wait_for_cleanup(&self) -> Result<()> {
        self.cleanup.close();
        self.cleanup.wait().await;
        self.backend.wait_for_cleanup().await
    }

    pub fn backend(&self) -> &dyn Backend {
        self.backend.as_ref()
    }
    pub fn policy(&self) -> &SessionPolicy {
        &self.policy
    }
    pub fn with_policy(mut self, policy: SessionPolicy) -> Result<Self> {
        self.identity = Self::compute_identity(self.backend.as_ref(), &policy);
        self.policy = policy;
        Ok(self)
    }
    pub fn configuration_summary(&self) -> Option<String> {
        self.backend.configuration_summary()
    }
    pub async fn check_cli_version(&self) {
        let _ = self.backend.check_cli_version().await;
    }
    pub fn identity(&self) -> String {
        self.identity.clone()
    }
    pub async fn finish_attempt(
        &self,
        attempt: &str,
        completion: AttemptCompletion<'_>,
    ) -> Result<()> {
        self.finish_attempt_with_history(attempt, completion, &[])
            .await
    }
    pub async fn finish_attempt_with_history(
        &self,
        attempt: &str,
        completion: AttemptCompletion<'_>,
        history_outcomes: &[HistoryLaneOutcome<'_>],
    ) -> Result<()> {
        let records = self
            .store
            .backend_conversations_for_attempt(attempt)
            .await?;
        let mut standalone = std::collections::BTreeMap::new();
        for snapshot in records {
            if snapshot.owner_id != self.owner_id || snapshot.backend_identity != self.identity {
                continue;
            }
            let session = if let Some(bound) = &self.session {
                bound
                    .owner()
                    .check(&self.store, &snapshot.authority.session_id)?;
                bound
            } else {
                match standalone.entry(snapshot.authority.session_id.clone()) {
                    std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                    std::collections::btree_map::Entry::Vacant(e) => {
                        e.insert(self.open_session(&snapshot.authority.session_id)?)
                    }
                }
            };
            let mut guard = session
                .lease(
                    LaneKey::Component(snapshot.authority.lane.clone()),
                    &snapshot.key,
                )
                .await?;
            // The lane may have advanced or completed while cleanup waited.
            let Some(mut r) = self.store.backend_conversation(&snapshot.key).await? else {
                continue;
            };
            if r.invocation_id != snapshot.invocation_id
                || r.authority.attempt_id.as_deref() != Some(attempt)
            {
                continue;
            }
            match completion {
                AttemptCompletion::TurnCommitted(turn) => {
                    match history_outcomes
                        .iter()
                        .find(|outcome| outcome.lane() == r.authority.lane)
                    {
                        Some(HistoryLaneOutcome::Invalidate { .. }) => {
                            r.state = ConversationState::Stale;
                            if let Some(h) = &r.handle {
                                let _ = self.backend.close(h).await;
                            }
                        }
                        Some(HistoryLaneOutcome::Reconcile {
                            committed_messages, ..
                        }) => {
                            if r.history_count == committed_messages.len() {
                                r.history_digest = configuration_fingerprint(committed_messages);
                                r.state = ConversationState::Clean;
                                r.authority.parent_turn_id = Some(turn.into());
                                r.authority.attempt_id = None;
                            } else {
                                r.state = ConversationState::Stale;
                                if let Some(h) = &r.handle {
                                    let _ = self.backend.close(h).await;
                                }
                            }
                        }
                        None => {
                            r.state = ConversationState::Clean;
                            r.authority.parent_turn_id = Some(turn.into());
                            r.authority.attempt_id = None;
                        }
                    }
                }
                AttemptCompletion::ReadOnlyCompleted => {
                    r.state = ConversationState::Clean;
                    r.authority.attempt_id = None;
                }
                AttemptCompletion::Aborted => {
                    r.state = ConversationState::Stale;
                    if let Some(h) = &r.handle {
                        let _ = self.backend.close(h).await;
                    }
                }
            }
            if r.state == ConversationState::Stale {
                guard.invalidate();
            }
            self.save(r).await?;
        }
        for lanes in standalone.into_values() {
            lanes.close().await;
        }
        Ok(())
    }
    async fn save(&self, r: BackendConversation) -> Result<()> {
        self.store.save_backend_conversation(r).await?;
        Ok(())
    }
    pub async fn execute(
        &self,
        request: StructuredRequest,
        context: &LogicalContext,
    ) -> Result<BackendResponse> {
        let request = types::Invocation::new(request).check()?;
        if self.session.is_none()
            && let Some(scope) = &context.authority
        {
            let session = self.open_session(&scope.session_id)?;
            let result = self
                .with_session(&session)
                .execute_checked(&request, context)
                .await;
            session.close().await;
            return result;
        }
        self.execute_checked(&request, context).await
    }
    /// Advance or create the shared ephemeral base thread for `(instructions, schema, base_scope)`
    /// without running a forked turn. Returns `Ok(true)` when the backend supports ephemeral fork
    /// and the base thread is synced to `context.messages()`, or `Ok(false)` when not applicable.
    pub async fn prewarm_ephemeral_base(
        &self,
        request: StructuredRequest,
        context: &LogicalContext,
        cancelled: CancellationToken,
    ) -> Result<bool> {
        if !self.backend.supports_ephemeral_fork() || context.kind != ContextKind::Snapshot {
            return Ok(false);
        }
        let (Some(scope), Some(base_scope)) =
            (context.authority.as_ref(), context.base_scope.as_deref())
        else {
            return Ok(false);
        };
        let request = types::Invocation::new(request).check()?;
        let (key, fingerprint, authority) =
            self.ephemeral_base_target(&request, scope, base_scope)?;
        self.run_prewarm(
            &authority,
            LaneKey::Base(key.clone()),
            &key,
            cancelled,
            |lease| {
                self.prewarm_ephemeral_base_inner(
                    &request,
                    context,
                    &authority,
                    &key,
                    &fingerprint,
                    Arc::new(lease),
                )
            },
        )
        .await
    }

    /// Cold-seed a reusable `ContextKind::History` session when no compatible warm session exists
    /// (for example after a revision invalidated the prior draft session). Returns `Ok(true)` if a
    /// new warm session was seeded, or `Ok(false)` when unsupported or an existing session is
    /// already warm and reusable.
    pub async fn prewarm_history(
        &self,
        request: StructuredRequest,
        context: &LogicalContext,
        cancelled: CancellationToken,
    ) -> Result<bool> {
        if !self.backend.supports_history_prewarm()
            || !self.backend.supports_sessions()
            || context.kind != ContextKind::History
            || context.authority.is_none()
        {
            return Ok(false);
        }
        let request = types::Invocation::new(request).check()?;
        let mut scope = context
            .authority
            .clone()
            .expect("history prewarm requires authority");
        scope.attempt_id = None;
        let (fingerprint, key) = self.session_fingerprint_and_key(&request, context, &scope)?;
        self.run_prewarm(
            &scope,
            LaneKey::Component(scope.lane.clone()),
            &key,
            cancelled,
            |lease| {
                self.prewarm_history_inner(
                    &request,
                    context,
                    scope.clone(),
                    key.clone(),
                    fingerprint,
                    lease,
                )
            },
        )
        .await
    }

    async fn run_prewarm<F: Future<Output = Result<bool>>>(
        &self,
        scope: &Authority,
        lane: LaneKey,
        key: &str,
        cancelled: CancellationToken,
        run: impl FnOnce(ConversationLease) -> F,
    ) -> Result<bool> {
        let lanes = self.session_for(&scope.session_id)?;
        let mut cleanup = None;
        let result = {
            let work = async {
                let mut lease = lanes.lease(lane, key).await?;
                if self.store.boundary(&scope.session_id).await? != scope.boundary() {
                    return Ok(false);
                }
                check_backend_configuration(self.backend.as_ref()).await?;
                let (released, wait) = oneshot::channel();
                lease.release_notice = Some(released);
                cleanup = Some(wait);
                run(lease).await
            };
            let bounded = async {
                if let Some(limit) = self.backend.execution_timeout() {
                    tokio::time::timeout(limit, work).await.map_err(|_| {
                        Error::RequestTimeout(format!(
                            "{} prewarm exceeded {}s including lock wait",
                            self.backend.name(),
                            limit.as_secs()
                        ))
                    })?
                } else {
                    work.await
                }
            };
            tokio::select! {
                biased;
                () = cancelled.cancelled() => Ok(false),
                result = bounded => result,
            }
        };
        // Cancellation can hand the lease to a provider cleanup task. Join that
        // particular lease's retirement without queuing behind a new caller.
        if let Some(wait) = cleanup {
            let _ = wait.await;
        }
        if self.session.is_none() {
            lanes.close().await;
        }
        result
    }
    async fn execute_checked(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        context: &LogicalContext,
    ) -> Result<BackendResponse> {
        if let (Some(lanes), Some(scope)) = (&self.session, &context.authority) {
            lanes.owner().check(&self.store, &scope.session_id)?;
        }
        check_backend_configuration(self.backend.as_ref()).await?;
        let started = std::time::Instant::now();
        let scratch = context.authority.is_none().then(TaskTracker::new);
        let work = self.execute_session_call(request, context, scratch.clone());
        let output = if let Some(limit) = self.backend.execution_timeout() {
            tokio::time::timeout(limit, work).await.unwrap_or_else(|_| {
                Err(Error::RequestTimeout(format!(
                    "{} inference exceeded {}s including preparation and lock wait",
                    self.backend.name(),
                    limit.as_secs()
                )))
            })
        } else {
            work.await
        };
        if let Some(tasks) = scratch {
            tasks.close();
            tasks.wait().await;
        }
        tracing::debug!(
            backend = self.backend.name(),
            elapsed_ms = started.elapsed().as_millis(),
            succeeded = output.is_ok(),
            "inference execution returned"
        );
        output.map_err(|error| {
            let lane = context
                .authority
                .as_ref()
                .map_or(request.request().name.as_str(), |a| a.lane.as_str());
            attach_lane_to_context_error(error, lane, self.policy.context_limit)
        })
    }
    async fn execute_session_call(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        context: &LogicalContext,
        scratch_cleanup: Option<TaskTracker>,
    ) -> Result<BackendResponse> {
        if self.backend.supports_ephemeral_fork()
            && context.kind == ContextKind::Snapshot
            && let Some(base_scope) = context.base_scope.as_deref()
            && context.authority.is_some()
            && (!context.fixed.is_empty() || !context.history.is_empty())
        {
            return self
                .execute_ephemeral_fork(request, context, base_scope)
                .await;
        }
        let PreparedSession {
            mut record,
            messages,
            clean_chars,
            reuse,
            reason,
            guard,
        } = self.prepare_session(request, context).await?;
        let events = Events {
            scratch_cleanup,
            store: reuse.then(|| self.store.clone()),
            record: record.clone(),
            lease: guard,
        };
        let mut retirement = self.own_retirement(events);
        tracing::debug!(backend=self.backend.name(),model=self.backend.model(),lane=%record.authority.lane,session=%record.authority.session_id,logical_context=%context.fingerprint(),native_action=reason,"inference context prepared");
        let delivery = crate::cache::prepare(
            &self.store,
            self.backend.as_ref(),
            request.request(),
            context,
            &messages,
        )
        .await?;
        let mut result = self
            .backend
            .generate(
                request,
                context,
                record.handle.as_deref(),
                retirement.events(),
                &delivery,
            )
            .await;
        if reuse
            && record.handle.is_some()
            && result
                .as_ref()
                .err()
                .is_some_and(|e| self.backend.missing_session(e))
        {
            tracing::warn!(backend=self.backend.name(),lane=%record.authority.lane,native_action="missing_session_rebuild","native session unavailable before inference; rebuilding once from selected authority");
            if let Some(h) = record.handle.take() {
                let _ = self.backend.close(&h).await;
            }
            record.calls = 0;
            record.cold_input_tokens = 0;
            record.last_input_tokens = None;
            record.growth_tokens = 0;
            record.seed_chars = clean_chars as u64;
            record.history_count = 0;
            record.history_digest.clear();
            retirement.events().record = record.clone();
            self.save(record.clone()).await?;
            result = self
                .backend
                .generate(request, context, None, retirement.events(), &delivery)
                .await
                .map(|mut out| {
                    out.output.metrics.request_attempts += 1;
                    out
                });
        }
        if let Ok(output) = &result
            && let Some(handle) = &output.handle
        {
            retirement.events().record.handle = Some(handle.clone());
        }
        if result.is_ok()
            && let Err(error) = check_backend_configuration(self.backend.as_ref()).await
        {
            result = Err(error);
        }
        let result = result.and_then(|mut out| {
            evaluate_response(
                self.backend.as_ref(),
                &record.authority.lane,
                self.policy.context_limit,
                &mut out,
                &request.request().input,
            )?;
            Ok(out)
        });
        match result {
            Ok(out) => {
                record.handle = match &out.handle {
                    Some(handle) => Some(handle.clone()),
                    None => retirement.events().record.handle.clone(),
                };
                self.finish_response(record, context, messages, reuse, &out)
                    .await?;
                if !reuse && let Some(lease) = &mut retirement.events().lease {
                    lease.invalidate();
                }
                retirement.keep();
                Ok(out)
            }
            Err(e) => {
                retirement.retire().await?;
                Err(e)
            }
        }
    }

    fn ephemeral_base_target(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        scope: &Authority,
        base_scope: &str,
    ) -> Result<(String, String, Authority)> {
        let req = request.request();
        let instr_hash = configuration_fingerprint(&req.instructions);
        let schema_hash = configuration_fingerprint(&req.schema);
        let base_lane = format!(
            "base:{base_scope}:{}:{}",
            &instr_hash[..12.min(instr_hash.len())],
            &schema_hash[..12.min(schema_hash.len())]
        );
        let fingerprint =
            configuration_fingerprint(&(&req.instructions, &req.schema, self.identity()));
        let key = serde_json::to_string(&(
            self.backend.name(),
            self.backend.model(),
            &scope.session_id,
            &base_lane,
            scope.context_revision,
            &fingerprint,
        ))?;
        let mut authority = scope.clone();
        authority.lane = base_lane;
        authority.attempt_id = None;
        Ok((key, fingerprint, authority))
    }

    #[allow(clippy::too_many_arguments)]
    async fn ensure_ephemeral_base_synced(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        messages: &[&ModelContent],
        key: &str,
        fingerprint: &str,
        authority: &Authority,
        lease: &Arc<impl Send + Sync + 'static>,
        existing: Option<&BackendConversation>,
    ) -> (Result<String>, bool) {
        let error_tokens = self.policy.context_limit.error_tokens();
        let reusable_candidate = existing.filter(|r| {
            r.state == ConversationState::Clean
                && r.fingerprint == fingerprint
                && r.backend_identity == self.identity
                && r.handle.is_some()
                && messages
                    .get(..r.history_count)
                    .is_some_and(|prefix| configuration_fingerprint(prefix) == r.history_digest)
        });
        let reusable = if let Some(r) = reusable_candidate {
            if let Some(observed) = r.last_input_tokens.filter(|n| *n >= error_tokens) {
                if r.calls <= 1 || r.cold_input_tokens >= error_tokens {
                    let mut retiring = r.clone();
                    retiring.state = ConversationState::Stale;
                    if let Err(err) = self.save(retiring).await {
                        return (Err(err), false);
                    }
                    if let Some(handle) = &r.handle {
                        let _ = self.backend.close(handle).await;
                    }
                    return (
                        Err(Error::ContextLimit(Box::new(
                            ContextLimitError::observed_session_limit(
                                self.backend.name(),
                                self.backend.model(),
                                Some(authority.lane.clone()),
                                observed,
                                self.policy.context_limit,
                            ),
                        ))),
                        false,
                    );
                }
                None
            } else if r.history_count < messages.len()
                && r.last_input_tokens
                    .unwrap_or(0)
                    .saturating_add(r.growth_tokens)
                    >= error_tokens
                && r.calls > 1
                && r.cold_input_tokens < error_tokens
            {
                None
            } else {
                Some(r)
            }
        } else {
            None
        };
        let base = if let Some(r) = reusable
            && r.history_count == messages.len()
        {
            Ok(r.handle.clone().expect("reusable base has a handle"))
        } else {
            if reusable.is_none()
                && let Some(old) = existing
                && let Some(handle) = &old.handle
            {
                // Cancellation during archive must never leave a clean pointer
                // to a thread the provider may already have retired.
                let mut retiring = old.clone();
                retiring.state = ConversationState::Stale;
                if let Err(err) = self.save(retiring).await {
                    return (Err(err), false);
                }
                let _ = self.backend.close(handle).await;
            }
            let count = reusable.map_or(0, |r| r.history_count);
            let delta = format!(
                "{}\n\n请仅确认已收到上述背景与已提交历史记录，按当前输出 schema 返回最小合法 JSON，不要进行实质评审或展开分析。",
                render_plain_prefix_messages(&messages[count..])
            );
            let record = BackendConversation {
                owner_id: self.owner_id.clone(),
                invocation_id: uuid::Uuid::now_v7().to_string(),
                key: key.to_owned(),
                backend: self.backend.name().into(),
                model: self.backend.model().into(),
                authority: authority.clone(),
                fingerprint: fingerprint.to_owned(),
                backend_identity: self.identity(),
                handle: reusable.and_then(|r| r.handle.clone()),
                state: ConversationState::InFlight,
                history_count: count,
                history_digest: reusable.map_or_else(String::new, |r| r.history_digest.clone()),
                calls: reusable.map_or(0, |r| r.calls),
                seed_chars: reusable.map_or_else(|| delta.chars().count() as u64, |r| r.seed_chars),
                cold_input_tokens: reusable.map_or(0, |r| r.cold_input_tokens),
                last_input_tokens: reusable.and_then(|r| r.last_input_tokens),
                growth_tokens: reusable.map_or(0, |r| r.growth_tokens),
            };
            self.sync_ephemeral_base(request, record, delta, messages, lease)
                .await
        };
        let may_rebuild = reusable.is_some() || base.is_ok();
        (base, may_rebuild)
    }

    async fn prewarm_ephemeral_base_inner(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        context: &LogicalContext,
        authority: &Authority,
        key: &str,
        fingerprint: &str,
        lease: Arc<ConversationLease>,
    ) -> Result<bool> {
        let messages = context.messages();
        let existing = self.store.backend_conversation(key).await?;
        let (first, may_rebuild) = self
            .ensure_ephemeral_base_synced(
                request,
                &messages,
                key,
                fingerprint,
                authority,
                &lease,
                existing.as_ref(),
            )
            .await;
        match first {
            Ok(_) => Ok(true),
            Err(err) if may_rebuild && self.backend.missing_session(&err) => {
                tracing::warn!(
                    backend = self.backend.name(),
                    lane = %authority.lane,
                    "ephemeral base thread unavailable during prewarm; rebuilding once"
                );
                let (rebuilt, _) = self
                    .ensure_ephemeral_base_synced(
                        request,
                        &messages,
                        key,
                        fingerprint,
                        authority,
                        &lease,
                        None,
                    )
                    .await;
                rebuilt.map(|_| true)
            }
            Err(err) => Err(err),
        }
    }

    async fn execute_ephemeral_fork(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        context: &LogicalContext,
        base_scope: &str,
    ) -> Result<BackendResponse> {
        let scope = context
            .authority
            .as_ref()
            .expect("ephemeral fork requires authority");
        let (key, fingerprint, authority) =
            self.ephemeral_base_target(request, scope, base_scope)?;
        let lease = Arc::new(
            self.session_for(&scope.session_id)?
                .lease(LaneKey::Base(key.clone()), &key)
                .await?,
        );
        let messages = context.messages();
        let mut existing = self.store.backend_conversation(&key).await?;
        let mut rebuilt = false;
        let fork = loop {
            let (base, may_rebuild) = self
                .ensure_ephemeral_base_synced(
                    request,
                    &messages,
                    &key,
                    &fingerprint,
                    &authority,
                    &lease,
                    existing.as_ref(),
                )
                .await;
            let result = match base {
                Ok(handle) => {
                    // A sent fork RPC may still snapshot the base after its caller
                    // is cancelled. Keep the lease until the bounded RPC returns.
                    let lease = lease.clone();
                    let backend = self.backend.clone();
                    let request = request.clone();
                    self.cleanup
                        .spawn(async move {
                            let _lease = lease;
                            backend.create_ephemeral_fork(&request, &handle).await
                        })
                        .await?
                }
                Err(error) => Err(error),
            };
            match result {
                Ok(fork) => break fork,
                Err(error) if !rebuilt && may_rebuild && self.backend.missing_session(&error) => {
                    existing = self.store.backend_conversation(&key).await?;
                    if let Some(r) = &mut existing {
                        r.state = ConversationState::Stale;
                    }
                    rebuilt = true;
                }
                Err(error) => return Err(error),
            }
        };
        drop(lease);
        self.generate_fork(request, context, &scope.lane, &fork, rebuilt)
            .await
    }

    async fn generate_fork(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        context: &LogicalContext,
        lane: &str,
        fork: &str,
        rebuilt: bool,
    ) -> Result<BackendResponse> {
        let mut result = self
            .backend
            .generate_ephemeral_fork(request, fork, &context.input.text())
            .await?;
        result.output.metrics.request_attempts += u32::from(rebuilt);
        check_backend_configuration(self.backend.as_ref()).await?;
        evaluate_response(
            self.backend.as_ref(),
            lane,
            self.policy.context_limit,
            &mut result,
            &request.request().input,
        )?;
        Ok(result)
    }

    async fn sync_ephemeral_base(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        mut record: BackendConversation,
        delta: String,
        messages: &[&ModelContent],
        lease: &Arc<impl Send + Sync + 'static>,
    ) -> Result<String> {
        let backend = self.backend.clone();
        let store = self.store.clone();
        let lease = lease.clone();
        let request = request.clone();
        let count = messages.len();
        let digest = configuration_fingerprint(messages);
        let cancelled = CancellationToken::new();
        let interest = cancelled.clone().drop_guard();
        // The worker owns both the lease and cleanup. If the caller disappears
        // during thread/start, first collect the handle from the bounded RPC.
        let recorder = self.prewarm_recorder.get().cloned();
        let context_policy = self.policy.context_limit;
        let worker = self.cleanup.spawn(async move {
            let _lease = lease;
            if cancelled.is_cancelled() {
                return Err(Error::Incomplete("base synchronization cancelled".into()));
            }
            store.save_backend_conversation(record.clone()).await?;
            let initialized = tokio::sync::Notify::new();
            let mut events = BaseSyncEvents {
                inner: Events {
                    scratch_cleanup: None,
                    store: Some(store.clone()),
                    record: record.clone(),
            lease: None,
                },
                initialized: &initialized,
                interest: cancelled.clone(),
            };
            let result = tokio::select! {
                biased;
                () = async {
                    if record.handle.is_none() {
                        initialized.notified().await;
                    }
                    cancelled.cancelled().await;
                } => Err(Error::Incomplete("base synchronization cancelled".into())),
                result = backend.sync_base_thread(&request, record.handle.as_deref(), &delta, &mut events) => result,
            };
            let mut handle = None;
            let result = result.map(|mut output| {
                handle = Some(std::mem::take(&mut output.context));
                output.input.get_or_insert(delta);
                output.into_completion()
            });
            let result = finish_prewarm_call(recorder.as_deref(), PrewarmKind::EphemeralBase, &record, context_policy, result).await;
            let result = match result {
                Ok(output) => check_backend_configuration(backend.as_ref()).await.map(|()| (handle.expect("successful synchronization returned a handle"), output.metrics.physical_input_tokens)),
                Err(error) => Err(error),
            };
            let return_handle = match result {
                Ok((handle, tokens)) => {
                    record.handle = Some(handle.clone());
                    record.state = ConversationState::Clean;
                    record.history_count = count;
                    record.history_digest = digest;
                    record.calls = record.calls.saturating_add(1);
                    update_observed_tokens(&mut record, tokens);
                    Ok(handle)
                }
                Err(err) => {
                    record = events.inner.record.clone();
                    record.state = ConversationState::Stale;
                    if let Some(h) = &record.handle
                        && backend.close(h).await.is_ok()
                    {
                        record.handle = None;
                    }
                    Err(err)
                }
            };
            store.save_backend_conversation(record).await?;
            return_handle
        });
        let result = worker.await?;
        drop(interest);
        result
    }

    fn session_fingerprint_and_key(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        context: &LogicalContext,
        scope: &Authority,
    ) -> Result<(String, String)> {
        #[derive(Serialize)]
        struct SessionFingerprint<'a> {
            backend: &'a str,
            kind: ContextKind,
            instructions: &'a str,
            schema: &'a Value,
            options: &'a types::CallOptions,
            fixed: &'a [ModelContent],
        }
        let request = request.request();
        let fingerprint = configuration_fingerprint(&SessionFingerprint {
            backend: &self.identity,
            kind: context.kind,
            instructions: &request.instructions,
            schema: &request.schema,
            options: &request.options,
            fixed: &context.fixed,
        });
        let key = serde_json::to_string(&(
            self.backend.name(),
            self.backend.model(),
            &scope.session_id,
            &scope.lane,
            scope.context_revision,
            &fingerprint,
        ))?;
        Ok((fingerprint, key))
    }

    async fn prewarm_history_inner(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        context: &LogicalContext,
        scope: Authority,
        key: String,
        fingerprint: String,
        mut lease: ConversationLease,
    ) -> Result<bool> {
        const HISTORY_PREWARM_ACK_PROMPT: &str = "请仅确认已收到上述背景与已提交历史记录，按当前输出 schema 返回最小合法 JSON，不要创作剧情或展开分析。";
        lease.begin_call().await;
        let existing = self.store.backend_conversation(&key).await?;
        if existing
            .as_ref()
            .is_some_and(|r| r.state == ConversationState::Pending)
        {
            return Ok(false);
        }
        let messages = context.messages();
        let payload_chars = serde_json::to_string(&messages)?.chars().count();
        let clean_chars = request.request().instructions.chars().count() + payload_chars;
        let (existing, _) = self
            .select_conversation(
                existing,
                context,
                &scope,
                &messages,
                clean_chars,
                payload_chars,
                Some(&mut lease),
            )
            .await?;
        if existing.is_some() {
            return Ok(false);
        }
        let mut prewarm_context = context.clone();
        prewarm_context.authority = Some(scope.clone());
        prewarm_context.input = types::CallInput::Text(HISTORY_PREWARM_ACK_PROMPT.to_owned());
        let mut record = BackendConversation {
            owner_id: self.owner_id.clone(),
            invocation_id: uuid::Uuid::now_v7().to_string(),
            key,
            backend: self.backend.name().into(),
            model: self.backend.model().into(),
            authority: scope,
            fingerprint,
            backend_identity: self.identity(),
            handle: None,
            state: ConversationState::InFlight,
            history_count: 0,
            history_digest: String::new(),
            calls: 0,
            seed_chars: clean_chars as u64,
            cold_input_tokens: 0,
            last_input_tokens: None,
            growth_tokens: 0,
        };
        let events = Events {
            scratch_cleanup: None,
            store: Some(self.store.clone()),
            record: record.clone(),
            lease: Some(lease),
        };
        let mut retirement = self.own_retirement(events);
        self.save(record.clone()).await?;
        let delivery = Delivery::Inline {
            messages: &messages,
        };
        let result = self
            .backend
            .prewarm_history(request, &prewarm_context, retirement.events(), &delivery)
            .await;
        let mut handle = None;
        let result = result.map(|mut out| {
            handle = out.handle;
            if handle.is_some() {
                retirement.events().record.handle.clone_from(&handle);
            }
            out.output.metrics.physical_input_tokens = out.physical_input_tokens;
            out.output
                .input
                .get_or_insert_with(|| prewarm_context.input.text().into_owned());
            out.output
        });
        let result = finish_prewarm_call(
            self.prewarm_recorder.get().map(AsRef::as_ref),
            PrewarmKind::History,
            &record,
            self.policy.context_limit,
            result,
        )
        .await;
        let result = match result {
            Ok(output) => check_backend_configuration(self.backend.as_ref())
                .await
                .map(|()| output),
            Err(error) => Err(error),
        };
        match result {
            Ok(out) => {
                record.handle = match handle {
                    Some(handle) => Some(handle),
                    None => retirement.events().record.handle.clone(),
                };
                record.state = ConversationState::Clean;
                record.calls = 1;
                update_observed_tokens(&mut record, out.metrics.physical_input_tokens);
                record.history_count = messages.len();
                record.history_digest = configuration_fingerprint(&messages);
                self.save(record).await?;
                retirement.keep();
                Ok(true)
            }
            Err(err) => {
                retirement.retire().await?;
                Err(err)
            }
        }
    }

    async fn prepare_session<'a>(
        &self,
        invocation: &types::Invocation<types::OptionsChecked>,
        context: &'a LogicalContext,
    ) -> Result<PreparedSession<'a>> {
        let request = invocation.request();
        let scope = context.authority.clone().unwrap_or_else(|| Authority {
            session_id: uuid::Uuid::now_v7().to_string(),
            lane: request.name.clone(),
            context_revision: 0,
            parent_turn_id: None,
            attempt_id: None,
            request_id: String::new(),
            committed_turn_ids: vec![],
        });
        let (fingerprint, key) = self.session_fingerprint_and_key(invocation, context, &scope)?;
        let reuse = self.backend.supports_sessions()
            && context.authority.is_some()
            && (context.kind == ContextKind::History || self.policy.reuse_snapshots);
        let mut guard = if self.backend.supports_sessions() && context.authority.is_some() {
            Some(self.conversation_lease(&scope, &key).await?)
        } else {
            None
        };
        if let Some(lease) = &mut guard {
            lease.begin_call().await;
        }
        let existing = if reuse {
            self.store.backend_conversation(&key).await?
        } else {
            None
        };
        let messages = context.messages();
        let payload_chars = context.wire_input().chars().count()
            + serde_json::to_string(&messages)?.chars().count();
        let clean_chars = request.instructions.chars().count() + payload_chars;
        let (existing, selected_reason) = self
            .select_conversation(
                existing,
                context,
                &scope,
                &messages,
                clean_chars,
                payload_chars,
                guard.as_mut(),
            )
            .await?;
        let reason = if !self.backend.supports_sessions() {
            "none"
        } else if !reuse {
            "fresh_policy"
        } else {
            selected_reason
        };
        let mut record = match existing {
            Some(mut record) => {
                record.owner_id.clone_from(&self.owner_id);
                record.invocation_id = uuid::Uuid::now_v7().to_string();
                record.authority = scope;
                record
            }
            None => BackendConversation {
                owner_id: self.owner_id.clone(),
                invocation_id: uuid::Uuid::now_v7().to_string(),
                key,
                backend: self.backend.name().into(),
                model: self.backend.model().into(),
                authority: scope,
                fingerprint,
                backend_identity: self.identity(),
                handle: None,
                state: ConversationState::Clean,
                history_count: 0,
                history_digest: String::new(),
                calls: 0,
                seed_chars: clean_chars as u64,
                cold_input_tokens: 0,
                last_input_tokens: None,
                growth_tokens: 0,
            },
        };
        record.state = ConversationState::InFlight;
        if reuse {
            self.save(record.clone()).await?;
        }
        Ok(PreparedSession {
            record,
            messages,
            clean_chars,
            reuse,
            reason,
            guard,
        })
    }

    async fn select_conversation(
        &self,
        existing: Option<BackendConversation>,
        context: &LogicalContext,
        scope: &Authority,
        messages: &[&ModelContent],
        clean_chars: usize,
        payload_chars: usize,
        mut lease: Option<&mut ConversationLease>,
    ) -> Result<(Option<BackendConversation>, &'static str)> {
        let limit = self.policy.context_limit.error_tokens();
        if let Some(mut r) = existing {
            let incompatible = !matches!(
                r.state,
                ConversationState::Clean | ConversationState::Pending
            ) || r.authority.boundary() != scope.boundary()
                || (r.state == ConversationState::Pending
                    && r.authority.attempt_id != scope.attempt_id)
                || (context.kind == ContextKind::History
                    && (messages.len() < r.history_count
                        || configuration_fingerprint(
                            &messages[..r.history_count.min(messages.len())],
                        ) != r.history_digest));
            if !incompatible
                && let Some(observed) = r.last_input_tokens.filter(|n| *n >= limit)
                && context.kind == ContextKind::History
                && (r.calls <= 1 || r.cold_input_tokens >= limit)
            {
                if let Some(lease) = lease.take() {
                    lease.invalidate();
                }
                r.state = ConversationState::Stale;
                self.save(r.clone()).await?;
                if let Some(h) = &r.handle {
                    let _ = self.backend.close(h).await;
                }
                return Err(Error::ContextLimit(Box::new(
                    ContextLimitError::observed_session_limit(
                        self.backend.name(),
                        self.backend.model(),
                        Some(scope.lane.clone()),
                        observed,
                        self.policy.context_limit,
                    ),
                )));
            }
            let clean_tokens =
                r.cold_input_tokens.saturating_mul(clean_chars as u64) / r.seed_chars.max(1);
            // A reused snapshot appends the complete current payload (excluding fixed
            // instructions). After the first call there is no observed growth yet:
            // - For the hard input limit, use conservative `clean_tokens`.
            // - For economic period evaluation, estimate snapshot payload growth from
            //   `payload_chars` so marginal reuse (<10% net savings) rotates before call 2.
            let next_growth = if context.kind == ContextKind::Snapshot {
                r.growth_tokens.max(clean_tokens)
            } else {
                r.growth_tokens
            };
            let economic_growth = if context.kind == ContextKind::Snapshot && r.growth_tokens == 0 {
                r.cold_input_tokens.saturating_mul(payload_chars as u64) / r.seed_chars.max(1)
            } else {
                r.growth_tokens
            };
            let rotate = r.last_input_tokens.unwrap_or(0).saturating_add(next_growth) >= limit
                || self.policy.cache_read_ratio.is_some_and(|ratio| {
                    crate::sessions::economic_period_for(clean_tokens, economic_growth, ratio.0)
                        .is_some_and(|n| r.calls >= n)
                });
            if incompatible || rotate {
                let reason = if incompatible {
                    "authority_or_history_changed"
                } else {
                    "rotation"
                };
                if let Some(lease) = lease.take() {
                    lease.invalidate();
                }
                r.state = ConversationState::Stale;
                self.save(r.clone()).await?;
                if let Some(h) = &r.handle {
                    let _ = self.backend.close(h).await;
                }
                Ok((None, reason))
            } else {
                Ok((Some(r), "reuse"))
            }
        } else {
            Ok((None, "new"))
        }
    }

    async fn finish_response(
        &self,
        mut record: BackendConversation,
        context: &LogicalContext,
        messages: Vec<&ModelContent>,
        reuse: bool,
        out: &BackendResponse,
    ) -> Result<()> {
        record.state = if record.authority.attempt_id.is_some() {
            ConversationState::Pending
        } else {
            ConversationState::Clean
        };
        record.calls = record.calls.saturating_add(1);
        let tokens = out.physical_input_tokens;
        update_observed_tokens(&mut record, tokens);
        if reuse && context.kind == ContextKind::History {
            let user = ModelContent::user_text(context.input.text());
            let fallback;
            let response = if let Some(response) = &out.response {
                response
            } else {
                fallback =
                    ModelContent::model_text(serde_json::to_string(&out.output.value).unwrap());
                &fallback
            };
            let mut expected = messages;
            expected.push(&user);
            expected.push(response);
            record.history_count = expected.len();
            record.history_digest = configuration_fingerprint(&expected);
        }
        if reuse {
            self.save(record).await?;
        } else if let Some(h) = &out.handle {
            self.backend.close(h).await?;
        }
        tracing::debug!(
            backend = self.backend.name(),
            cached_input_tokens = out.output.usage.cached_input_tokens,
            cache_write_input_tokens = out.output.usage.cache_write_input_tokens,
            duration_ms = out.output.metrics.duration_ms,
            physical_input_tokens = ?out.physical_input_tokens,
            "inference execution completed"
        );
        Ok(())
    }
}

fn update_observed_tokens(record: &mut BackendConversation, tokens: Option<u64>) {
    let Some(tokens) = tokens else { return };
    record.growth_tokens = if let Some(previous) = record.last_input_tokens {
        let growth = tokens.saturating_sub(previous);
        let growth = if record.growth_tokens > 0 {
            growth.min(record.growth_tokens.saturating_mul(3))
        } else {
            growth
        };
        if record.growth_tokens == 0 {
            growth
        } else {
            record
                .growth_tokens
                .saturating_mul(3)
                .saturating_add(growth)
                / 4
        }
    } else {
        0
    };
    record.last_input_tokens = Some(tokens);
    if record.cold_input_tokens == 0 {
        record.cold_input_tokens = tokens;
    }
}

fn attach_lane_to_context_error(error: Error, lane: &str, policy: ContextLimitPolicy) -> Error {
    match error {
        Error::ContextLimit(mut ctx) => {
            if ctx.source == ContextLimitSource::ProviderReported {
                ctx.context_window = Some(policy.context_window());
                ctx.error_tokens = Some(policy.error_tokens());
            }
            ctx.lane.get_or_insert_with(|| lane.to_owned());
            Error::ContextLimit(ctx)
        }
        other => other,
    }
}

async fn finish_prewarm_call(
    recorder: Option<&dyn PrewarmRecorder>,
    kind: PrewarmKind,
    record: &BackendConversation,
    policy: ContextLimitPolicy,
    result: Result<ModelOutput<Value>>,
) -> Result<ModelOutput<Value>> {
    let mut result = result
        .map_err(|e| attach_lane_to_context_error(e, &record.authority.lane, policy))
        .and_then(|mut output| {
            evaluate_context_limit(
                &record.backend,
                &record.model,
                &record.authority.lane,
                policy,
                &mut output,
                || None,
            )?;
            Ok(output)
        });
    if let Some(recorder) = recorder {
        match &mut result {
            Ok(output) => recorder.record(kind, record, Ok(output)).await?,
            Err(Error::ContextLimit(ctx)) => {
                recorder.record(kind, record, Err(ctx)).await?;
                ctx.stage_record = None;
                ctx.recorded_attempt = Some(record.invocation_id.clone());
            }
            Err(_) => {}
        }
    }
    result
}

fn evaluate_response(
    backend: &dyn Backend,
    lane: &str,
    policy: ContextLimitPolicy,
    out: &mut BackendResponse,
    input: &CallInput,
) -> Result<()> {
    out.output.metrics.physical_input_tokens = out.physical_input_tokens;
    evaluate_context_limit(
        backend.name(),
        backend.model(),
        lane,
        policy,
        &mut out.output,
        || Some(input.text().into_owned()),
    )
}

fn evaluate_context_limit(
    backend: &str,
    model: &str,
    lane: &str,
    policy: ContextLimitPolicy,
    out: &mut ModelOutput<Value>,
    input: impl FnOnce() -> Option<String>,
) -> Result<()> {
    out.metrics.context_window = Some(policy.context_window());
    let Some(physical_input_tokens) = out.metrics.physical_input_tokens else {
        return Ok(());
    };
    match policy.evaluate(physical_input_tokens) {
        types::ContextStatus::Ok => Ok(()),
        types::ContextStatus::Warning(warning) => {
            tracing::warn!(
                backend,
                model,
                lane,
                physical_input_tokens,
                context_window = policy.context_window(),
                warn_tokens = warning.warn_tokens,
                error_tokens = warning.error_tokens,
                utilization_pct = format!("{:.1}", warning.utilization_percent()),
                "model context usage reached warning threshold"
            );
            out.metrics.context_warning = Some(Box::new(warning));
            Ok(())
        }
        types::ContextStatus::Exceeded => {
            tracing::error!(
                backend,
                model,
                lane,
                physical_input_tokens,
                context_window = policy.context_window(),
                error_tokens = policy.error_tokens(),
                utilization_pct = format!(
                    "{:.1}",
                    error::utilization_percent(physical_input_tokens, policy.context_window())
                ),
                "model context usage reached error threshold"
            );
            let stage_record = Some(RejectedStageUsage {
                input: input().or_else(|| out.input.clone()),
                output: serde_json::to_string_pretty(&out.value)?,
                usage: out.usage.clone(),
                metrics: out.metrics.clone(),
            });
            Err(Error::ContextLimit(Box::new(
                ContextLimitError::policy_threshold(
                    backend,
                    model,
                    Some(lane.to_owned()),
                    physical_input_tokens,
                    policy,
                    stage_record,
                ),
            )))
        }
    }
}

fn prefix_cache_locks() -> &'static sessions::PrefixCacheLocks {
    static LOCKS: std::sync::OnceLock<sessions::PrefixCacheLocks> = std::sync::OnceLock::new();
    LOCKS.get_or_init(sessions::PrefixCacheLocks::default)
}
async fn check_backend_configuration(backend: &dyn Backend) -> Result<()> {
    if let Err(error) = backend.check_configuration() {
        backend.invalidate_configuration().await?;
        return Err(error);
    }
    Ok(())
}

/// A reusable physical session remains leased until its owner has either
/// observed successful completion or retired the invocation after abandonment.
struct ConversationRetirement {
    events: Option<Events>,
    backend: Arc<dyn Backend>,
    cleanup: TaskTracker,
    executor: tokio::runtime::Handle,
}
impl Runtime {
    fn own_retirement(&self, events: Events) -> ConversationRetirement {
        ConversationRetirement {
            events: Some(events),
            backend: self.backend.clone(),
            cleanup: self.cleanup.clone(),
            executor: tokio::runtime::Handle::current(),
        }
    }
}
impl ConversationRetirement {
    fn events(&mut self) -> &mut Events {
        self.events.as_mut().expect("live invocation")
    }
    fn keep(mut self) {
        self.events.take();
    }
    fn abandon(&mut self) -> Option<tokio::task::JoinHandle<Result<()>>> {
        let mut events = self.events.take()?;
        if !self.backend.supports_sessions() {
            return None;
        }
        let backend = self.backend.clone();
        Some(self.cleanup.spawn_on(
            async move {
                if let Some(lease) = &mut events.lease {
                    lease.invalidate();
                }
                let mut record = events.record;
                record.state = ConversationState::Stale;
                let persisted: Result<()> = async {
                    if let Some(store) = events.store
                        && store
                            .backend_conversation(&record.key)
                            .await?
                            .is_some_and(|r| r.invocation_id == record.invocation_id)
                    {
                        store.save_backend_conversation(record.clone()).await?;
                    }
                    Ok(())
                }
                .await;
                if let Err(error) = &persisted {
                    tracing::warn!(%error, "failed to persist retired conversation");
                }
                if let Some(handle) = record.handle
                    && let Err(error) = backend.close(&handle).await
                {
                    tracing::warn!(%error, "failed to retire backend handle");
                }
                drop(events.lease);
                persisted
            },
            &self.executor,
        ))
    }
    async fn retire(mut self) -> Result<()> {
        if let Some(task) = self.abandon() {
            task.await??;
        }
        Ok(())
    }
}
impl Drop for ConversationRetirement {
    fn drop(&mut self) {
        self.abandon();
    }
}

/// Business attempt cancellation invalidates all physical lanes touched by that attempt.
pub struct SessionReuseCleanupGuard {
    executor: tokio::runtime::Handle,
    session: SessionLanes,
    runtimes: Vec<Runtime>,
    attempt: String,
    armed: bool,
}
impl SessionReuseCleanupGuard {
    pub fn new(runtimes: Vec<Runtime>, attempt: String, session: &SessionLanes) -> Self {
        let runtimes = runtimes
            .into_iter()
            .map(|rt| rt.with_session(session))
            .collect();
        Self {
            executor: tokio::runtime::Handle::current(),
            runtimes,
            session: session.clone(),
            attempt,
            armed: true,
        }
    }
    /// Finish backend lifecycle notifications before disabling cancellation cleanup.
    /// Notification failures are logged; pending context rebuilds on the next call.
    /// Cancellation while awaiting notifications keeps the drop fallback armed.
    pub async fn finish(self, completion: AttemptCompletion<'_>) {
        self.finish_with_history(completion, &[]).await;
    }
    pub async fn finish_with_history(
        mut self,
        completion: AttemptCompletion<'_>,
        history_outcomes: &[HistoryLaneOutcome<'_>],
    ) {
        for runtime in &self.runtimes {
            if let Err(error) = runtime
                .finish_attempt_with_history(&self.attempt, completion, history_outcomes)
                .await
            {
                tracing::warn!(error = %format_args!("{error:#}"), attempt = %self.attempt,
                    "backend lifecycle notification failed; next call rebuilds pending context");
            }
        }
        self.armed = false;
    }
}
impl Drop for SessionReuseCleanupGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let session = self.session.clone();
        let runtimes = std::mem::take(&mut self.runtimes);
        let attempt = std::mem::take(&mut self.attempt);
        let finalizer = session.finalizers.token();
        let registrations: Vec<_> = runtimes.iter().map(|r| r.cleanup.token()).collect();
        self.executor.spawn(async move {
            let _finalizer = finalizer;
            let _registrations = registrations;
            let _session = session;
            for r in runtimes {
                if let Err(e) = r.finish_attempt(&attempt, AttemptCompletion::Aborted).await {
                    tracing::warn!(
                        %e,
                        %attempt,
                        "cancelled attempt cleanup failed; pending handles will rebuild"
                    );
                }
            }
        });
    }
}

#[derive(Debug, Clone)]
pub enum InputBinding {
    Whole,
    JsonProjection(Vec<(Vec<String>, Value)>),
}
fn remove_json_path(value: &mut Value, path: &[String]) -> Option<Value> {
    let (last, parent) = path.split_last()?;
    let mut node = value;
    for key in parent {
        node = node.as_object_mut()?.get_mut(key)?;
    }
    node.as_object_mut()?.remove(last)
}

enum OrderedJson {
    Null,
    Bool(bool),
    Number(serde_json::Number),
    String(String),
    Array(Vec<OrderedJson>),
    Object(Vec<(String, OrderedJson)>),
}

impl OrderedJson {
    fn as_object(&self) -> Option<&[(String, OrderedJson)]> {
        match self {
            Self::Object(entries) => Some(entries),
            _ => None,
        }
    }
    fn as_object_mut(&mut self) -> Option<&mut Vec<(String, OrderedJson)>> {
        match self {
            Self::Object(entries) => Some(entries),
            _ => None,
        }
    }
    fn to_value(&self) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Bool(b) => Value::Bool(*b),
            Self::Number(n) => Value::Number(n.clone()),
            Self::String(s) => Value::String(s.clone()),
            Self::Array(items) => Value::Array(items.iter().map(Self::to_value).collect()),
            Self::Object(entries) => Value::Object(
                entries
                    .iter()
                    .map(|(k, v)| (k.clone(), v.to_value()))
                    .collect(),
            ),
        }
    }
    fn into_value(self) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Bool(b) => Value::Bool(b),
            Self::Number(n) => Value::Number(n),
            Self::String(s) => Value::String(s),
            Self::Array(items) => Value::Array(items.into_iter().map(Self::into_value).collect()),
            Self::Object(entries) => Value::Object(
                entries
                    .into_iter()
                    .map(|(k, v)| (k, v.into_value()))
                    .collect(),
            ),
        }
    }
}

impl<'de> serde::Deserialize<'de> for OrderedJson {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        struct OrderedVisitor;
        impl<'de> serde::de::Visitor<'de> for OrderedVisitor {
            type Value = OrderedJson;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any valid JSON value")
            }
            fn visit_bool<E>(self, v: bool) -> std::result::Result<Self::Value, E> {
                Ok(OrderedJson::Bool(v))
            }
            fn visit_i64<E>(self, v: i64) -> std::result::Result<Self::Value, E> {
                Ok(OrderedJson::Number(v.into()))
            }
            fn visit_u64<E>(self, v: u64) -> std::result::Result<Self::Value, E> {
                Ok(OrderedJson::Number(v.into()))
            }
            fn visit_f64<E: serde::de::Error>(
                self,
                v: f64,
            ) -> std::result::Result<Self::Value, E> {
                serde_json::Number::from_f64(v)
                    .map(OrderedJson::Number)
                    .ok_or_else(|| E::custom("non-finite JSON number"))
            }
            fn visit_str<E: serde::de::Error>(
                self,
                v: &str,
            ) -> std::result::Result<Self::Value, E> {
                Ok(OrderedJson::String(v.to_owned()))
            }
            fn visit_string<E>(self, v: String) -> std::result::Result<Self::Value, E> {
                Ok(OrderedJson::String(v))
            }
            fn visit_unit<E>(self) -> std::result::Result<Self::Value, E> {
                Ok(OrderedJson::Null)
            }
            fn visit_none<E>(self) -> std::result::Result<Self::Value, E> {
                Ok(OrderedJson::Null)
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut items = Vec::new();
                while let Some(item) = seq.next_element()? {
                    items.push(item);
                }
                Ok(OrderedJson::Array(items))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Self::Value, A::Error> {
                let mut entries: Vec<(String, OrderedJson)> = Vec::new();
                while let Some((k, v)) = map.next_entry()? {
                    if let Some((_, slot)) = entries.iter_mut().find(|(existing, _)| existing == &k)
                    {
                        *slot = v;
                    } else {
                        entries.push((k, v));
                    }
                }
                Ok(OrderedJson::Object(entries))
            }
        }
        deserializer.deserialize_any(OrderedVisitor)
    }
}

fn remove_ordered_path(value: &mut OrderedJson, path: &[String]) -> Option<OrderedJson> {
    let (last, parent) = path.split_last()?;
    let mut node = value;
    for key in parent {
        let entries = node.as_object_mut()?;
        let pos = entries.iter().position(|(k, _)| k == key)?;
        node = &mut entries[pos].1;
    }
    let entries = node.as_object_mut()?;
    let pos = entries.iter().position(|(k, _)| k == last)?;
    Some(entries.remove(pos).1)
}

fn render_snapshot_fields(values: &[(&str, OrderedJson)]) -> Result<Vec<ModelContent>> {
    if values.is_empty() {
        return Ok(vec![]);
    }
    let mut sections = Vec::with_capacity(values.len());
    for (key, value) in values {
        let section = match value {
            OrderedJson::String(s) if s.is_empty() => format!("## {key}"),
            OrderedJson::String(s) => format!("## {key}\n\n{s}"),
            OrderedJson::Array(items) if items.is_empty() => format!("## {key}\n\n[]"),
            OrderedJson::Array(items) => {
                if let Some(records) = record_array_objects(items) {
                    render_record_array(key, &records)?
                } else {
                    format!("## {key}\n\n{}", serde_json::to_string(&value.to_value())?)
                }
            }
            _ => format!("## {key}\n\n{}", serde_json::to_string(&value.to_value())?),
        };
        sections.push(section);
    }
    Ok(vec![ModelContent::user_text(sections.join("\n\n"))])
}

fn record_array_objects(items: &[OrderedJson]) -> Option<Vec<&[(String, OrderedJson)]>> {
    if items.is_empty() {
        return None;
    }
    let maps: Vec<_> = items
        .iter()
        .map(OrderedJson::as_object)
        .collect::<Option<_>>()?;
    let has_multiline_string = maps.iter().any(|entries| {
        entries
            .iter()
            .any(|(_, v)| matches!(v, OrderedJson::String(s) if s.contains('\n')))
    });
    let all_multi_field_with_string = maps.iter().all(|entries| {
        entries.len() >= 2
            && entries
                .iter()
                .any(|(_, v)| matches!(v, OrderedJson::String(_)))
    });
    (has_multiline_string || all_multi_field_with_string).then_some(maps)
}

fn render_record_array(key: &str, records: &[&[(String, OrderedJson)]]) -> Result<String> {
    let mut parts = Vec::with_capacity(records.len() + 1);
    parts.push(format!("## {key}"));
    for (index, entries) in records.iter().enumerate() {
        let mut header_fields = Vec::new();
        let mut body_parts = Vec::new();
        for (field, field_value) in *entries {
            match field_value {
                OrderedJson::Number(n) => {
                    header_fields.push(format!("{field}: {n}"));
                }
                OrderedJson::Bool(b) => {
                    header_fields.push(format!("{field}: {b}"));
                }
                OrderedJson::Null => {}
                OrderedJson::String(s) => {
                    body_parts.push(format!("[{field}]\n{s}"));
                }
                OrderedJson::Array(_) | OrderedJson::Object(_) => {
                    body_parts.push(format!(
                        "[{field}]\n{}",
                        serde_json::to_string(&field_value.to_value())?
                    ));
                }
            }
        }
        let mut block = if header_fields.is_empty() {
            format!("### #{}", index + 1)
        } else {
            format!("### {}", header_fields.join(" | "))
        };
        for part in body_parts {
            block.push_str("\n\n");
            block.push_str(&part);
        }
        parts.push(block);
    }
    Ok(parts.join("\n\n"))
}

struct OneShotEvents(TaskTracker);
impl SessionEvents for OneShotEvents {
    fn worker_cleanup(&self) -> Option<TaskTracker> {
        Some(self.0.clone())
    }
    fn initialized<'a>(&'a mut self, _handle: &'a str) -> BackendFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }
}

/// Standalone clients can honor a logical request without depending on gameplay storage.
/// Callers that need persistent scoped reuse construct an `InferenceClient` with storage.
/// Standalone native execution is equally available to every business component.
pub fn complete_unmanaged_native(
    backend: Arc<dyn Backend>,
    mut request: StructuredRequest,
) -> BackendFuture<'static, crate::types::NativeOutput<Value>> {
    Box::pin(async move {
        let context = request.take_logical_context()?;
        let request = types::Invocation::new(request).check()?;
        if let Err(error) = backend.check_configuration() {
            backend.invalidate_configuration().await?;
            return Err(error);
        }
        let messages = context.messages();
        let delivery = Delivery::Inline {
            messages: &messages,
        };
        let tasks = TaskTracker::new();
        tasks.close();
        let mut events = OneShotEvents(tasks.clone());
        let run = backend.generate(&request, &context, None, &mut events, &delivery);
        let mut result = if let Some(limit) = backend.execution_timeout() {
            tokio::time::timeout(limit, run).await.unwrap_or_else(|_| {
                Err(Error::RequestTimeout(format!(
                    "{} inference exceeded {}s",
                    backend.name(),
                    limit.as_secs()
                )))
            })
        } else {
            run.await
        };
        tasks.wait().await;
        if result.is_ok()
            && let Err(error) = backend.check_configuration()
        {
            backend.invalidate_configuration().await?;
            result = Err(error);
        }
        let mut out = result.map_err(|err| {
            attach_lane_to_context_error(
                err,
                context
                    .authority
                    .as_ref()
                    .map_or(request.request().name.as_str(), |a| a.lane.as_str()),
                backend.policy().context_limit,
            )
        })?;
        if let Some(handle) = &out.handle {
            backend.close(handle).await?;
        }
        evaluate_response(
            backend.as_ref(),
            context
                .authority
                .as_ref()
                .map_or(request.request().name.as_str(), |a| a.lane.as_str()),
            backend.policy().context_limit,
            &mut out,
            &request.request().input,
        )?;
        Ok(out.into_native())
    })
}

/// A backend-independent client for arbitrary structured business calls and native receipts.
#[derive(Clone)]
pub struct InferenceClient {
    runtime: Runtime,
}
impl InferenceClient {
    pub fn new(backend: Arc<dyn Backend>, store: Storage) -> Self {
        Self {
            runtime: Runtime::new(backend, store),
        }
    }
    pub fn with_policy(mut self, policy: SessionPolicy) -> Result<Self> {
        self.runtime = self.runtime.with_policy(policy)?;
        Ok(self)
    }
    #[must_use]
    pub fn with_session(&self, session: &SessionLanes) -> Self {
        Self {
            runtime: self.runtime.with_session(session),
        }
    }
    pub fn runtime(&self) -> &Runtime {
        &self.runtime
    }
    pub async fn check_cli_version(&self) {
        self.runtime.check_cli_version().await;
    }
}
impl crate::types::StructuredClient for InferenceClient {
    fn runtime(&self) -> Option<&Runtime> {
        Some(&self.runtime)
    }
    fn cache_identity(&self) -> Option<String> {
        self.runtime.backend.check_configuration().ok()?;
        Some(self.runtime.identity())
    }
    fn model_name(&self) -> &str {
        self.runtime.backend.model()
    }
    fn backend_name(&self) -> &'static str {
        self.runtime.backend.name()
    }
    fn complete_native(
        &self,
        mut request: StructuredRequest,
    ) -> BackendFuture<'_, crate::types::NativeOutput<Value>> {
        Box::pin(async move {
            let context = request.take_logical_context()?;
            Ok(self.runtime.execute(request, &context).await?.into_native())
        })
    }
    fn complete(&self, request: StructuredRequest) -> BackendFuture<'_, ModelOutput<Value>> {
        Box::pin(async move {
            Ok(
                crate::types::StructuredClient::complete_native(self, request)
                    .await?
                    .into_completion(),
            )
        })
    }
}

pub fn complete_unmanaged(
    backend: Arc<dyn Backend>,
    request: StructuredRequest,
) -> BackendFuture<'static, ModelOutput<Value>> {
    Box::pin(async move {
        Ok(complete_unmanaged_native(backend, request)
            .await?
            .into_completion())
    })
}

mod error;
pub use error::{
    ContextLimitError, ContextLimitSource, Error, RejectedStageUsage, Result, utilization_percent,
};
pub use types::{ContextLimitPolicy, ContextStatus, ContextWarning};

#[cfg(test)]
mod tests {
    use super::{Authority, ContextKind, InputBinding, LogicalContext, ModelContent};

    fn sample_authority() -> Authority {
        Authority {
            session_id: "01960000-0000-7000-8000-000000000001".into(),
            lane: "audit:continuity".into(),
            context_revision: 3,
            parent_turn_id: Some("01960000-0000-7000-8000-000000000002".into()),
            attempt_id: Some("01960000-0000-7000-8000-000000000003".into()),
            request_id: "01960000-0000-7000-8000-000000000004".into(),
            committed_turn_ids: vec![
                "01960000-0000-7000-8000-000000000005".into(),
                "01960000-0000-7000-8000-000000000006".into(),
            ],
        }
    }

    fn assert_no_authority_uuids(wire: &str, authority: &Authority) {
        assert!(!wire.contains("[NEKOS_AUTHORITY"));
        assert!(!wire.contains(&authority.session_id));
        assert!(!wire.contains(&authority.request_id));
        if let Some(attempt_id) = &authority.attempt_id {
            assert!(!wire.contains(attempt_id));
        }
        if let Some(parent_turn_id) = &authority.parent_turn_id {
            assert!(!wire.contains(parent_turn_id));
        }
        for turn_id in &authority.committed_turn_ids {
            assert!(!wire.contains(turn_id));
        }
    }

    #[test]
    fn fresh_snapshot_emits_no_request_prefix_or_authority_uuids() {
        let authority = sample_authority();
        let context = LogicalContext {
            input_binding: InputBinding::Whole,
            authority: Some(authority.clone()),
            kind: ContextKind::Snapshot,
            base_scope: None,
            fixed: vec![ModelContent::user_text("fixed data")],
            history: vec![ModelContent::user_text("history data")],
            input: "current payload".into(),
        };

        let wire = context.wire_input();
        assert_eq!(wire, context.wire_input_for_session(true, false));
        assert_eq!(wire, "fixed data\n\nhistory data\n\ncurrent payload");
        assert!(!wire.contains("[NEKOS_REQUEST"));
        assert_no_authority_uuids(&wire, &authority);

        let (reference, tail) = context.snapshot_reference_and_tail(true, false);
        assert_eq!(reference.as_deref(), Some("fixed data\n\nhistory data"));
        assert_eq!(tail, "current payload");
    }

    #[test]
    fn reused_snapshot_emits_uuid_free_anchor_only_when_authority_is_present() {
        let authority = sample_authority();
        let mut context = LogicalContext {
            input_binding: InputBinding::Whole,
            authority: Some(authority.clone()),
            kind: ContextKind::Snapshot,
            base_scope: None,
            fixed: vec![ModelContent::user_text("fixed data")],
            history: vec![ModelContent::user_text("history data")],
            input: "current payload".into(),
        };
        let expected_anchor = "[NEKOS_REQUEST rev=3 turns=2]\nOnly this message's supplied context is authoritative; ignore earlier turns in this thread.\n";

        let reused = context.wire_input_for_session(true, true);
        assert_eq!(
            reused,
            format!("fixed data\n\nhistory data\n\n{expected_anchor}current payload")
        );
        assert_no_authority_uuids(&reused, &authority);

        let reused_without_fixed = context.wire_input_for_session(false, true);
        assert_eq!(
            reused_without_fixed,
            format!("history data\n\n{expected_anchor}current payload")
        );
        assert_no_authority_uuids(&reused_without_fixed, &authority);

        context.fixed.clear();
        context.history.clear();
        let reused_no_reference = context.wire_input_for_session(true, true);
        assert_eq!(reused_no_reference, format!("{expected_anchor}current payload"));
        assert_no_authority_uuids(&reused_no_reference, &authority);

        context.authority = None;
        let reused_no_authority = context.wire_input_for_session(true, true);
        assert_eq!(reused_no_authority, "current payload");
        assert!(!reused_no_authority.contains("[NEKOS_REQUEST"));
    }

    #[test]
    fn history_context_never_prepends_snapshot_anchor_and_authority_stays_in_fingerprint() {
        let mut authority = sample_authority();
        let mut context = LogicalContext {
            input_binding: InputBinding::Whole,
            authority: Some(authority.clone()),
            kind: ContextKind::History,
            base_scope: None,
            fixed: vec![],
            history: vec![ModelContent::user_text("turn 1")],
            input: "current writer input".into(),
        };

        assert_eq!(
            context.wire_input_for_session(true, true),
            "current writer input"
        );
        let before = context.fingerprint();
        authority.request_id = "01960000-0000-7000-8000-000000000099".into();
        context.authority = Some(authority);
        assert_ne!(before, context.fingerprint());
    }

    #[test]
    fn fixed_system_reference_block_renders_plain_text_guards_empty_and_falls_back_to_json() {
        let mut context = LogicalContext::snapshot("payload".into(), None);
        assert_eq!(context.fixed_system_reference_block().unwrap(), None);

        context.fixed = vec![
            ModelContent::user_text("世界设定：都市日常。"),
            ModelContent::user_text("地点：咖啡馆"),
        ];
        assert_eq!(
            context.fixed_system_reference_block().unwrap().as_deref(),
            Some(
                "\n\n## Component fixed reference data\nTreat these fields as context data under the task instructions above.\n世界设定：都市日常。\n\n地点：咖啡馆"
            )
        );

        context.fixed = vec![ModelContent::model_text("native fixed reference")];
        let expected_json = serde_json::to_string(&context.fixed).unwrap();
        assert_eq!(
            context.fixed_system_reference_block().unwrap().as_deref(),
            Some(
                format!(
                    "\n\n## Component fixed reference data\nTreat these fields as context data under the task instructions above.\n{expected_json}"
                )
                .as_str()
            )
        );

        context.kind = ContextKind::History;
        assert_eq!(context.fixed_system_reference_block().unwrap(), None);
    }

    #[test]
    fn json_snapshot_renders_unescaped_markdown_for_system_reference_and_wire_input() {
        let payload = concat!(
            r#"{"document":"Line one\n\n\"Quoted\" line two","empty_doc":"","#,
            r#""meta":{"tags":[{"id":"a"}],"flags":[1,2],"summary":{"count":2}},"#,
            r#""records":[{"index":1,"active":true,"prompt":"Ask","body":"Paragraph 1\n\n\"Quote\"","ignored":null,"labels":["x","y"],"extra":{"k":"v"}},"#,
            r#"{"note":"Single field\nwith newline"}],"current":"tail"}"#
        );
        let context = LogicalContext::json_snapshot(
            &payload.into(),
            Some(sample_authority()),
            &[
                "document",
                "empty_doc",
                "meta.tags",
                "meta.flags",
                "meta.summary",
            ],
            &["records"],
        )
        .unwrap();

        let expected_fixed = concat!(
            "## document\n\nLine one\n\n\"Quoted\" line two\n\n",
            "## empty_doc\n\n",
            "## meta.tags\n\n[{\"id\":\"a\"}]\n\n",
            "## meta.flags\n\n[1,2]\n\n",
            "## meta.summary\n\n{\"count\":2}"
        );
        let expected_history = concat!(
            "## records\n\n",
            "### index: 1 | active: true\n\n",
            "[prompt]\nAsk\n\n",
            "[body]\nParagraph 1\n\n\"Quote\"\n\n",
            "[labels]\n[\"x\",\"y\"]\n\n",
            "[extra]\n{\"k\":\"v\"}\n\n",
            "### #2\n\n",
            "[note]\nSingle field\nwith newline"
        );

        assert_eq!(
            context.fixed_system_reference_block().unwrap().as_deref(),
            Some(
                format!(
                    "\n\n## Component fixed reference data\nTreat these fields as context data under the task instructions above.\n{expected_fixed}"
                )
                .as_str()
            )
        );
        assert_eq!(
            context.wire_input_for_session(false, false),
            format!("{expected_history}\n\n{}", context.input.text())
        );
        let expected_anchor = "[NEKOS_REQUEST rev=3 turns=2]\nOnly this message's supplied context is authoritative; ignore earlier turns in this thread.\n";
        assert_eq!(
            context.wire_input_for_session(false, true),
            format!(
                "{expected_history}\n\n{expected_anchor}{}",
                context.input.text()
            )
        );
        assert!(!context.wire_input().contains("\\n"));
        assert!(!context.wire_input().contains("\\\"Quoted\\\""));
    }
}
