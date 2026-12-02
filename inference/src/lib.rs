//! Component-independent logical context, unified cache strategies, and physical backend execution.
use nekos_storage::Storage;
pub mod backends;
pub(crate) mod cache;
pub(crate) mod compaction;
mod error;
mod prefix_group;
mod sessions;
pub mod types;

pub use compaction::COMPACTION_DELTA_BYTES_PER_TOKEN;
pub use error::{
    ContextLimitError, ContextLimitSource, Error, RejectedStageUsage, Result, utilization_percent,
};
pub use nekos_contracts::backend::{
    Authority, BackendConversation, CacheStrategyKind, ConversationState, PrefixCache,
};
pub use prefix_group::PrefixGroup;
pub use sessions::SessionLanes;
pub use types::{ContextLimitPolicy, ContextStatus, ContextWarning};

use crate::compaction::{
    PrefixWindowInput, SavedAnchorState, entries_start_with, now_unix_secs, plan_prefix_window,
    validate_compaction_policy, warn_if_compaction_limit_undersized,
};
use crate::types::{
    CallInput, ModelContent, ModelOutput, StructuredRequest, configuration_fingerprint,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sessions::{ConversationLease, LaneKey};
use std::{borrow::Cow, fmt::Write as _, future::Future, pin::Pin, sync::Arc};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

pub type BackendFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotIsolation {
    Strict,
    Linear,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ContextKind {
    Snapshot { isolation: SnapshotIsolation },
    History,
}

impl ContextKind {
    pub const fn is_snapshot(self) -> bool {
        matches!(self, Self::Snapshot { .. })
    }

    pub const fn is_history(self) -> bool {
        matches!(self, Self::History)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CompactionPolicy {
    Full,
    Compact {
        limit_tokens: u64,
        retain_turns: usize,
    },
}

impl CompactionPolicy {
    pub fn compact(limit_tokens: u64, retain_turns: usize) -> Result<Self> {
        let policy = Self::Compact {
            limit_tokens,
            retain_turns,
        };
        validate_compaction_policy(policy)?;
        Ok(policy)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PrefixScope {
    Private,
    Shared(String),
}

impl PrefixScope {
    pub fn as_option(&self) -> Option<&str> {
        match self {
            Self::Private => None,
            Self::Shared(scope) => Some(scope.as_str()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Private => "none",
            Self::Shared(scope) => scope.as_str(),
        }
    }
}

impl Serialize for PrefixScope {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for PrefixScope {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        if raw == "none" {
            return Ok(Self::Private);
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed != raw {
            return Err(serde::de::Error::custom(
                "prefix_scope must be \"none\" or a non-empty trimmed scope name",
            ));
        }
        Ok(Self::Shared(raw))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HistoryEntry {
    pub id: String,
    pub messages: Vec<ModelContent>,
}

impl HistoryEntry {
    pub fn user_text(id: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            messages: vec![ModelContent::user_text(text)],
        }
    }

    pub fn new(id: impl Into<String>, messages: Vec<ModelContent>) -> Self {
        Self {
            id: id.into(),
            messages,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LogicalContext {
    pub input_binding: InputBinding,
    pub authority: Option<Authority>,
    pub kind: ContextKind,
    pub prefix_scope: PrefixScope,
    pub compaction: CompactionPolicy,
    pub required_from_entry_id: Option<String>,
    pub fixed: Vec<ModelContent>,
    pub history: Vec<HistoryEntry>,
    pub input: CallInput,
}

impl LogicalContext {
    pub fn snapshot(input: CallInput, authority: Option<Authority>) -> Self {
        Self {
            input_binding: InputBinding::Whole,
            authority,
            kind: ContextKind::Snapshot {
                isolation: SnapshotIsolation::Strict,
            },
            prefix_scope: PrefixScope::Private,
            compaction: CompactionPolicy::Full,
            required_from_entry_id: None,
            fixed: vec![],
            history: vec![],
            input,
        }
    }

    pub fn history(input: CallInput, authority: Option<Authority>) -> Self {
        Self {
            input_binding: InputBinding::Whole,
            authority,
            kind: ContextKind::History,
            prefix_scope: PrefixScope::Private,
            compaction: CompactionPolicy::Full,
            required_from_entry_id: None,
            fixed: vec![],
            history: vec![],
            input,
        }
    }

    #[must_use]
    pub fn with_isolation(mut self, isolation: SnapshotIsolation) -> Self {
        self.kind = ContextKind::Snapshot { isolation };
        self
    }

    #[must_use]
    pub fn with_prefix_scope(mut self, scope: PrefixScope) -> Self {
        self.prefix_scope = scope;
        self
    }

    #[must_use]
    pub fn with_compaction(mut self, compaction: CompactionPolicy) -> Self {
        self.compaction = compaction;
        self
    }

    #[must_use]
    pub fn with_required_from_entry_id(mut self, id: Option<String>) -> Self {
        self.required_from_entry_id = id;
        self
    }

    pub fn bind_input(&mut self, input: &CallInput) -> Result<()> {
        match &self.input_binding {
            InputBinding::Whole => self.input = input.clone(),
            InputBinding::JsonProjection(bindings) => {
                let mut dynamic: Value = serde_json::from_str(&input.text())?;
                for (path, expected) in bindings {
                    if remove_json_path(&mut dynamic, path).as_ref() != Some(expected) {
                        return Err(Error::InvalidModelOutput(
                            "logical context fixed/history fields changed; rebuild the component context"
                                .into(),
                        ));
                    }
                }
                self.input = serde_json::to_string(&dynamic)?.into();
            }
        }
        Ok(())
    }

    pub fn uses_native_messages(&self) -> bool {
        self.uses_native_messages_for(&self.history)
    }

    pub fn uses_native_messages_for(&self, entries: &[HistoryEntry]) -> bool {
        self.kind.is_history()
            || self
                .fixed
                .iter()
                .chain(entries.iter().flat_map(|e| e.messages.iter()))
                .any(|m| !m.is_plain_user_text())
    }

    pub fn messages(&self) -> Vec<&ModelContent> {
        self.messages_for_entries(&self.history)
    }

    pub fn messages_for_entries<'a>(&'a self, entries: &'a [HistoryEntry]) -> Vec<&'a ModelContent> {
        self.fixed
            .iter()
            .chain(entries.iter().flat_map(|e| e.messages.iter()))
            .collect()
    }

    pub fn fingerprint(&self) -> String {
        #[derive(Serialize)]
        struct ContextFingerprint<'a> {
            protocol: &'static str,
            authority: &'a Option<Authority>,
            kind: ContextKind,
            prefix_scope: &'a PrefixScope,
            compaction: CompactionPolicy,
            required_from_entry_id: Option<&'a str>,
            fixed: &'a [ModelContent],
            history: &'a [HistoryEntry],
            input: &'a CallInput,
        }
        configuration_fingerprint(&ContextFingerprint {
            protocol: "logical-context-v2",
            authority: &self.authority,
            kind: self.kind,
            prefix_scope: &self.prefix_scope,
            compaction: self.compaction,
            required_from_entry_id: self.required_from_entry_id.as_deref(),
            fixed: &self.fixed,
            history: &self.history,
            input: &self.input,
        })
    }

    /// Preserve HTTP message/cache-boundary delivery for snapshot components.
    pub fn http_input(&self) -> Cow<'_, CallInput> {
        self.http_input_for_entries(&self.history)
    }

    pub fn http_input_for_entries(&self, entries: &[HistoryEntry]) -> Cow<'_, CallInput> {
        if (self.fixed.is_empty() && entries.is_empty()) || self.uses_native_messages_for(entries) {
            return Cow::Borrowed(&self.input);
        }
        let mut parts = Vec::new();
        for m in self
            .fixed
            .iter()
            .chain(entries.iter().flat_map(|e| e.messages.iter()))
        {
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
        if !self.kind.is_snapshot() || self.fixed.is_empty() {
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

    pub(crate) fn snapshot_reference_and_tail_for_entries(
        &self,
        entries: &[HistoryEntry],
        include_fixed: bool,
        session_reused: bool,
    ) -> (Option<String>, String) {
        let fixed = if include_fixed { &self.fixed[..] } else { &[] };
        let has_entries = entries.iter().any(|e| !e.messages.is_empty());
        let reference = if self.kind.is_snapshot() && (!fixed.is_empty() || has_entries) {
            let flat: Vec<&ModelContent> = fixed
                .iter()
                .chain(entries.iter().flat_map(|e| e.messages.iter()))
                .collect();
            let native = flat.iter().any(|m| !m.is_plain_user_text());
            if native {
                Some(serde_json::to_string(&flat).expect("serializable reference messages"))
            } else {
                Some(
                    flat.iter()
                        .flat_map(|m| &m.parts)
                        .filter_map(|p| p["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n\n"),
                )
            }
        } else {
            None
        };
        let tail = self.snapshot_incremental_tail(session_reused, reference.is_some());
        (reference, tail)
    }

    pub(crate) fn snapshot_incremental_tail(
        &self,
        session_reused: bool,
        has_delta_entries: bool,
    ) -> String {
        let mut tail = String::new();
        if session_reused && let Some(a) = &self.authority {
            let directive = if has_delta_entries {
                "Keep the cumulative committed history entries from earlier turns plus the newly appended entries above; ignore earlier request payloads and earlier replies in this thread."
            } else {
                "Keep the cumulative committed history entries from earlier turns; ignore earlier request payloads and earlier replies in this thread."
            };
            let _ = writeln!(
                tail,
                "[NEKOS_REQUEST rev={} turns={}]\n{directive}",
                a.context_revision,
                a.committed_turn_ids.len()
            );
        }
        tail.push_str(&self.input.text());
        tail
    }

    pub fn wire_input_for_session(&self, include_fixed: bool, session_reused: bool) -> String {
        self.wire_input_for_entries(&self.history, include_fixed, session_reused)
    }

    pub fn wire_input_for_entries(
        &self,
        entries: &[HistoryEntry],
        include_fixed: bool,
        session_reused: bool,
    ) -> String {
        if self.kind.is_history() {
            return self.input.text().into_owned();
        }
        let (reference, tail) =
            self.snapshot_reference_and_tail_for_entries(entries, include_fixed, session_reused);
        if let Some(mut reference) = reference {
            reference.push_str("\n\n");
            reference.push_str(&tail);
            reference
        } else {
            tail
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SessionPolicy {
    pub context_limit: types::ContextLimitPolicy,
}

impl SessionPolicy {
    pub fn new(context_limit: types::ContextLimitPolicy) -> Self {
        Self { context_limit }
    }
}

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

/// Physical delivery of the selected logical history for immutable explicit-cache transports.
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

/// Incremental synchronization slice passed to single-session CLI backends.
#[derive(Debug, Clone, Copy)]
pub struct SessionSyncInput<'a> {
    pub active_entries: &'a [HistoryEntry],
    pub synced_entry_count: usize,
    pub synced_message_count: usize,
}

pub enum CacheStrategy<'a> {
    ImplicitCrossSession(&'a dyn ImplicitPrefixTransport),
    ExplicitCrossSession(ExplicitCacheTransport<'a>),
    SingleSessionOnly(&'a dyn SingleSessionTransport),
}

impl CacheStrategy<'_> {
    pub const fn kind(&self) -> CacheStrategyKind {
        match self {
            Self::ImplicitCrossSession(_) => CacheStrategyKind::ImplicitCrossSession,
            Self::ExplicitCrossSession(_) => CacheStrategyKind::ExplicitCrossSession,
            Self::SingleSessionOnly(_) => CacheStrategyKind::SingleSessionOnly,
        }
    }
}

pub enum ExplicitCacheTransport<'a> {
    ImmutableHandle(&'a dyn ImmutablePrefixCacheTransport),
    IncrementalFork(&'a dyn IncrementalForkTransport),
}

pub trait ImplicitPrefixTransport: Send + Sync {
    fn generate_with_prefix<'a>(
        &'a self,
        request: &'a types::Invocation<types::OptionsChecked>,
        context: &'a LogicalContext,
        active_entries: &'a [HistoryEntry],
        prompt_cache_key: Option<&'a str>,
    ) -> BackendFuture<'a, BackendResponse>;
}

pub trait ImmutablePrefixCacheTransport: Send + Sync {
    fn create_cache<'a>(
        &'a self,
        instructions: &'a str,
        contents: &'a [&'a ModelContent],
        display_name: &'a str,
        ttl_seconds: u64,
    ) -> BackendFuture<'a, types::CacheOutput>;

    fn renew_cache<'a>(
        &'a self,
        name: &'a str,
        ttl_seconds: u64,
    ) -> BackendFuture<'a, types::CacheOutput>;

    fn count_tokens<'a>(&'a self, contents: &'a [&'a ModelContent]) -> BackendFuture<'a, u64>;

    fn generate_with_delivery<'a>(
        &'a self,
        request: &'a types::Invocation<types::OptionsChecked>,
        context: &'a LogicalContext,
        delivery: &'a Delivery<'a>,
    ) -> BackendFuture<'a, BackendResponse>;
}

pub trait IncrementalForkTransport: Send + Sync {
    fn sync_base_thread<'a>(
        &'a self,
        request: &'a types::Invocation<types::OptionsChecked>,
        handle: Option<&'a str>,
        delta_text: &'a str,
        events: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, ModelOutput<Value, String>>;

    fn create_ephemeral_fork<'a>(
        &'a self,
        request: &'a types::Invocation<types::OptionsChecked>,
        base_handle: &'a str,
    ) -> BackendFuture<'a, String>;

    fn generate_ephemeral_fork<'a>(
        &'a self,
        request: &'a types::Invocation<types::OptionsChecked>,
        fork_handle: &'a str,
        tail_input: &'a str,
    ) -> BackendFuture<'a, BackendResponse>;

    fn generate_linear<'a>(
        &'a self,
        request: &'a types::Invocation<types::OptionsChecked>,
        context: &'a LogicalContext,
        handle: Option<&'a str>,
        delta_entries: &'a [HistoryEntry],
        events: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse>;
}

pub trait SingleSessionTransport: Send + Sync {
    fn generate_session<'a>(
        &'a self,
        request: &'a types::Invocation<types::OptionsChecked>,
        context: &'a LogicalContext,
        handle: Option<&'a str>,
        sync: SessionSyncInput<'a>,
        events: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse>;

    fn prewarm_session<'a>(
        &'a self,
        request: &'a types::Invocation<types::OptionsChecked>,
        context: &'a LogicalContext,
        sync: SessionSyncInput<'a>,
        events: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse>;
}

pub trait Backend: Send + Sync {
    fn cache_strategy(&self) -> CacheStrategy<'_>;

    fn cache_strategy_kind(&self) -> CacheStrategyKind {
        self.cache_strategy().kind()
    }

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
    /// Empirical idle prefix-cache TTL used for proactive `CompactionPolicy::Compact` resets.
    /// `None` disables idle-TTL compaction (e.g. backends with explicit remote expiry timestamps).
    fn cache_idle_ttl(&self) -> Option<std::time::Duration> {
        None
    }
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
            tracing::debug!(
                backend = %r.backend,
                model = %r.model,
                business_session = %r.authority.session_id,
                lane = %r.authority.lane,
                native_session = handle,
                "native session initialized"
            );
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

#[derive(Debug, Clone)]
pub(crate) struct BaseSyncOutcome {
    pub handle: String,
    pub key: String,
    pub compacted: bool,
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
    fn compute_identity(backend: &dyn Backend) -> String {
        #[derive(Serialize)]
        struct RuntimeIdentity {
            protocol: &'static str,
            backend: String,
            cache_strategy: CacheStrategyKind,
        }
        configuration_fingerprint(&RuntimeIdentity {
            protocol: "inference-runtime-v2",
            backend: backend.identity(),
            cache_strategy: backend.cache_strategy_kind(),
        })
    }

    pub fn new(backend: Arc<dyn Backend>, store: Storage) -> Self {
        let policy = backend.policy();
        let identity = Self::compute_identity(backend.as_ref());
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

    pub fn cache_strategy(&self) -> CacheStrategyKind {
        self.backend.cache_strategy_kind()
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
        self.identity = Self::compute_identity(self.backend.as_ref());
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
                                if r.anchor_entry_id.is_none() {
                                    r.anchor_entry_id = Some(turn.into());
                                }
                                if r.synced_entry_ids.last().map(String::as_str) != Some(turn) {
                                    r.synced_entry_ids.push(turn.into());
                                }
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
        validate_compaction_policy(context.compaction)?;
        if self.session.is_none() && let Some(scope) = &context.authority {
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

    /// Prewarm an explicit cross-session prefix cache (Codex base thread or Gemini `cachedContents`).
    /// Returns `Ok(true)` when applicable and warmed, or `Ok(false)` for strategies that do not
    /// require explicit cross-session prewarming.
    pub async fn prewarm_prefix(
        &self,
        request: StructuredRequest,
        context: &LogicalContext,
        cancelled: CancellationToken,
    ) -> Result<bool> {
        let Some(scope) = context.authority.as_ref() else {
            return Ok(false);
        };
        if context.fixed.is_empty() && context.history.is_empty() {
            return Ok(false);
        }
        let request = types::Invocation::new(request).check()?;
        validate_compaction_policy(context.compaction)?;
        match self.backend.cache_strategy() {
            CacheStrategy::ImplicitCrossSession(_) | CacheStrategy::SingleSessionOnly(_) => {
                Ok(false)
            }
            CacheStrategy::ExplicitCrossSession(ExplicitCacheTransport::IncrementalFork(_)) => {
                if !context.kind.is_snapshot()
                    || !(matches!(
                        context.kind,
                        ContextKind::Snapshot {
                            isolation: SnapshotIsolation::Strict
                        }
                    ) || matches!(context.prefix_scope, PrefixScope::Shared(_)))
                {
                    return Ok(false);
                }
                let (key, fingerprint, authority) =
                    self.fork_base_target(&request, context, scope)?;
                Box::pin(self.run_prewarm(
                    &authority,
                    LaneKey::Base(key.clone()),
                    &key,
                    cancelled,
                    |lease| {
                        self.prewarm_fork_base_inner(
                            &request,
                            context,
                            &authority,
                            &key,
                            &fingerprint,
                            Arc::new(lease),
                        )
                    },
                ))
                .await
            }
            CacheStrategy::ExplicitCrossSession(ExplicitCacheTransport::ImmutableHandle(
                transport,
            )) => {
                let lanes = self.session_for(&scope.session_id)?;
                let work = async {
                    if self.store.boundary(&scope.session_id).await? != scope.boundary() {
                        return Ok(false);
                    }
                    check_backend_configuration(self.backend.as_ref()).await?;
                    let prepared = cache::prepare_explicit_remote(
                        &self.store,
                        self.backend.name(),
                        &self.identity,
                        transport,
                        request.request(),
                        context,
                        scope,
                    )
                    .await?;
                    Ok(prepared.cache_name.is_some())
                };
                let result = self.run_bounded_cancellable(work, cancelled).await;
                if self.session.is_none() {
                    lanes.close().await;
                }
                result
            }
        }
    }

    /// Cold-seed a reusable `ContextKind::History` session (`SingleSessionOnly`) or explicit remote
    /// cache (`ExplicitCrossSession(ImmutableHandle)`). Returns `Ok(true)` if a new warm session or
    /// remote cache was seeded/renewed, or `Ok(false)` when unsupported or already warm.
    pub async fn prewarm_history(
        &self,
        request: StructuredRequest,
        context: &LogicalContext,
        cancelled: CancellationToken,
    ) -> Result<bool> {
        if !context.kind.is_history() {
            return Ok(false);
        }
        let Some(orig_scope) = context.authority.as_ref() else {
            return Ok(false);
        };
        let request = types::Invocation::new(request).check()?;
        validate_compaction_policy(context.compaction)?;
        match self.backend.cache_strategy() {
            CacheStrategy::SingleSessionOnly(_) => {
                let mut scope = orig_scope.clone();
                scope.attempt_id = None;
                let (fingerprint, key) =
                    self.session_fingerprint_and_key(&request, context, &scope)?;
                Box::pin(self.run_prewarm(
                    &scope,
                    LaneKey::Component(scope.lane.clone()),
                    &key,
                    cancelled,
                    |lease| {
                        self.prewarm_single_session_history_inner(
                            &request,
                            context,
                            scope.clone(),
                            key.clone(),
                            fingerprint,
                            lease,
                        )
                    },
                ))
                .await
            }
            CacheStrategy::ExplicitCrossSession(ExplicitCacheTransport::ImmutableHandle(
                transport,
            )) => {
                if context.fixed.is_empty() && context.history.is_empty() {
                    return Ok(false);
                }
                let lanes = self.session_for(&orig_scope.session_id)?;
                let work = async {
                    if self.store.boundary(&orig_scope.session_id).await? != orig_scope.boundary() {
                        return Ok(false);
                    }
                    check_backend_configuration(self.backend.as_ref()).await?;
                    let prepared = cache::prepare_explicit_remote(
                        &self.store,
                        self.backend.name(),
                        &self.identity,
                        transport,
                        request.request(),
                        context,
                        orig_scope,
                    )
                    .await?;
                    Ok(prepared.mutated_remote)
                };
                let result = self.run_bounded_cancellable(work, cancelled).await;
                if self.session.is_none() {
                    lanes.close().await;
                }
                result
            }
            CacheStrategy::ImplicitCrossSession(_)
            | CacheStrategy::ExplicitCrossSession(ExplicitCacheTransport::IncrementalFork(_)) => {
                Ok(false)
            }
        }
    }

    async fn run_bounded_cancellable<F: Future<Output = Result<bool>>>(
        &self,
        work: F,
        cancelled: CancellationToken,
    ) -> Result<bool> {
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
            self.run_bounded_cancellable(work, cancelled).await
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
        match self.backend.cache_strategy() {
            CacheStrategy::ImplicitCrossSession(transport) => {
                self.execute_implicit_cross_session(transport, request, context)
                    .await
            }
            CacheStrategy::ExplicitCrossSession(ExplicitCacheTransport::ImmutableHandle(
                transport,
            )) => {
                self.execute_explicit_immutable(transport, request, context)
                    .await
            }
            CacheStrategy::ExplicitCrossSession(ExplicitCacheTransport::IncrementalFork(
                transport,
            )) => {
                if context.kind.is_history() {
                    return Err(types::CallOptions::unsupported(
                        self.backend.name(),
                        "native history",
                    ));
                }
                let use_fork = matches!(
                    context.kind,
                    ContextKind::Snapshot {
                        isolation: SnapshotIsolation::Strict
                    }
                ) || matches!(context.prefix_scope, PrefixScope::Shared(_));
                if use_fork
                    && context.authority.is_some()
                    && (!context.fixed.is_empty() || !context.history.is_empty())
                {
                    self.execute_fork_base(request, context).await
                } else {
                    self.execute_codex_linear(transport, request, context, scratch_cleanup)
                        .await
                }
            }
            CacheStrategy::SingleSessionOnly(transport) => {
                self.execute_single_session(transport, request, context, scratch_cleanup)
                    .await
            }
        }
    }

    async fn execute_implicit_cross_session(
        &self,
        transport: &dyn ImplicitPrefixTransport,
        request: &types::Invocation<types::OptionsChecked>,
        context: &LogicalContext,
    ) -> Result<BackendResponse> {
        let lane = context
            .authority
            .as_ref()
            .map_or(request.request().name.as_str(), |a| a.lane.as_str());
        let storage_key = context.authority.as_ref().map(|authority| {
            cache::implicit_prefix_storage_key(&self.identity, authority, request.request(), context)
        });
        let saved = match &storage_key {
            Some(key) => self.store.backend_prefix_cache(key).await?,
            None => None,
        };
        let (saved_anchor, saved_last_tokens) = match &saved {
            Some(PrefixCache::ImplicitAnchor {
                anchor_entry_id,
                active_turns,
                compaction_generation,
                last_input_tokens,
                last_used_at,
            }) => (
                Some(SavedAnchorState {
                    anchor_entry_id: anchor_entry_id.as_deref(),
                    synced_entry_ids: None,
                    synced_entry_count: *active_turns,
                    compaction_generation: *compaction_generation,
                    last_input_tokens: *last_input_tokens,
                    last_used_at: *last_used_at,
                }),
                *last_input_tokens,
            ),
            _ => (None, None),
        };
        let plan = plan_prefix_window(PrefixWindowInput {
            saved: saved_anchor,
            entries: &context.history,
            compaction: context.compaction,
            required_from_entry_id: context.required_from_entry_id.as_deref(),
            input_bytes: context.input.text().len(),
            linear_calls: 0,
            include_input_in_delta: false,
            cache_idle_ttl: self.backend.cache_idle_ttl(),
            now_unix_secs: now_unix_secs(),
            cache_expired: false,
        })?;
        let active_entries = &context.history[plan.anchor_idx..];
        let prompt_cache_key = storage_key
            .as_ref()
            .map(|k| configuration_fingerprint(&(k, plan.compaction_generation)));
        let mut out = transport
            .generate_with_prefix(request, context, active_entries, prompt_cache_key.as_deref())
            .await?;
        check_backend_configuration(self.backend.as_ref()).await?;
        warn_if_compaction_limit_undersized(
            self.backend.name(),
            self.backend.model(),
            lane,
            context.compaction,
            plan.compacted,
            out.physical_input_tokens,
        );
        let session_reused = !plan.compacted && plan.saved_reusable;
        out.output.metrics.record_strategy(
            CacheStrategyKind::ImplicitCrossSession,
            storage_key.clone(),
            plan.compacted,
            session_reused,
        );
        evaluate_response(
            self.backend.as_ref(),
            lane,
            self.policy.context_limit,
            &mut out,
            &request.request().input,
        )?;
        if let Some(key) = &storage_key {
            let next_tokens = if plan.compacted || plan.anchor_reset {
                out.physical_input_tokens
            } else {
                out.physical_input_tokens.or(saved_last_tokens)
            };
            let record = PrefixCache::ImplicitAnchor {
                anchor_entry_id: plan.anchor_entry_id,
                active_turns: active_entries.len(),
                compaction_generation: plan.compaction_generation,
                last_input_tokens: next_tokens,
                last_used_at: Some(now_unix_secs()),
            };
            self.store.save_backend_prefix_cache(key, &record).await?;
        }
        Ok(out)
    }

    async fn execute_explicit_immutable(
        &self,
        transport: &dyn ImmutablePrefixCacheTransport,
        request: &types::Invocation<types::OptionsChecked>,
        context: &LogicalContext,
    ) -> Result<BackendResponse> {
        let Some(authority) = context.authority.as_ref() else {
            let plan = plan_prefix_window(PrefixWindowInput {
                saved: None,
                entries: &context.history,
                compaction: context.compaction,
                required_from_entry_id: context.required_from_entry_id.as_deref(),
                input_bytes: context.input.text().len(),
                linear_calls: 0,
                include_input_in_delta: false,
                cache_idle_ttl: None,
                now_unix_secs: now_unix_secs(),
                cache_expired: false,
            })?;
            let active_entries = &context.history[plan.anchor_idx..];
            let messages = context.messages_for_entries(active_entries);
            let delivery = Delivery::Inline {
                messages: &messages,
            };
            let mut out = transport
                .generate_with_delivery(request, context, &delivery)
                .await?;
            check_backend_configuration(self.backend.as_ref()).await?;
            let lane = request.request().name.as_str();
            out.output.metrics.record_strategy(
                CacheStrategyKind::ExplicitCrossSession,
                None,
                plan.compacted,
                false,
            );
            evaluate_response(
                self.backend.as_ref(),
                lane,
                self.policy.context_limit,
                &mut out,
                &request.request().input,
            )?;
            return Ok(out);
        };
        let prepared = cache::prepare_explicit_remote(
            &self.store,
            self.backend.name(),
            &self.identity,
            transport,
            request.request(),
            context,
            authority,
        )
        .await?;
        self.execute_immutable_with_prepared(request, context, authority, prepared)
            .await
    }

    pub(crate) async fn execute_immutable_with_prepared(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        context: &LogicalContext,
        authority: &Authority,
        prepared: cache::PreparedRemoteCache,
    ) -> Result<BackendResponse> {
        let CacheStrategy::ExplicitCrossSession(ExplicitCacheTransport::ImmutableHandle(transport)) =
            self.backend.cache_strategy()
        else {
            return Err(Error::InvalidConfiguration(
                "expected immutable explicit prefix cache backend".into(),
            ));
        };
        let active_entries = &context.history[prepared.plan.anchor_idx..];
        let messages = context.messages_for_entries(active_entries);
        let delivery = prepared.delivery(&messages);
        let mut out = transport
            .generate_with_delivery(request, context, &delivery)
            .await?;
        check_backend_configuration(self.backend.as_ref()).await?;
        warn_if_compaction_limit_undersized(
            self.backend.name(),
            self.backend.model(),
            &authority.lane,
            context.compaction,
            prepared.plan.compacted,
            out.physical_input_tokens,
        );
        out.output.metrics.record_strategy(
            CacheStrategyKind::ExplicitCrossSession,
            Some(prepared.storage_key.clone()),
            prepared.plan.compacted,
            prepared.cache_reused,
        );
        evaluate_response(
            self.backend.as_ref(),
            &authority.lane,
            self.policy.context_limit,
            &mut out,
            &request.request().input,
        )?;
        cache::record_explicit_remote_observation(
            &self.store,
            &authority.session_id,
            &prepared,
            active_entries.len(),
            out.physical_input_tokens,
        )
        .await?;
        Ok(out)
    }

    pub(crate) fn fork_base_target(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        context: &LogicalContext,
        scope: &Authority,
    ) -> Result<(String, String, Authority)> {
        let req = request.request();
        let scope_tag = match &context.prefix_scope {
            PrefixScope::Shared(name) => format!("shared:{name}"),
            PrefixScope::Private => format!("lane:{}", scope.lane),
        };
        let instr_hash = configuration_fingerprint(&req.instructions);
        let schema_hash = configuration_fingerprint(&req.schema);
        let base_lane = format!(
            "base:{scope_tag}:{}:{}",
            &instr_hash[..12.min(instr_hash.len())],
            &schema_hash[..12.min(schema_hash.len())]
        );
        let fingerprint = configuration_fingerprint(&(
            &req.instructions,
            &req.schema,
            &context.fixed,
            context.compaction,
            self.identity(),
        ));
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
    pub(crate) async fn ensure_fork_base_synced(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        context: &LogicalContext,
        key: &str,
        fingerprint: &str,
        authority: &Authority,
        lease: &Arc<impl Send + Sync + 'static>,
        existing: Option<&BackendConversation>,
    ) -> (Result<BaseSyncOutcome>, bool) {
        let error_tokens = self.policy.context_limit.error_tokens();
        let structurally_valid = existing.filter(|r| {
            r.state == ConversationState::Clean
                && r.fingerprint == fingerprint
                && r.backend_identity == self.identity
                && r.handle.is_some()
        });
        let saved_state = structurally_valid.map(|r| SavedAnchorState {
            anchor_entry_id: r.anchor_entry_id.as_deref(),
            synced_entry_ids: Some(r.synced_entry_ids.as_slice()),
            synced_entry_count: r.synced_entry_ids.len(),
            compaction_generation: r.compaction_generation,
            last_input_tokens: r.last_input_tokens,
            last_used_at: r.last_used_at,
        });
        let plan = match plan_prefix_window(PrefixWindowInput {
            saved: saved_state,
            entries: &context.history,
            compaction: context.compaction,
            required_from_entry_id: context.required_from_entry_id.as_deref(),
            input_bytes: 0,
            linear_calls: structurally_valid.map_or(0, |r| r.calls),
            include_input_in_delta: false,
            cache_idle_ttl: self.backend.cache_idle_ttl(),
            now_unix_secs: now_unix_secs(),
            cache_expired: false,
        }) {
            Ok(plan) => plan,
            Err(err) => return (Err(err), false),
        };
        let active_entries = &context.history[plan.anchor_idx..];
        let messages = context.messages_for_entries(active_entries);

        let reusable_candidate = structurally_valid.filter(|r| {
            !plan.compacted
                && !plan.anchor_reset
                && entries_start_with(active_entries, &r.synced_entry_ids)
                && messages
                    .get(..r.history_count)
                    .is_some_and(|prefix| configuration_fingerprint(prefix) == r.history_digest)
        });
        let reusable = if let Some(r) = reusable_candidate {
            if let Some(observed) = r.last_input_tokens.filter(|n| *n >= error_tokens) {
                if r.calls <= 1 {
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
            } else {
                Some(r)
            }
        } else {
            None
        };

        let base = if let Some(r) = reusable
            && r.history_count == messages.len()
            && r.synced_entry_ids.len() == active_entries.len()
        {
            let mut refreshed = r.clone();
            refreshed.last_used_at = Some(now_unix_secs());
            if let Err(err) = self.save(refreshed).await {
                return (Err(err), false);
            }
            Ok(BaseSyncOutcome {
                handle: r.handle.clone().expect("reusable base has a handle"),
                key: key.to_owned(),
                compacted: false,
            })
        } else {
            if reusable.is_none()
                && let Some(old) = existing
                && let Some(handle) = &old.handle
            {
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
                anchor_entry_id: plan.anchor_entry_id.clone(),
                synced_entry_ids: reusable
                    .map_or_else(Vec::new, |r| r.synced_entry_ids.clone()),
                history_count: count,
                history_digest: reusable.map_or_else(String::new, |r| r.history_digest.clone()),
                calls: reusable.map_or(0, |r| r.calls),
                compaction_generation: plan.compaction_generation,
                last_input_tokens: reusable.and_then(|r| r.last_input_tokens),
                last_used_at: reusable.and_then(|r| r.last_used_at),
            };
            let synced_ids: Vec<String> = active_entries.iter().map(|e| e.id.clone()).collect();
            self.sync_fork_base(
                request,
                record,
                delta,
                &messages,
                synced_ids,
                plan.anchor_entry_id,
                plan.compacted,
                context.compaction,
                lease,
            )
            .await
            .map(|handle| BaseSyncOutcome {
                handle,
                key: key.to_owned(),
                compacted: plan.compacted,
            })
        };
        let may_rebuild = reusable.is_some() || base.is_ok();
        (base, may_rebuild)
    }

    async fn prewarm_fork_base_inner(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        context: &LogicalContext,
        authority: &Authority,
        key: &str,
        fingerprint: &str,
        lease: Arc<ConversationLease>,
    ) -> Result<bool> {
        let existing = self.store.backend_conversation(key).await?;
        let (first, may_rebuild) = self
            .ensure_fork_base_synced(
                request,
                context,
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
                    "fork base thread unavailable during prewarm; rebuilding once"
                );
                let (rebuilt, _) = self
                    .ensure_fork_base_synced(
                        request,
                        context,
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

    async fn execute_fork_base(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        context: &LogicalContext,
    ) -> Result<BackendResponse> {
        let scope = context
            .authority
            .as_ref()
            .expect("fork base requires authority");
        let (key, fingerprint, authority) = self.fork_base_target(request, context, scope)?;
        let lease = Arc::new(
            self.session_for(&scope.session_id)?
                .lease(LaneKey::Base(key.clone()), &key)
                .await?,
        );
        let mut existing = self.store.backend_conversation(&key).await?;
        let mut rebuilt = false;
        let (fork, sync_outcome) = loop {
            let (base, may_rebuild) = self
                .ensure_fork_base_synced(
                    request,
                    context,
                    &key,
                    &fingerprint,
                    &authority,
                    &lease,
                    existing.as_ref(),
                )
                .await;
            let result = match base {
                Ok(sync_outcome) => {
                    let lease = lease.clone();
                    let backend = self.backend.clone();
                    let request = request.clone();
                    let handle = sync_outcome.handle.clone();
                    self.cleanup
                        .spawn(async move {
                            let _lease = lease;
                            let CacheStrategy::ExplicitCrossSession(
                                ExplicitCacheTransport::IncrementalFork(transport),
                            ) = backend.cache_strategy()
                            else {
                                return Err(Error::InvalidConfiguration(
                                    "expected incremental fork backend".into(),
                                ));
                            };
                            transport.create_ephemeral_fork(&request, &handle).await
                        })
                        .await?
                        .map(|fork| (fork, sync_outcome))
                }
                Err(error) => Err(error),
            };
            match result {
                Ok(pair) => break pair,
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
        self.generate_fork(request, context, &scope.lane, &fork, &sync_outcome, rebuilt)
            .await
    }

    pub(crate) async fn generate_fork(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        context: &LogicalContext,
        lane: &str,
        fork: &str,
        sync_outcome: &BaseSyncOutcome,
        rebuilt: bool,
    ) -> Result<BackendResponse> {
        let CacheStrategy::ExplicitCrossSession(ExplicitCacheTransport::IncrementalFork(transport)) =
            self.backend.cache_strategy()
        else {
            return Err(Error::InvalidConfiguration(
                "expected incremental fork backend".into(),
            ));
        };
        let mut result = transport
            .generate_ephemeral_fork(request, fork, &context.input.text())
            .await?;
        result.output.metrics.request_attempts += u32::from(rebuilt);
        check_backend_configuration(self.backend.as_ref()).await?;
        warn_if_compaction_limit_undersized(
            self.backend.name(),
            self.backend.model(),
            lane,
            context.compaction,
            sync_outcome.compacted,
            result.physical_input_tokens,
        );
        result.output.metrics.record_strategy(
            CacheStrategyKind::ExplicitCrossSession,
            Some(sync_outcome.key.clone()),
            sync_outcome.compacted,
            true,
        );
        evaluate_response(
            self.backend.as_ref(),
            lane,
            self.policy.context_limit,
            &mut result,
            &request.request().input,
        )?;
        Ok(result)
    }

    #[allow(clippy::too_many_arguments)]
    async fn sync_fork_base(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        mut record: BackendConversation,
        delta: String,
        messages: &[&ModelContent],
        synced_entry_ids: Vec<String>,
        anchor_entry_id: Option<String>,
        compacted: bool,
        compaction: CompactionPolicy,
        lease: &Arc<impl Send + Sync + 'static>,
    ) -> Result<String> {
        let backend = self.backend.clone();
        let store = self.store.clone();
        let lease = lease.clone();
        let request = request.clone();
        let count = messages.len();
        let digest = configuration_fingerprint(messages);
        let reused_base = record.handle.is_some();
        let cancelled = CancellationToken::new();
        let interest = cancelled.clone().drop_guard();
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
                result = async {
                    let CacheStrategy::ExplicitCrossSession(
                        ExplicitCacheTransport::IncrementalFork(transport),
                    ) = backend.cache_strategy()
                    else {
                        return Err(Error::InvalidConfiguration(
                            "expected incremental fork backend".into(),
                        ));
                    };
                    transport
                        .sync_base_thread(&request, record.handle.as_deref(), &delta, &mut events)
                        .await
                } => result,
            };
            let mut handle = None;
            let result = result.map(|mut output| {
                handle = Some(std::mem::take(&mut output.context));
                output.input.get_or_insert(delta);
                output.metrics.record_strategy(
                    CacheStrategyKind::ExplicitCrossSession,
                    Some(record.key.clone()),
                    compacted,
                    reused_base,
                );
                output.into_completion()
            });
            let result = finish_prewarm_call(
                recorder.as_deref(),
                PrewarmKind::EphemeralBase,
                &record,
                context_policy,
                result,
            )
            .await;
            let result = match result {
                Ok(output) => check_backend_configuration(backend.as_ref()).await.map(|()| {
                    (
                        handle.expect("successful synchronization returned a handle"),
                        output.metrics.physical_input_tokens,
                    )
                }),
                Err(error) => Err(error),
            };
            let return_handle = match result {
                Ok((handle, tokens)) => {
                    warn_if_compaction_limit_undersized(
                        &record.backend,
                        &record.model,
                        &record.authority.lane,
                        compaction,
                        compacted,
                        tokens,
                    );
                    record.handle = Some(handle.clone());
                    record.state = ConversationState::Clean;
                    record.anchor_entry_id = anchor_entry_id;
                    record.synced_entry_ids = synced_entry_ids;
                    record.history_count = count;
                    record.history_digest = digest;
                    record.calls = record.calls.saturating_add(1);
                    if let Some(tokens) = tokens {
                        record.last_input_tokens = Some(tokens);
                    }
                    record.last_used_at = Some(now_unix_secs());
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

    async fn execute_codex_linear(
        &self,
        transport: &dyn IncrementalForkTransport,
        request: &types::Invocation<types::OptionsChecked>,
        context: &LogicalContext,
        scratch_cleanup: Option<TaskTracker>,
    ) -> Result<BackendResponse> {
        let Some(scope) = context.authority.as_ref() else {
            let plan = plan_prefix_window(PrefixWindowInput {
                saved: None,
                entries: &context.history,
                compaction: context.compaction,
                required_from_entry_id: context.required_from_entry_id.as_deref(),
                input_bytes: context.input.text().len(),
                linear_calls: 0,
                include_input_in_delta: true,
                cache_idle_ttl: None,
                now_unix_secs: now_unix_secs(),
                cache_expired: false,
            })?;
            let active_entries = &context.history[plan.anchor_idx..];
            let tasks = scratch_cleanup.unwrap_or_default();
            let mut events = OneShotEvents(tasks);
            let mut out = transport
                .generate_linear(request, context, None, active_entries, &mut events)
                .await?;
            if let Some(h) = &out.handle {
                let _ = self.backend.close(h).await;
            }
            check_backend_configuration(self.backend.as_ref()).await?;
            out.output.metrics.record_strategy(
                CacheStrategyKind::ExplicitCrossSession,
                None,
                plan.compacted,
                false,
            );
            evaluate_response(
                self.backend.as_ref(),
                request.request().name.as_str(),
                self.policy.context_limit,
                &mut out,
                &request.request().input,
            )?;
            return Ok(out);
        };

        let (fingerprint, key) = self.session_fingerprint_and_key(request, context, scope)?;
        let mut lease = self.conversation_lease(scope, &key).await?;
        lease.begin_call().await;
        let existing = self.store.backend_conversation(&key).await?;
        let compatible = existing.as_ref().filter(|r| {
            let state_ok = match r.state {
                ConversationState::Clean => {
                    !(context.history.is_empty()
                        && r.synced_entry_ids.is_empty()
                        && r.authority.boundary() != scope.boundary())
                }
                ConversationState::Pending => {
                    r.authority.attempt_id == scope.attempt_id
                        && r.authority.boundary() == scope.boundary()
                }
                ConversationState::InFlight | ConversationState::Stale => false,
            };
            state_ok
                && r.fingerprint == fingerprint
                && r.backend_identity == self.identity
                && r.handle.is_some()
        });
        let saved_state = compatible.map(|r| SavedAnchorState {
            anchor_entry_id: r.anchor_entry_id.as_deref(),
            synced_entry_ids: Some(r.synced_entry_ids.as_slice()),
            synced_entry_count: r.synced_entry_ids.len(),
            compaction_generation: r.compaction_generation,
            last_input_tokens: r.last_input_tokens,
            last_used_at: r.last_used_at,
        });
        let plan = plan_prefix_window(PrefixWindowInput {
            saved: saved_state,
            entries: &context.history,
            compaction: context.compaction,
            required_from_entry_id: context.required_from_entry_id.as_deref(),
            input_bytes: context.input.text().len(),
            linear_calls: compatible.map_or(0, |r| r.calls),
            include_input_in_delta: true,
            cache_idle_ttl: self.backend.cache_idle_ttl(),
            now_unix_secs: now_unix_secs(),
            cache_expired: false,
        })?;
        let active_entries = &context.history[plan.anchor_idx..];
        let active_messages = context.messages_for_entries(active_entries);
        let error_tokens = self.policy.context_limit.error_tokens();

        let mut reusable = compatible.filter(|r| {
            !plan.compacted
                && !plan.anchor_reset
                && entries_start_with(active_entries, &r.synced_entry_ids)
                && active_messages
                    .get(..r.history_count)
                    .is_some_and(|prefix| configuration_fingerprint(prefix) == r.history_digest)
        });
        if let Some(r) = reusable
            && let Some(observed) = r.last_input_tokens.filter(|n| *n >= error_tokens)
        {
            if r.calls <= 1 {
                lease.invalidate();
                let mut retiring = r.clone();
                retiring.state = ConversationState::Stale;
                self.save(retiring).await?;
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
            reusable = None;
        }
        if reusable.is_none()
            && let Some(mut old) = existing.clone()
            && let Some(h) = old.handle.clone()
        {
            lease.invalidate();
            old.state = ConversationState::Stale;
            self.save(old).await?;
            let _ = self.backend.close(&h).await;
        }
        let mut reused_handle = reusable.is_some();
        let synced_prefix = reusable.map_or(0, |r| r.synced_entry_ids.len());
        let mut record = match reusable {
            Some(existing) => {
                let mut r = existing.clone();
                r.owner_id.clone_from(&self.owner_id);
                r.invocation_id = uuid::Uuid::now_v7().to_string();
                r.authority = scope.clone();
                r.state = ConversationState::InFlight;
                r
            }
            None => BackendConversation {
                owner_id: self.owner_id.clone(),
                invocation_id: uuid::Uuid::now_v7().to_string(),
                key: key.clone(),
                backend: self.backend.name().into(),
                model: self.backend.model().into(),
                authority: scope.clone(),
                fingerprint,
                backend_identity: self.identity(),
                handle: None,
                state: ConversationState::InFlight,
                anchor_entry_id: plan.anchor_entry_id.clone(),
                synced_entry_ids: Vec::new(),
                history_count: 0,
                history_digest: String::new(),
                calls: 0,
                compaction_generation: plan.compaction_generation,
                last_input_tokens: None,
                last_used_at: None,
            },
        };
        self.save(record.clone()).await?;
        let events = Events {
            scratch_cleanup: None,
            store: Some(self.store.clone()),
            record: record.clone(),
            lease: Some(lease),
        };
        let mut retirement = self.own_retirement(events);
        let delta_entries = &active_entries[synced_prefix.min(active_entries.len())..];
        let mut result = transport
            .generate_linear(
                request,
                context,
                record.handle.as_deref(),
                delta_entries,
                retirement.events(),
            )
            .await;
        if reused_handle
            && record.handle.is_some()
            && result
                .as_ref()
                .err()
                .is_some_and(|e| self.backend.missing_session(e))
        {
            tracing::warn!(
                backend = self.backend.name(),
                lane = %record.authority.lane,
                native_action = "missing_session_rebuild",
                "linear thread unavailable before inference; rebuilding once"
            );
            if let Some(h) = record.handle.take() {
                let _ = self.backend.close(&h).await;
            }
            reused_handle = false;
            record.calls = 0;
            record.last_input_tokens = None;
            record.synced_entry_ids.clear();
            record.history_count = 0;
            record.history_digest.clear();
            retirement.events().record = record.clone();
            self.save(record.clone()).await?;
            result = transport
                .generate_linear(request, context, None, active_entries, retirement.events())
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
            warn_if_compaction_limit_undersized(
                self.backend.name(),
                self.backend.model(),
                &record.authority.lane,
                context.compaction,
                plan.compacted,
                out.physical_input_tokens,
            );
            out.output.metrics.record_strategy(
                CacheStrategyKind::ExplicitCrossSession,
                Some(key.clone()),
                plan.compacted,
                reused_handle,
            );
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
                record.state = if record.authority.attempt_id.is_some() {
                    ConversationState::Pending
                } else {
                    ConversationState::Clean
                };
                record.calls = record.calls.saturating_add(1);
                record.anchor_entry_id = plan.anchor_entry_id;
                record.synced_entry_ids = active_entries.iter().map(|e| e.id.clone()).collect();
                record.history_count = active_messages.len();
                record.history_digest = configuration_fingerprint(&active_messages);
                record.compaction_generation = plan.compaction_generation;
                if let Some(tokens) = out.physical_input_tokens {
                    record.last_input_tokens = Some(tokens);
                }
                record.last_used_at = Some(now_unix_secs());
                self.save(record).await?;
                retirement.keep();
                Ok(out)
            }
            Err(e) => {
                retirement.retire().await?;
                Err(e)
            }
        }
    }

    async fn execute_single_session(
        &self,
        transport: &dyn SingleSessionTransport,
        request: &types::Invocation<types::OptionsChecked>,
        context: &LogicalContext,
        scratch_cleanup: Option<TaskTracker>,
    ) -> Result<BackendResponse> {
        let Some(scope) = context.authority.as_ref() else {
            let plan = plan_prefix_window(PrefixWindowInput {
                saved: None,
                entries: &context.history,
                compaction: context.compaction,
                required_from_entry_id: context.required_from_entry_id.as_deref(),
                input_bytes: context.input.text().len(),
                linear_calls: 0,
                include_input_in_delta: true,
                cache_idle_ttl: None,
                now_unix_secs: now_unix_secs(),
                cache_expired: false,
            })?;
            let active_entries = &context.history[plan.anchor_idx..];
            let sync = SessionSyncInput {
                active_entries,
                synced_entry_count: 0,
                synced_message_count: 0,
            };
            let tasks = scratch_cleanup.unwrap_or_default();
            let mut events = OneShotEvents(tasks);
            let mut out = transport
                .generate_session(request, context, None, sync, &mut events)
                .await?;
            if let Some(h) = &out.handle {
                let _ = self.backend.close(h).await;
            }
            check_backend_configuration(self.backend.as_ref()).await?;
            out.output.metrics.record_strategy(
                CacheStrategyKind::SingleSessionOnly,
                None,
                plan.compacted,
                false,
            );
            evaluate_response(
                self.backend.as_ref(),
                request.request().name.as_str(),
                self.policy.context_limit,
                &mut out,
                &request.request().input,
            )?;
            return Ok(out);
        };

        let (fingerprint, key) = self.session_fingerprint_and_key(request, context, scope)?;
        let mut lease = self.conversation_lease(scope, &key).await?;
        lease.begin_call().await;
        let existing = self.store.backend_conversation(&key).await?;

        let structurally_compatible = existing.as_ref().filter(|r| {
            if r.fingerprint != fingerprint
                || r.backend_identity != self.identity
                || r.handle.is_none()
            {
                return false;
            }
            match context.kind {
                ContextKind::History => match r.state {
                    ConversationState::Clean => {
                        !(context.history.is_empty()
                            && r.history_count == 0
                            && r.authority.boundary() != scope.boundary())
                    }
                    ConversationState::Pending => {
                        r.authority.attempt_id == scope.attempt_id
                            && r.authority.boundary() == scope.boundary()
                    }
                    ConversationState::InFlight | ConversationState::Stale => false,
                },
                ContextKind::Snapshot {
                    isolation: SnapshotIsolation::Strict,
                } => match r.state {
                    // Strict isolation: never append onto an uncommitted Pending conversation (e.g. revision round 2).
                    ConversationState::Clean => {
                        !(context.history.is_empty()
                            && r.synced_entry_ids.is_empty()
                            && r.authority.boundary() != scope.boundary())
                    }
                    ConversationState::Pending
                    | ConversationState::InFlight
                    | ConversationState::Stale => false,
                },
                ContextKind::Snapshot {
                    isolation: SnapshotIsolation::Linear,
                } => match r.state {
                    ConversationState::Clean => {
                        !(context.history.is_empty()
                            && r.synced_entry_ids.is_empty()
                            && r.authority.boundary() != scope.boundary())
                    }
                    ConversationState::Pending => {
                        r.authority.attempt_id == scope.attempt_id
                            && r.authority.boundary() == scope.boundary()
                    }
                    ConversationState::InFlight | ConversationState::Stale => false,
                },
            }
        });

        let saved_state = structurally_compatible.map(|r| SavedAnchorState {
            anchor_entry_id: r.anchor_entry_id.as_deref(),
            synced_entry_ids: Some(r.synced_entry_ids.as_slice()),
            synced_entry_count: r.synced_entry_ids.len(),
            compaction_generation: r.compaction_generation,
            last_input_tokens: r.last_input_tokens,
            last_used_at: r.last_used_at,
        });
        let plan = plan_prefix_window(PrefixWindowInput {
            saved: saved_state,
            entries: &context.history,
            compaction: context.compaction,
            required_from_entry_id: context.required_from_entry_id.as_deref(),
            input_bytes: context.input.text().len(),
            linear_calls: structurally_compatible.map_or(0, |r| r.calls),
            include_input_in_delta: true,
            cache_idle_ttl: self.backend.cache_idle_ttl(),
            now_unix_secs: now_unix_secs(),
            cache_expired: false,
        })?;
        let active_entries = &context.history[plan.anchor_idx..];
        let active_messages = context.messages_for_entries(active_entries);
        let error_tokens = self.policy.context_limit.error_tokens();

        let mut reusable = structurally_compatible.filter(|r| {
            if plan.compacted || plan.anchor_reset {
                return false;
            }
            if !entries_start_with(active_entries, &r.synced_entry_ids) {
                return false;
            }
            if active_messages
                .get(..r.history_count)
                .is_none_or(|prefix| configuration_fingerprint(prefix) != r.history_digest)
            {
                return false;
            }
            if matches!(
                context.kind,
                ContextKind::Snapshot {
                    isolation: SnapshotIsolation::Strict
                }
            ) && r.authority.boundary() == scope.boundary()
                && r.synced_entry_ids.len() == active_entries.len()
                && r.authority.committed_turn_ids == scope.committed_turn_ids
            {
                // Strict same-boundary guard: a Clean conversation that already ran at this exact
                // boundary with no new committed turns must not be appended onto.
                return false;
            }
            true
        });

        if let Some(r) = reusable
            && let Some(observed) = r.last_input_tokens.filter(|n| *n >= error_tokens)
        {
            if r.calls <= 1 {
                lease.invalidate();
                let mut retiring = r.clone();
                retiring.state = ConversationState::Stale;
                self.save(retiring).await?;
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
            reusable = None;
        }

        if reusable.is_none()
            && let Some(mut old) = existing.clone()
            && let Some(h) = old.handle.clone()
        {
            lease.invalidate();
            old.state = ConversationState::Stale;
            self.save(old).await?;
            let _ = self.backend.close(&h).await;
        }

        let mut reused_handle = reusable.is_some();
        let synced_entry_count = reusable.map_or(0, |r| r.synced_entry_ids.len());
        let synced_message_count = reusable.map_or(0, |r| r.history_count);
        let mut record = match reusable {
            Some(existing) => {
                let mut r = existing.clone();
                r.owner_id.clone_from(&self.owner_id);
                r.invocation_id = uuid::Uuid::now_v7().to_string();
                r.authority = scope.clone();
                r.state = ConversationState::InFlight;
                r
            }
            None => BackendConversation {
                owner_id: self.owner_id.clone(),
                invocation_id: uuid::Uuid::now_v7().to_string(),
                key: key.clone(),
                backend: self.backend.name().into(),
                model: self.backend.model().into(),
                authority: scope.clone(),
                fingerprint,
                backend_identity: self.identity(),
                handle: None,
                state: ConversationState::InFlight,
                anchor_entry_id: plan.anchor_entry_id.clone(),
                synced_entry_ids: Vec::new(),
                history_count: 0,
                history_digest: String::new(),
                calls: 0,
                compaction_generation: plan.compaction_generation,
                last_input_tokens: None,
                last_used_at: None,
            },
        };
        self.save(record.clone()).await?;
        let events = Events {
            scratch_cleanup: None,
            store: Some(self.store.clone()),
            record: record.clone(),
            lease: Some(lease),
        };
        let mut retirement = self.own_retirement(events);
        let sync = SessionSyncInput {
            active_entries,
            synced_entry_count,
            synced_message_count,
        };
        let mut result = transport
            .generate_session(
                request,
                context,
                record.handle.as_deref(),
                sync,
                retirement.events(),
            )
            .await;
        if reused_handle
            && record.handle.is_some()
            && result
                .as_ref()
                .err()
                .is_some_and(|e| self.backend.missing_session(e))
        {
            tracing::warn!(
                backend = self.backend.name(),
                lane = %record.authority.lane,
                native_action = "missing_session_rebuild",
                "native session unavailable before inference; rebuilding once from selected authority"
            );
            if let Some(h) = record.handle.take() {
                let _ = self.backend.close(&h).await;
            }
            reused_handle = false;
            record.calls = 0;
            record.last_input_tokens = None;
            record.synced_entry_ids.clear();
            record.history_count = 0;
            record.history_digest.clear();
            retirement.events().record = record.clone();
            self.save(record.clone()).await?;
            let fresh_sync = SessionSyncInput {
                active_entries,
                synced_entry_count: 0,
                synced_message_count: 0,
            };
            result = transport
                .generate_session(request, context, None, fresh_sync, retirement.events())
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
            warn_if_compaction_limit_undersized(
                self.backend.name(),
                self.backend.model(),
                &record.authority.lane,
                context.compaction,
                plan.compacted,
                out.physical_input_tokens,
            );
            out.output.metrics.record_strategy(
                CacheStrategyKind::SingleSessionOnly,
                Some(key.clone()),
                plan.compacted,
                reused_handle,
            );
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
                record.state = if record.authority.attempt_id.is_some() {
                    ConversationState::Pending
                } else {
                    ConversationState::Clean
                };
                record.calls = record.calls.saturating_add(1);
                record.anchor_entry_id = plan.anchor_entry_id;
                record.compaction_generation = plan.compaction_generation;
                if let Some(tokens) = out.physical_input_tokens {
                    record.last_input_tokens = Some(tokens);
                }
                record.last_used_at = Some(now_unix_secs());
                record.synced_entry_ids = active_entries.iter().map(|e| e.id.clone()).collect();
                if context.kind.is_history() {
                    let user = ModelContent::user_text(context.input.text());
                    let fallback;
                    let response = if let Some(response) = &out.response {
                        response
                    } else {
                        fallback = ModelContent::model_text(
                            serde_json::to_string(&out.output.value)
                                .expect("serializable model output"),
                        );
                        &fallback
                    };
                    let mut expected = active_messages;
                    expected.push(&user);
                    expected.push(response);
                    record.history_count = expected.len();
                    record.history_digest = configuration_fingerprint(&expected);
                } else {
                    record.history_count = active_messages.len();
                    record.history_digest = configuration_fingerprint(&active_messages);
                }
                self.save(record).await?;
                retirement.keep();
                tracing::debug!(
                    backend = self.backend.name(),
                    cached_input_tokens = out.output.usage.cached_input_tokens,
                    cache_write_input_tokens = out.output.usage.cache_write_input_tokens,
                    duration_ms = out.output.metrics.duration_ms,
                    physical_input_tokens = ?out.physical_input_tokens,
                    "inference execution completed"
                );
                Ok(out)
            }
            Err(e) => {
                retirement.retire().await?;
                Err(e)
            }
        }
    }

    pub(crate) fn session_fingerprint_and_key(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        context: &LogicalContext,
        scope: &Authority,
    ) -> Result<(String, String)> {
        #[derive(Serialize)]
        struct SessionFingerprint<'a> {
            backend: &'a str,
            kind: ContextKind,
            compaction: CompactionPolicy,
            instructions: &'a str,
            schema: &'a Value,
            options: &'a types::CallOptions,
            fixed: &'a [ModelContent],
        }
        let request = request.request();
        let fingerprint = configuration_fingerprint(&SessionFingerprint {
            backend: &self.identity,
            kind: context.kind,
            compaction: context.compaction,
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

    async fn prewarm_single_session_history_inner(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        context: &LogicalContext,
        scope: Authority,
        key: String,
        fingerprint: String,
        mut lease: ConversationLease,
    ) -> Result<bool> {
        const HISTORY_PREWARM_ACK_PROMPT: &str = "请仅确认已收到上述背景与已提交历史记录，按当前输出 schema 返回最小合法 JSON，不要创作剧情或展开分析。";
        let CacheStrategy::SingleSessionOnly(transport) = self.backend.cache_strategy() else {
            return Ok(false);
        };
        lease.begin_call().await;
        let existing = self.store.backend_conversation(&key).await?;
        if existing
            .as_ref()
            .is_some_and(|r| r.state == ConversationState::Pending)
        {
            return Ok(false);
        }
        let structurally_valid = existing.as_ref().filter(|r| {
            r.state == ConversationState::Clean
                && r.fingerprint == fingerprint
                && r.backend_identity == self.identity
                && r.handle.is_some()
                && r.authority.boundary() == scope.boundary()
        });
        let saved_state = structurally_valid.map(|r| SavedAnchorState {
            anchor_entry_id: r.anchor_entry_id.as_deref(),
            synced_entry_ids: Some(r.synced_entry_ids.as_slice()),
            synced_entry_count: r.synced_entry_ids.len(),
            compaction_generation: r.compaction_generation,
            last_input_tokens: r.last_input_tokens,
            last_used_at: r.last_used_at,
        });
        let plan = plan_prefix_window(PrefixWindowInput {
            saved: saved_state,
            entries: &context.history,
            compaction: context.compaction,
            required_from_entry_id: context.required_from_entry_id.as_deref(),
            input_bytes: 0,
            linear_calls: structurally_valid.map_or(0, |r| r.calls),
            include_input_in_delta: false,
            cache_idle_ttl: self.backend.cache_idle_ttl(),
            now_unix_secs: now_unix_secs(),
            cache_expired: false,
        })?;
        let active_entries = &context.history[plan.anchor_idx..];
        let messages = context.messages_for_entries(active_entries);
        let error_tokens = self.policy.context_limit.error_tokens();

        if let Some(r) = structurally_valid
            && !plan.compacted
            && !plan.anchor_reset
            && entries_start_with(active_entries, &r.synced_entry_ids)
            && messages
                .get(..r.history_count)
                .is_some_and(|prefix| configuration_fingerprint(prefix) == r.history_digest)
        {
            if let Some(observed) = r.last_input_tokens.filter(|n| *n >= error_tokens) {
                if r.calls <= 1 {
                    lease.invalidate();
                    let mut retiring = r.clone();
                    retiring.state = ConversationState::Stale;
                    self.save(retiring).await?;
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
            } else {
                // Existing warm session is already compatible; nothing to seed.
                return Ok(false);
            }
        }

        if let Some(mut old) = existing
            && let Some(h) = old.handle.clone()
        {
            lease.invalidate();
            old.state = ConversationState::Stale;
            self.save(old).await?;
            let _ = self.backend.close(&h).await;
        }

        let mut prewarm_context = context.clone();
        prewarm_context.authority = Some(scope.clone());
        prewarm_context.input = types::CallInput::Text(HISTORY_PREWARM_ACK_PROMPT.to_owned());
        let mut record = BackendConversation {
            owner_id: self.owner_id.clone(),
            invocation_id: uuid::Uuid::now_v7().to_string(),
            key: key.clone(),
            backend: self.backend.name().into(),
            model: self.backend.model().into(),
            authority: scope,
            fingerprint,
            backend_identity: self.identity(),
            handle: None,
            state: ConversationState::InFlight,
            anchor_entry_id: plan.anchor_entry_id.clone(),
            synced_entry_ids: Vec::new(),
            history_count: 0,
            history_digest: String::new(),
            calls: 0,
            compaction_generation: plan.compaction_generation,
            last_input_tokens: None,
            last_used_at: None,
        };
        let events = Events {
            scratch_cleanup: None,
            store: Some(self.store.clone()),
            record: record.clone(),
            lease: Some(lease),
        };
        let mut retirement = self.own_retirement(events);
        self.save(record.clone()).await?;
        let sync = SessionSyncInput {
            active_entries,
            synced_entry_count: 0,
            synced_message_count: 0,
        };
        let result = transport
            .prewarm_session(request, &prewarm_context, sync, retirement.events())
            .await;
        let mut handle = None;
        let result = result.map(|mut out| {
            handle = out.handle;
            if handle.is_some() {
                retirement.events().record.handle.clone_from(&handle);
            }
            out.output.metrics.physical_input_tokens = out.physical_input_tokens;
            out.output.metrics.record_strategy(
                CacheStrategyKind::SingleSessionOnly,
                Some(key.clone()),
                plan.compacted,
                false,
            );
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
                warn_if_compaction_limit_undersized(
                    &record.backend,
                    &record.model,
                    &record.authority.lane,
                    context.compaction,
                    plan.compacted,
                    out.metrics.physical_input_tokens,
                );
                record.handle = match handle {
                    Some(handle) => Some(handle),
                    None => retirement.events().record.handle.clone(),
                };
                record.state = ConversationState::Clean;
                record.calls = 1;
                record.anchor_entry_id = plan.anchor_entry_id;
                record.synced_entry_ids = active_entries.iter().map(|e| e.id.clone()).collect();
                record.history_count = messages.len();
                record.history_digest = configuration_fingerprint(&messages);
                record.compaction_generation = plan.compaction_generation;
                if let Some(tokens) = out.metrics.physical_input_tokens {
                    record.last_input_tokens = Some(tokens);
                }
                record.last_used_at = Some(now_unix_secs());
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
                tracing::warn!(
                    error = %format_args!("{error:#}"),
                    attempt = %self.attempt,
                    "backend lifecycle notification failed; next call rebuilds pending context"
                );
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
        validate_compaction_policy(context.compaction)?;
        let request = types::Invocation::new(request).check()?;
        if let Err(error) = backend.check_configuration() {
            backend.invalidate_configuration().await?;
            return Err(error);
        }
        let plan = plan_prefix_window(PrefixWindowInput {
            saved: None,
            entries: &context.history,
            compaction: context.compaction,
            required_from_entry_id: context.required_from_entry_id.as_deref(),
            input_bytes: context.input.text().len(),
            linear_calls: 0,
            include_input_in_delta: false,
            cache_idle_ttl: None,
            now_unix_secs: now_unix_secs(),
            cache_expired: false,
        })?;
        let active_entries = &context.history[plan.anchor_idx..];
        let tasks = TaskTracker::new();
        tasks.close();
        let mut events = OneShotEvents(tasks.clone());
        let strategy_kind = backend.cache_strategy_kind();
        let run = async {
            match backend.cache_strategy() {
                CacheStrategy::ImplicitCrossSession(transport) => {
                    transport
                        .generate_with_prefix(&request, &context, active_entries, None)
                        .await
                }
                CacheStrategy::ExplicitCrossSession(ExplicitCacheTransport::ImmutableHandle(
                    transport,
                )) => {
                    let messages = context.messages_for_entries(active_entries);
                    let delivery = Delivery::Inline {
                        messages: &messages,
                    };
                    transport
                        .generate_with_delivery(&request, &context, &delivery)
                        .await
                }
                CacheStrategy::ExplicitCrossSession(ExplicitCacheTransport::IncrementalFork(
                    transport,
                )) => {
                    transport
                        .generate_linear(&request, &context, None, active_entries, &mut events)
                        .await
                }
                CacheStrategy::SingleSessionOnly(transport) => {
                    let sync = SessionSyncInput {
                        active_entries,
                        synced_entry_count: 0,
                        synced_message_count: 0,
                    };
                    transport
                        .generate_session(&request, &context, None, sync, &mut events)
                        .await
                }
            }
        };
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
        let lane = context
            .authority
            .as_ref()
            .map_or(request.request().name.as_str(), |a| a.lane.as_str());
        let mut out = result.map_err(|err| {
            attach_lane_to_context_error(err, lane, backend.policy().context_limit)
        })?;
        if let Some(handle) = &out.handle {
            backend.close(handle).await?;
        }
        out.output
            .metrics
            .record_strategy(strategy_kind, None, plan.compacted, false);
        evaluate_response(
            backend.as_ref(),
            lane,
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

#[cfg(test)]
mod tests {
    use super::*;
    use nekos_contracts::Usage;
    use serde_json::json;
    use std::sync::Mutex;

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

    fn sample_request(name: &str) -> StructuredRequest {
        StructuredRequest {
            logical_context: None,
            name: name.into(),
            instructions: "system instructions".into(),
            input: "current payload".into(),
            schema: json!({"type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"],"additionalProperties":false}),
            options: types::CallOptions::default(),
        }
    }

    fn test_policy() -> SessionPolicy {
        SessionPolicy::new(ContextLimitPolicy::new(200_000, 0.8, 0.9).unwrap())
    }

    fn ok_response(tokens: u64, handle: Option<String>, val: Value) -> BackendResponse {
        BackendResponse {
            physical_input_tokens: Some(tokens),
            output: ModelOutput {
                value: val,
                usage: Usage {
                    input_tokens: tokens,
                    ..Usage::ZERO
                },
                metrics: types::ModelMetrics {
                    physical_input_tokens: Some(tokens),
                    ..types::ModelMetrics::default()
                },
                input: None,
                context: (),
            },
            response: Some(ModelContent::model_text(r#"{"ok":true}"#)),
            handle,
        }
    }

    #[test]
    fn prefix_scope_and_compaction_policy_validate_and_roundtrip() {
        assert_eq!(PrefixScope::Private.as_option(), None);
        assert_eq!(PrefixScope::Private.as_str(), "none");
        assert_eq!(
            serde_json::to_value(&PrefixScope::Private).unwrap(),
            json!("none")
        );
        assert_eq!(
            serde_json::from_value::<PrefixScope>(json!("none")).unwrap(),
            PrefixScope::Private
        );
        assert_eq!(
            serde_json::from_value::<PrefixScope>(json!("review")).unwrap(),
            PrefixScope::Shared("review".into())
        );
        for bad in [json!(""), json!("   "), json!(" review"), json!("review ")] {
            assert!(serde_json::from_value::<PrefixScope>(bad).is_err());
        }

        assert!(CompactionPolicy::compact(1023, 4).is_err());
        assert!(CompactionPolicy::compact(1024, 0).is_err());
        assert!(CompactionPolicy::compact(1024, 1001).is_err());
        assert_eq!(
            CompactionPolicy::compact(1024, 1).unwrap(),
            CompactionPolicy::Compact {
                limit_tokens: 1024,
                retain_turns: 1
            }
        );
    }

    #[test]
    fn fresh_snapshot_emits_no_request_prefix_or_authority_uuids() {
        let authority = sample_authority();
        let mut context = LogicalContext::snapshot("current payload".into(), Some(authority.clone()));
        context.fixed = vec![ModelContent::user_text("fixed data")];
        context.history = vec![HistoryEntry::user_text("t1", "history data")];

        let wire = context.wire_input();
        assert_eq!(wire, context.wire_input_for_session(true, false));
        assert_eq!(wire, "fixed data\n\nhistory data\n\ncurrent payload");
        assert!(!wire.contains("[NEKOS_REQUEST"));
        assert_no_authority_uuids(&wire, &authority);
    }

    #[test]
    fn reused_snapshot_emits_uuid_free_incremental_anchor_when_authority_is_present() {
        let authority = sample_authority();
        let mut context = LogicalContext::snapshot("current payload".into(), Some(authority.clone()));
        context.fixed = vec![ModelContent::user_text("fixed data")];
        context.history = vec![HistoryEntry::user_text("t1", "history data")];

        let reused = context.wire_input_for_session(true, true);
        assert!(reused.contains("[NEKOS_REQUEST rev=3 turns=2]"));
        assert!(reused.contains("cumulative committed history entries"));
        assert!(reused.ends_with("current payload"));
        assert_no_authority_uuids(&reused, &authority);

        context.authority = None;
        let reused_no_authority = context.wire_input_for_session(true, true);
        assert_eq!(reused_no_authority, "fixed data\n\nhistory data\n\ncurrent payload");
        assert!(!reused_no_authority.contains("[NEKOS_REQUEST"));
    }

    #[test]
    fn history_context_never_prepends_snapshot_anchor_and_authority_stays_in_fingerprint() {
        let mut authority = sample_authority();
        let mut context = LogicalContext::history("current writer input".into(), Some(authority.clone()));
        context.history = vec![HistoryEntry::user_text("t1", "turn 1")];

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

    // ---- Strategy Mock Backends & End-to-End Runtime Engine Tests ----

    struct MockImplicitBackend {
        calls: Mutex<Vec<(Vec<String>, Option<String>)>>,
        tokens: Mutex<u64>,
        idle_ttl: Option<std::time::Duration>,
    }
    impl MockImplicitBackend {
        fn new(tokens: u64) -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                tokens: Mutex::new(tokens),
                idle_ttl: Some(std::time::Duration::from_secs(3600)),
            }
        }
        fn with_idle_ttl(mut self, ttl: Option<std::time::Duration>) -> Self {
            self.idle_ttl = ttl;
            self
        }
    }
    impl ImplicitPrefixTransport for MockImplicitBackend {
        fn generate_with_prefix<'a>(
            &'a self,
            _request: &'a types::Invocation<types::OptionsChecked>,
            _context: &'a LogicalContext,
            active_entries: &'a [HistoryEntry],
            prompt_cache_key: Option<&'a str>,
        ) -> BackendFuture<'a, BackendResponse> {
            Box::pin(async move {
                self.calls.lock().unwrap().push((
                    active_entries.iter().map(|e| e.id.clone()).collect(),
                    prompt_cache_key.map(str::to_owned),
                ));
                let tok = *self.tokens.lock().unwrap();
                Ok(ok_response(tok, None, json!({"ok": true})))
            })
        }
    }
    impl Backend for MockImplicitBackend {
        fn cache_strategy(&self) -> CacheStrategy<'_> {
            CacheStrategy::ImplicitCrossSession(self)
        }
        fn cache_idle_ttl(&self) -> Option<std::time::Duration> {
            self.idle_ttl
        }
        fn name(&self) -> &'static str {
            "openai"
        }
        fn model(&self) -> &'static str {
            "gpt-test"
        }
        fn identity(&self) -> String {
            "mock-implicit".into()
        }
        fn policy(&self) -> SessionPolicy {
            test_policy()
        }
    }

    #[tokio::test]
    async fn implicit_cross_session_persists_anchor_compacts_and_shares_scope() {
        let store = Storage::open_in_memory().await.unwrap();
        let backend = Arc::new(MockImplicitBackend::new(3_800));
        let rt = Runtime::new(backend.clone(), store.clone());
        assert_eq!(rt.cache_strategy(), CacheStrategyKind::ImplicitCrossSession);

        let make_ctx = |lane: &str, count: usize| {
            let mut auth = sample_authority();
            auth.lane = lane.into();
            let mut ctx = LogicalContext::snapshot("req".into(), Some(auth))
                .with_prefix_scope(PrefixScope::Shared("review".into()))
                .with_compaction(CompactionPolicy::compact(4_000, 2).unwrap());
            ctx.fixed = vec![ModelContent::user_text("scene")];
            ctx.history = (1..=count)
                .map(|i| HistoryEntry::user_text(format!("t{i}"), "a".repeat(900)))
                .collect();
            ctx
        };

        // Call 1 (cold start with 3 entries): retain_turns=2 -> initializes anchor at t2!
        let c1 = make_ctx("audit:a", 3);
        let r1 = rt.execute(sample_request("audit"), &c1).await.unwrap();
        assert_eq!(
            r1.output.metrics.cache_strategy,
            Some(CacheStrategyKind::ImplicitCrossSession)
        );
        assert_eq!(r1.output.metrics.compacted, Some(false));
        assert_eq!(r1.output.metrics.session_reused, Some(false));
        assert!(r1.output.metrics.prefix_cache_key.is_some());

        // Call 2 from DIFFERENT lane sharing PrefixScope::Shared("review") at same 3 entries ->
        // reuses exact same anchor & cache key!
        let c2 = make_ctx("audit:b", 3);
        let r2 = rt.execute(sample_request("audit"), &c2).await.unwrap();
        assert_eq!(r2.output.metrics.prefix_cache_key, r1.output.metrics.prefix_cache_key);
        assert_eq!(r2.output.metrics.compacted, Some(false));
        assert_eq!(r2.output.metrics.session_reused, Some(true));

        // Call 3 adds t4 (900 bytes => +300 est tokens at /3 => 3800 + 300 = 4100 >= 4000) ->
        // compacts to [t3, t4], incrementing compaction_generation and rotating prompt_cache_key!
        let c3 = make_ctx("audit:a", 4);
        let r3 = rt.execute(sample_request("audit"), &c3).await.unwrap();
        assert_eq!(r3.output.metrics.compacted, Some(true));
        assert_eq!(r3.output.metrics.session_reused, Some(false));

        {
            let calls = backend.calls.lock().unwrap();
            assert_eq!(calls[0].0, vec!["t2", "t3"]);
            assert_eq!(calls[1].0, vec!["t2", "t3"]);
            assert_eq!(calls[0].1, calls[1].1);
            assert_eq!(calls[2].0, vec!["t3", "t4"]);
            assert_ne!(calls[1].1, calls[2].1);
        }

        // prewarm_prefix returns Ok(false) for ImplicitCrossSession.
        assert!(
            !rt.prewarm_prefix(sample_request("audit"), &c3, CancellationToken::new())
                .await
                .unwrap()
        );
    }

    struct MockImmutableBackend {
        creates: Mutex<Vec<usize>>,
        deliveries: Mutex<Vec<(Option<String>, usize)>>,
        tokens: Mutex<u64>,
        expires_at: Mutex<String>,
    }
    impl MockImmutableBackend {
        fn new(tokens: u64) -> Self {
            Self {
                creates: Mutex::new(Vec::new()),
                deliveries: Mutex::new(Vec::new()),
                tokens: Mutex::new(tokens),
                expires_at: Mutex::new("2099-01-01T00:00:00Z".into()),
            }
        }
    }
    impl ImmutablePrefixCacheTransport for MockImmutableBackend {
        fn create_cache<'a>(
            &'a self,
            _instructions: &'a str,
            contents: &'a [&'a ModelContent],
            _display_name: &'a str,
            _ttl_seconds: u64,
        ) -> BackendFuture<'a, types::CacheOutput> {
            let content_len = contents.len();
            Box::pin(async move {
                let n = {
                    let mut creates = self.creates.lock().unwrap();
                    creates.push(content_len);
                    creates.len()
                };
                let expires_at = self.expires_at.lock().unwrap().clone();
                Ok(types::CacheOutput {
                    name: format!("cachedContents/mock-{n}"),
                    expires_at,
                    cached_tokens: *self.tokens.lock().unwrap(),
                })
            })
        }
        fn renew_cache<'a>(
            &'a self,
            name: &'a str,
            _ttl_seconds: u64,
        ) -> BackendFuture<'a, types::CacheOutput> {
            let name = name.to_owned();
            Box::pin(async move {
                Ok(types::CacheOutput {
                    name,
                    expires_at: "2099-01-01T00:00:00Z".into(),
                    cached_tokens: 1000,
                })
            })
        }
        fn count_tokens<'a>(&'a self, _contents: &'a [&'a ModelContent]) -> BackendFuture<'a, u64> {
            Box::pin(async { Ok(500) })
        }
        fn generate_with_delivery<'a>(
            &'a self,
            _request: &'a types::Invocation<types::OptionsChecked>,
            _context: &'a LogicalContext,
            delivery: &'a Delivery<'a>,
        ) -> BackendFuture<'a, BackendResponse> {
            Box::pin(async move {
                match delivery {
                    Delivery::Inline { messages } => {
                        self.deliveries.lock().unwrap().push((None, messages.len()));
                    }
                    Delivery::Cached { name, tail } => {
                        self.deliveries
                            .lock()
                            .unwrap()
                            .push((Some(name.clone()), tail.len()));
                    }
                }
                let tok = *self.tokens.lock().unwrap();
                Ok(ok_response(tok, None, json!({"ok": true})))
            })
        }
    }
    impl Backend for MockImmutableBackend {
        fn cache_strategy(&self) -> CacheStrategy<'_> {
            CacheStrategy::ExplicitCrossSession(ExplicitCacheTransport::ImmutableHandle(self))
        }
        fn name(&self) -> &'static str {
            "gemini"
        }
        fn model(&self) -> &'static str {
            "gemini-test"
        }
        fn identity(&self) -> String {
            "mock-gemini".into()
        }
        fn policy(&self) -> SessionPolicy {
            test_policy()
        }
    }

    #[tokio::test]
    async fn gemini_supports_explicit_cache_for_snapshots_and_prefix_group_fanout() {
        let store = Storage::open_in_memory().await.unwrap();
        let session = store
            .create_session_with_documents("2026-01-01T00:00:00Z", "player", vec![])
            .await
            .unwrap();
        let backend = Arc::new(MockImmutableBackend::new(2_500));
        let rt = Runtime::new(backend.clone(), store.clone());
        let lanes = rt.open_session(&session.id).unwrap();
        let rt = rt.with_session(&lanes);

        let make_ctx = |lane: &str| {
            let auth = Authority {
                session_id: session.id.clone(),
                lane: lane.into(),
                context_revision: 0,
                parent_turn_id: None,
                attempt_id: Some("att-1".into()),
                request_id: "req-1".into(),
                committed_turn_ids: vec!["t1".into()],
            };
            let mut ctx = LogicalContext::snapshot("draft".into(), Some(auth))
                .with_prefix_scope(PrefixScope::Shared("review".into()));
            ctx.fixed = vec![ModelContent::user_text("scene")];
            ctx.history = vec![HistoryEntry::user_text("t1", "turn 1")];
            ctx
        };

        let tracker = TaskTracker::new();
        let ctx_a = make_ctx("audit:a");
        let ctx_b = make_ctx("audit:b");
        let group = rt
            .prefix_group(sample_request("review"), ctx_a.clone(), &lanes, &tracker)
            .unwrap();
        group.warm().await.unwrap();
        assert_eq!(backend.creates.lock().unwrap().len(), 1);

        let (ra, rb) = tokio::join!(
            group.execute(&rt, sample_request("review"), &ctx_a),
            group.execute(&rt, sample_request("review"), &ctx_b)
        );
        let ra = ra.unwrap();
        let rb = rb.unwrap();
        // Both fan-out calls reused the single prewarmed Gemini cachedContents handle!
        assert_eq!(backend.creates.lock().unwrap().len(), 1);
        assert_eq!(ra.output.metrics.session_reused, Some(true));
        assert_eq!(rb.output.metrics.session_reused, Some(true));
        assert_eq!(
            ra.output.metrics.cache_strategy,
            Some(CacheStrategyKind::ExplicitCrossSession)
        );

        // prewarm_history works for Gemini Writer lane too.
        let mut hist_ctx = LogicalContext::history("write".into(), Some(Authority {
            session_id: session.id.clone(),
            lane: "writer".into(),
            context_revision: 0,
            parent_turn_id: None,
            attempt_id: None,
            request_id: "req-w".into(),
            committed_turn_ids: vec!["t1".into()],
        }));
        hist_ctx.history = vec![HistoryEntry::user_text("t1", "turn 1")];
        assert!(
            rt.prewarm_history(sample_request("writer"), &hist_ctx, CancellationToken::new())
                .await
                .unwrap()
        );
        // Second call sees already-warm cache -> returns false.
        assert!(
            !rt.prewarm_history(sample_request("writer"), &hist_ctx, CancellationToken::new())
                .await
                .unwrap()
        );

        lanes.close().await;
        tracker.close();
        tracker.wait().await;
    }

    #[tokio::test]
    async fn expired_gemini_explicit_cache_compacts_compact_lane_and_preserves_full_lane() {
        let store = Storage::open_in_memory().await.unwrap();
        let backend = Arc::new(MockImmutableBackend::new(2_000));
        // Issue an already-expired cache timestamp on the first create so the next turn sees expiry.
        *backend.expires_at.lock().unwrap() = "2020-01-01T00:00:00Z".into();
        let rt = Runtime::new(backend.clone(), store.clone());

        let make_ctx = |lane: &str, compaction: CompactionPolicy, count: usize| {
            let mut auth = sample_authority();
            auth.lane = lane.into();
            let mut ctx = LogicalContext::snapshot("req".into(), Some(auth))
                .with_compaction(compaction);
            ctx.fixed = vec![ModelContent::user_text("scene")];
            ctx.history = (1..=count)
                .map(|i| HistoryEntry::user_text(format!("t{i}"), format!("turn {i}")))
                .collect();
            ctx
        };

        // 1. Compact lane: Turn 1 starts at [t1, t2] (len 2 == retain_turns), creates expired cache
        //    with fixed + 2 entries = 3 messages.
        let compact_policy = CompactionPolicy::compact(100_000, 2).unwrap();
        let c1 = make_ctx("compact-lane", compact_policy, 2);
        let r1 = rt.execute(sample_request("compact"), &c1).await.unwrap();
        assert_eq!(r1.output.metrics.compacted, Some(false));

        // Turn 2 grows to 5 entries [t1..t5] while cachedContent has expired: must proactively
        // compact back to retain_turns=2 ([t4, t5] + fixed = 3 messages) before create_cache!
        *backend.expires_at.lock().unwrap() = "2099-01-01T00:00:00Z".into();
        let c2 = make_ctx("compact-lane", compact_policy, 5);
        let r2 = rt.execute(sample_request("compact"), &c2).await.unwrap();
        assert_eq!(r2.output.metrics.compacted, Some(true));
        assert_eq!(r2.output.metrics.session_reused, Some(false));

        // 2. Full lane: expired cachedContent must NOT compact (recreates with all fixed + 5 entries = 6 messages).
        *backend.expires_at.lock().unwrap() = "2020-01-01T00:00:00Z".into();
        let f1 = make_ctx("full-lane", CompactionPolicy::Full, 2);
        rt.execute(sample_request("full"), &f1).await.unwrap();
        *backend.expires_at.lock().unwrap() = "2099-01-01T00:00:00Z".into();
        let f2 = make_ctx("full-lane", CompactionPolicy::Full, 5);
        let rf2 = rt.execute(sample_request("full"), &f2).await.unwrap();
        assert_eq!(rf2.output.metrics.compacted, Some(false));

        let created_lens = backend.creates.lock().unwrap().clone();
        assert_eq!(created_lens, vec![3, 3, 3, 6]);
    }

    #[tokio::test]
    async fn implicit_idle_ttl_compacts_stale_anchor_after_ttl_elapsed() {
        assert_eq!(COMPACTION_DELTA_BYTES_PER_TOKEN, 3);
        let store = Storage::open_in_memory().await.unwrap();
        let backend = Arc::new(
            MockImplicitBackend::new(2_000).with_idle_ttl(Some(std::time::Duration::from_secs(300))),
        );
        let rt = Runtime::new(backend.clone(), store.clone());

        let make_ctx = |count: usize| {
            let mut ctx = LogicalContext::snapshot("req".into(), Some(sample_authority()))
                .with_compaction(CompactionPolicy::compact(100_000, 2).unwrap());
            ctx.fixed = vec![ModelContent::user_text("scene")];
            ctx.history = (1..=count)
                .map(|i| HistoryEntry::user_text(format!("t{i}"), "hello"))
                .collect();
            ctx
        };

        let r1 = rt.execute(sample_request("audit"), &make_ctx(2)).await.unwrap();
        let key = r1.output.metrics.prefix_cache_key.clone().unwrap();

        // Backdate last_used_at beyond the 300s idle TTL.
        store
            .save_backend_prefix_cache(
                &key,
                &PrefixCache::ImplicitAnchor {
                    anchor_entry_id: Some("t1".into()),
                    active_turns: 2,
                    compaction_generation: 0,
                    last_input_tokens: Some(2_000),
                    last_used_at: Some(now_unix_secs() - 600),
                },
            )
            .await
            .unwrap();

        // Next call with 5 entries triggers idle-TTL compaction back to [t4, t5]!
        let r2 = rt.execute(sample_request("audit"), &make_ctx(5)).await.unwrap();
        assert_eq!(r2.output.metrics.compacted, Some(true));
        assert_eq!(r2.output.metrics.session_reused, Some(false));
        let calls = backend.calls.lock().unwrap();
        assert_eq!(calls[0].0, vec!["t1", "t2"]);
        assert_eq!(calls[1].0, vec!["t4", "t5"]);
    }

    struct MockForkBackend {
        next_id: Mutex<u64>,
        base_syncs: Mutex<Vec<(Option<String>, String)>>,
        forks: Mutex<Vec<String>>,
        linear_calls: Mutex<Vec<(Option<String>, Vec<String>)>>,
        closed: Mutex<Vec<String>>,
        tokens: Mutex<u64>,
    }
    impl MockForkBackend {
        fn new(tokens: u64) -> Self {
            Self {
                next_id: Mutex::new(0),
                base_syncs: Mutex::new(Vec::new()),
                forks: Mutex::new(Vec::new()),
                linear_calls: Mutex::new(Vec::new()),
                closed: Mutex::new(Vec::new()),
                tokens: Mutex::new(tokens),
            }
        }
        fn alloc(&self, prefix: &str) -> String {
            let mut n = self.next_id.lock().unwrap();
            *n += 1;
            format!("{prefix}-{n}")
        }
    }
    impl IncrementalForkTransport for MockForkBackend {
        fn sync_base_thread<'a>(
            &'a self,
            _request: &'a types::Invocation<types::OptionsChecked>,
            handle: Option<&'a str>,
            delta_text: &'a str,
            events: &'a mut dyn SessionEvents,
        ) -> BackendFuture<'a, ModelOutput<Value, String>> {
            Box::pin(async move {
                self.base_syncs
                    .lock()
                    .unwrap()
                    .push((handle.map(str::to_owned), delta_text.to_owned()));
                let id = if let Some(h) = handle {
                    h.to_owned()
                } else {
                    let id = self.alloc("base");
                    events.initialized(&id).await?;
                    id
                };
                let tok = *self.tokens.lock().unwrap();
                Ok(ModelOutput {
                    value: json!({"ok": true}),
                    usage: Usage::ZERO,
                    metrics: types::ModelMetrics {
                        physical_input_tokens: Some(tok),
                        ..types::ModelMetrics::default()
                    },
                    input: Some(delta_text.to_owned()),
                    context: id,
                })
            })
        }
        fn create_ephemeral_fork<'a>(
            &'a self,
            _request: &'a types::Invocation<types::OptionsChecked>,
            base_handle: &'a str,
        ) -> BackendFuture<'a, String> {
            let base = base_handle.to_owned();
            Box::pin(async move {
                self.forks.lock().unwrap().push(base);
                Ok(self.alloc("fork"))
            })
        }
        fn generate_ephemeral_fork<'a>(
            &'a self,
            _request: &'a types::Invocation<types::OptionsChecked>,
            _fork_handle: &'a str,
            _tail_input: &'a str,
        ) -> BackendFuture<'a, BackendResponse> {
            Box::pin(async move {
                let tok = *self.tokens.lock().unwrap();
                Ok(ok_response(tok, None, json!({"ok": true})))
            })
        }
        fn generate_linear<'a>(
            &'a self,
            _request: &'a types::Invocation<types::OptionsChecked>,
            _context: &'a LogicalContext,
            handle: Option<&'a str>,
            delta_entries: &'a [HistoryEntry],
            events: &'a mut dyn SessionEvents,
        ) -> BackendFuture<'a, BackendResponse> {
            Box::pin(async move {
                self.linear_calls.lock().unwrap().push((
                    handle.map(str::to_owned),
                    delta_entries.iter().map(|e| e.id.clone()).collect(),
                ));
                let id = if let Some(h) = handle {
                    h.to_owned()
                } else {
                    let id = self.alloc("linear");
                    events.initialized(&id).await?;
                    id
                };
                let tok = *self.tokens.lock().unwrap();
                Ok(ok_response(tok, Some(id), json!({"ok": true})))
            })
        }
    }
    impl Backend for MockForkBackend {
        fn cache_strategy(&self) -> CacheStrategy<'_> {
            CacheStrategy::ExplicitCrossSession(ExplicitCacheTransport::IncrementalFork(self))
        }
        fn name(&self) -> &'static str {
            "codex-app-server"
        }
        fn model(&self) -> &'static str {
            "codex-test"
        }
        fn identity(&self) -> String {
            "mock-codex".into()
        }
        fn policy(&self) -> SessionPolicy {
            test_policy()
        }
        fn close<'a>(&'a self, handle: &'a str) -> BackendFuture<'a, ()> {
            let h = handle.to_owned();
            Box::pin(async move {
                self.closed.lock().unwrap().push(h);
                Ok(())
            })
        }
    }

    #[tokio::test]
    async fn codex_dispatches_linear_incremental_delta_vs_strict_shared_fork() {
        let store = Storage::open_in_memory().await.unwrap();
        let backend = Arc::new(MockForkBackend::new(2_000));
        let rt = Runtime::new(backend.clone(), store.clone());

        // 1. Linear + Private -> single-thread incremental delta append across skipped turns, NO base sync!
        let make_linear = |parent: Option<&str>, attempt: &str, ids: &[&str]| {
            let auth = Authority {
                session_id: "sess-1".into(),
                lane: "plan:events".into(),
                context_revision: 0,
                parent_turn_id: parent.map(str::to_owned),
                attempt_id: Some(attempt.into()),
                request_id: format!("req-{attempt}"),
                committed_turn_ids: ids.iter().map(|s| (*s).to_owned()).collect(),
            };
            let mut ctx = LogicalContext::snapshot("plan input".into(), Some(auth))
                .with_isolation(SnapshotIsolation::Linear)
                .with_prefix_scope(PrefixScope::Private)
                .with_compaction(CompactionPolicy::compact(4_500, 2).unwrap());
            ctx.fixed = vec![ModelContent::user_text("scene")];
            ctx.history = ids
                .iter()
                .map(|id| HistoryEntry::user_text(*id, format!("turn {id} body")))
                .collect();
            ctx
        };

        let c1 = make_linear(Some("t1"), "a1", &["t1"]);
        let r1 = rt.execute(sample_request("events"), &c1).await.unwrap();
        assert_eq!(r1.output.metrics.session_reused, Some(false));
        assert!(backend.base_syncs.lock().unwrap().is_empty());
        rt.finish_attempt("a1", AttemptCompletion::TurnCommitted("t2"))
            .await
            .unwrap();

        // Skip turn t2 and t3 (intermittent component!) -> Turn 4 has [t1, t2, t3]!
        // Prefix-superset match reuses the same linear thread and sends ONLY delta [t2, t3]!
        let c4 = make_linear(Some("t3"), "a4", &["t1", "t2", "t3"]);
        let r4 = rt.execute(sample_request("events"), &c4).await.unwrap();
        assert_eq!(r4.handle, r1.handle);
        assert_eq!(r4.output.metrics.session_reused, Some(true));
        rt.finish_attempt("a4", AttemptCompletion::TurnCommitted("t4"))
            .await
            .unwrap();

        // Trigger compaction by raising observed tokens above limit_tokens (4_500).
        *backend.tokens.lock().unwrap() = 5_000;
        let c5 = make_linear(Some("t4"), "a5", &["t1", "t2", "t3", "t4"]);
        let r5 = rt.execute(sample_request("events"), &c5).await.unwrap();
        assert_eq!(r5.handle, r4.handle); // still estimated 2000 + delta < 4500, now saves 5000!
        rt.finish_attempt("a5", AttemptCompletion::TurnCommitted("t5"))
            .await
            .unwrap();

        let c6 = make_linear(Some("t5"), "a6", &["t1", "t2", "t3", "t4", "t5"]);
        let r6 = rt.execute(sample_request("events"), &c6).await.unwrap();
        assert_ne!(r6.handle, r5.handle);
        assert_eq!(r6.output.metrics.compacted, Some(true));
        assert_eq!(r6.output.metrics.session_reused, Some(false));

        {
            let linear = backend.linear_calls.lock().unwrap();
            assert_eq!(linear[0], (None, vec!["t1".into()]));
            assert_eq!(linear[1], (r1.handle.clone(), vec!["t2".into(), "t3".into()]));
            assert_eq!(linear[3], (None, vec!["t4".into(), "t5".into()])); // compacted to retain_turns=2!
        }

        // 2. Strict Snapshot -> uses base thread + ephemeral fork!
        *backend.tokens.lock().unwrap() = 1_500;
        let strict_auth = Authority {
            session_id: "sess-1".into(),
            lane: "audit:continuity".into(),
            context_revision: 0,
            parent_turn_id: Some("t1".into()),
            attempt_id: Some("a-strict".into()),
            request_id: "req-s".into(),
            committed_turn_ids: vec!["t1".into()],
        };
        let mut strict_ctx = LogicalContext::snapshot("draft".into(), Some(strict_auth))
            .with_isolation(SnapshotIsolation::Strict);
        strict_ctx.fixed = vec![ModelContent::user_text("scene")];
        strict_ctx.history = vec![HistoryEntry::user_text("t1", "turn 1")];
        let rs1 = rt.execute(sample_request("audit"), &strict_ctx).await.unwrap();
        let rs2 = rt.execute(sample_request("audit"), &strict_ctx).await.unwrap();
        assert_eq!(rs1.output.metrics.session_reused, Some(true));
        assert_eq!(rs2.output.metrics.session_reused, Some(true));
        // Only 1 base sync, 2 ephemeral forks!
        assert_eq!(backend.base_syncs.lock().unwrap().len(), 1);
        assert_eq!(backend.forks.lock().unwrap().len(), 2);
    }

    type SingleSessionCall = (Option<String>, usize, Vec<String>);
    struct MockSingleSessionBackend {
        next_id: Mutex<u64>,
        calls: Mutex<Vec<SingleSessionCall>>,
        closed: Mutex<Vec<String>>,
    }
    impl MockSingleSessionBackend {
        fn new() -> Self {
            Self {
                next_id: Mutex::new(0),
                calls: Mutex::new(Vec::new()),
                closed: Mutex::new(Vec::new()),
            }
        }
    }
    impl SingleSessionTransport for MockSingleSessionBackend {
        fn generate_session<'a>(
            &'a self,
            _request: &'a types::Invocation<types::OptionsChecked>,
            _context: &'a LogicalContext,
            handle: Option<&'a str>,
            sync: SessionSyncInput<'a>,
            events: &'a mut dyn SessionEvents,
        ) -> BackendFuture<'a, BackendResponse> {
            Box::pin(async move {
                let delta_ids: Vec<String> = sync.active_entries
                    [sync.synced_entry_count.min(sync.active_entries.len())..]
                    .iter()
                    .map(|e| e.id.clone())
                    .collect();
                self.calls.lock().unwrap().push((
                    handle.map(str::to_owned),
                    sync.synced_entry_count,
                    delta_ids,
                ));
                let id = if let Some(h) = handle {
                    h.to_owned()
                } else {
                    let id = {
                        let mut n = self.next_id.lock().unwrap();
                        *n += 1;
                        format!("cli-{n}")
                    };
                    events.initialized(&id).await?;
                    id
                };
                Ok(ok_response(1_200, Some(id), json!({"ok": true})))
            })
        }
        fn prewarm_session<'a>(
            &'a self,
            request: &'a types::Invocation<types::OptionsChecked>,
            context: &'a LogicalContext,
            sync: SessionSyncInput<'a>,
            events: &'a mut dyn SessionEvents,
        ) -> BackendFuture<'a, BackendResponse> {
            self.generate_session(request, context, None, sync, events)
        }
    }
    impl Backend for MockSingleSessionBackend {
        fn cache_strategy(&self) -> CacheStrategy<'_> {
            CacheStrategy::SingleSessionOnly(self)
        }
        fn name(&self) -> &'static str {
            "antigravity"
        }
        fn model(&self) -> &'static str {
            "agy-test"
        }
        fn identity(&self) -> String {
            "mock-single".into()
        }
        fn policy(&self) -> SessionPolicy {
            test_policy()
        }
        fn close<'a>(&'a self, handle: &'a str) -> BackendFuture<'a, ()> {
            let h = handle.to_owned();
            Box::pin(async move {
                self.closed.lock().unwrap().push(h);
                Ok(())
            })
        }
    }

    #[tokio::test]
    async fn single_session_strict_isolates_same_boundary_and_reuses_delta_across_turns() {
        let store = Storage::open_in_memory().await.unwrap();
        let backend = Arc::new(MockSingleSessionBackend::new());
        let rt = Runtime::new(backend.clone(), store.clone());

        let make_strict = |parent: Option<&str>, attempt: &str, ids: &[&str]| {
            let auth = Authority {
                session_id: "sess-cli".into(),
                lane: "audit:continuity".into(),
                context_revision: 0,
                parent_turn_id: parent.map(str::to_owned),
                attempt_id: Some(attempt.into()),
                request_id: format!("req-{attempt}"),
                committed_turn_ids: ids.iter().map(|s| (*s).to_owned()).collect(),
            };
            let mut ctx = LogicalContext::snapshot("draft".into(), Some(auth))
                .with_isolation(SnapshotIsolation::Strict);
            ctx.fixed = vec![ModelContent::user_text("scene")];
            ctx.history = ids
                .iter()
                .map(|id| HistoryEntry::user_text(*id, format!("turn {id}")))
                .collect();
            ctx
        };

        // Turn 2 Round 1: cold start with [t1].
        let round1 = make_strict(Some("t1"), "att-2", &["t1"]);
        let r1 = rt.execute(sample_request("audit"), &round1).await.unwrap();
        assert_eq!(r1.output.metrics.session_reused, Some(false));
        assert_eq!(
            r1.output.metrics.cache_strategy,
            Some(CacheStrategyKind::SingleSessionOnly)
        );

        // Turn 2 Round 2 (revision at SAME boundary in same attempt!): MUST NOT append onto Round 1!
        let round2 = make_strict(Some("t1"), "att-2", &["t1"]);
        let r2 = rt.execute(sample_request("audit"), &round2).await.unwrap();
        assert_ne!(
            r2.handle, r1.handle,
            "Strict revision round 2 must use a fresh isolated session"
        );
        assert_eq!(r2.output.metrics.session_reused, Some(false));
        assert_eq!(*backend.closed.lock().unwrap(), vec!["cli-1"]);

        // Commit Turn 2 ("t2") -> Turn 4 skips Turn 3 (intermittent) with [t1, t2, t3]!
        rt.finish_attempt("att-2", AttemptCompletion::TurnCommitted("t2"))
            .await
            .unwrap();
        let turn4 = make_strict(Some("t3"), "att-4", &["t1", "t2", "t3"]);
        let r4 = rt.execute(sample_request("audit"), &turn4).await.unwrap();
        assert_eq!(
            r4.handle, r2.handle,
            "Turn 4 must reuse Round 2's committed session via incremental delta"
        );
        assert_eq!(r4.output.metrics.session_reused, Some(true));

        {
            let calls = backend.calls.lock().unwrap();
            assert_eq!(calls[0], (None, 0, vec!["t1".into()]));
            assert_eq!(calls[1], (None, 0, vec!["t1".into()]));
            assert_eq!(
                calls[2],
                (r2.handle.clone(), 1, vec!["t2".into(), "t3".into()])
            );
        }

        // Branch rollback ([t1, t2_alt]) breaks prefix match -> rebuilds cleanly!
        rt.finish_attempt("att-4", AttemptCompletion::TurnCommitted("t4"))
            .await
            .unwrap();
        let rollback = make_strict(Some("t2_alt"), "att-5", &["t1", "t2_alt"]);
        let r5 = rt.execute(sample_request("audit"), &rollback).await.unwrap();
        assert_ne!(r5.handle, r4.handle);
        assert_eq!(r5.output.metrics.session_reused, Some(false));

        // ReadOnlyCompleted at the exact same boundary also forces a fresh isolated session on repeat!
        rt.finish_attempt("att-5", AttemptCompletion::ReadOnlyCompleted)
            .await
            .unwrap();
        let repeat_same_boundary = make_strict(Some("t2_alt"), "att-6", &["t1", "t2_alt"]);
        let r6 = rt
            .execute(sample_request("audit"), &repeat_same_boundary)
            .await
            .unwrap();
        assert_ne!(r6.handle, r5.handle);
        assert_eq!(r6.output.metrics.session_reused, Some(false));
    }

    #[tokio::test]
    async fn codex_prefix_group_fanout_and_prewarm_prefix_share_one_base() {
        let store = Storage::open_in_memory().await.unwrap();
        let session = store
            .create_session_with_documents("2026-01-01T00:00:00Z", "player", vec![])
            .await
            .unwrap();
        let backend = Arc::new(MockForkBackend::new(1_800));
        let rt = Runtime::new(backend.clone(), store.clone());
        let lanes = rt.open_session(&session.id).unwrap();
        let rt = rt.with_session(&lanes);

        let make_shared = |lane: &str| {
            let auth = Authority {
                session_id: session.id.clone(),
                lane: lane.into(),
                context_revision: 0,
                parent_turn_id: None,
                attempt_id: Some("att-1".into()),
                request_id: "req-1".into(),
                committed_turn_ids: vec!["t1".into()],
            };
            let mut ctx = LogicalContext::snapshot("draft".into(), Some(auth))
                .with_isolation(SnapshotIsolation::Strict)
                .with_prefix_scope(PrefixScope::Shared("review".into()));
            ctx.fixed = vec![ModelContent::user_text("scene")];
            ctx.history = vec![HistoryEntry::user_text("t1", "turn 1")];
            ctx
        };

        let ctx_a = make_shared("audit:a");
        let ctx_b = make_shared("audit:b");
        assert!(
            rt.prewarm_prefix(sample_request("review"), &ctx_a, CancellationToken::new())
                .await
                .unwrap()
        );
        assert_eq!(backend.base_syncs.lock().unwrap().len(), 1);

        let tracker = TaskTracker::new();
        let group = rt
            .prefix_group(sample_request("review"), ctx_a.clone(), &lanes, &tracker)
            .unwrap();
        let (ra, rb) = tokio::join!(
            group.execute(&rt, sample_request("review"), &ctx_a),
            group.execute(&rt, sample_request("review"), &ctx_b)
        );
        let ra = ra.unwrap();
        let rb = rb.unwrap();
        assert_eq!(backend.base_syncs.lock().unwrap().len(), 1);
        assert_eq!(backend.forks.lock().unwrap().len(), 2);
        assert_eq!(ra.output.metrics.prefix_cache_key, rb.output.metrics.prefix_cache_key);
        assert_eq!(ra.output.metrics.session_reused, Some(true));
        assert_eq!(rb.output.metrics.session_reused, Some(true));

        lanes.close().await;
        tracker.close();
        tracker.wait().await;
    }

    #[tokio::test]
    async fn single_session_history_prewarm_and_reconcile_preserve_live_session() {
        let store = Storage::open_in_memory().await.unwrap();
        let session = store
            .create_session_with_documents("2026-01-01T00:00:00Z", "player", vec![])
            .await
            .unwrap();
        let backend = Arc::new(MockSingleSessionBackend::new());
        let rt = Runtime::new(backend.clone(), store.clone());
        let lanes = rt.open_session(&session.id).unwrap();
        let rt = rt.with_session(&lanes);

        let mut ctx = LogicalContext::history(
            "write turn 1".into(),
            Some(Authority {
                session_id: session.id.clone(),
                lane: "writer".into(),
                context_revision: 0,
                parent_turn_id: None,
                attempt_id: Some("att-1".into()),
                request_id: "req-1".into(),
                committed_turn_ids: vec![],
            }),
        );
        ctx.fixed = vec![ModelContent::user_text("CANON")];

        // Cold prewarm_history seeds the writer lane.
        assert!(
            rt.prewarm_history(sample_request("writer"), &ctx, CancellationToken::new())
                .await
                .unwrap()
        );
        // Second prewarm sees already-warm session -> returns false.
        assert!(
            !rt.prewarm_history(sample_request("writer"), &ctx, CancellationToken::new())
                .await
                .unwrap()
        );
        // First writer turn reuses the prewarmed session!
        let r1 = rt.execute(sample_request("writer"), &ctx).await.unwrap();
        assert_eq!(r1.output.metrics.session_reused, Some(true));

        // Reconcile committed messages -> Turn 2 reuses exact same handle!
        let committed = vec![
            ModelContent::user_text("CANON"),
            ModelContent::user_text("compact user 1"),
            r1.response.clone().unwrap(),
        ];
        rt.finish_attempt_with_history(
            "att-1",
            AttemptCompletion::TurnCommitted("t1"),
            &[HistoryLaneOutcome::Reconcile {
                lane: "writer",
                committed_messages: &committed,
            }],
        )
        .await
        .unwrap();

        let mut ctx2 = LogicalContext::history(
            "write turn 2".into(),
            Some(Authority {
                session_id: session.id.clone(),
                lane: "writer".into(),
                context_revision: 0,
                parent_turn_id: Some("t1".into()),
                attempt_id: Some("att-2".into()),
                request_id: "req-2".into(),
                committed_turn_ids: vec!["t1".into()],
            }),
        );
        ctx2.fixed = vec![ModelContent::user_text("CANON")];
        ctx2.history = vec![HistoryEntry::new(
            "t1",
            vec![
                ModelContent::user_text("compact user 1"),
                r1.response.clone().unwrap(),
            ],
        )];
        let r2 = rt.execute(sample_request("writer"), &ctx2).await.unwrap();
        assert_eq!(r2.handle, r1.handle);
        assert_eq!(r2.output.metrics.session_reused, Some(true));

        // Invalidate closes the handle; Turn 3 starts fresh.
        rt.finish_attempt_with_history(
            "att-2",
            AttemptCompletion::TurnCommitted("t2"),
            &[HistoryLaneOutcome::Invalidate { lane: "writer" }],
        )
        .await
        .unwrap();
        let mut ctx3 = ctx2.clone();
        ctx3.authority.as_mut().unwrap().parent_turn_id = Some("t2".into());
        ctx3.authority.as_mut().unwrap().attempt_id = Some("att-3".into());
        let r3 = rt.execute(sample_request("writer"), &ctx3).await.unwrap();
        assert_ne!(r3.handle, r2.handle);
        assert_eq!(r3.output.metrics.session_reused, Some(false));

        lanes.close().await;
    }
}
