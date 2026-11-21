//! Component-independent logical context and physical backend execution.
use nekos_storage::Storage;
pub mod backends;
pub(crate) mod cache;
mod sessions;
pub mod types;
use crate::types::{
    CallInput, ModelContent, ModelOutput, StructuredRequest, configuration_fingerprint,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{borrow::Cow, fmt::Write as _, future::Future, pin::Pin, sync::Arc};
use tokio::sync::Mutex;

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
            fixed: vec![],
            history: vec![],
            input,
        }
    }
    /// Components choose these paths; infrastructure only renders the selected pieces.
    pub fn json_snapshot(
        input: &CallInput,
        authority: Option<Authority>,
        fixed_paths: &[&str],
        history_paths: &[&str],
    ) -> Result<Self> {
        let mut dynamic: Value = serde_json::from_str(&input.text())?;
        let mut fixed = serde_json::Map::new();
        let mut history = serde_json::Map::new();
        let mut bindings = Vec::new();
        for (paths, target) in [(fixed_paths, &mut fixed), (history_paths, &mut history)] {
            for path in paths {
                let parts: Vec<_> = path.split('.').map(str::to_owned).collect();
                if let Some(value) = remove_json_path(&mut dynamic, &parts) {
                    bindings.push((parts, value.clone()));
                    target.insert((*path).into(), value);
                }
            }
        }
        let render = |label: &str,
                      values: serde_json::Map<String, Value>|
         -> Result<Vec<ModelContent>> {
            if values.is_empty() {
                return Ok(vec![]);
            }
            Ok(vec![ModelContent::user_text(format!(
                "{label} (dotted keys name fields in the original request; combine these fields with the current JSON request):\n{}",
                serde_json::to_string(&values)?
            ))])
        };
        Ok(Self {
            input_binding: InputBinding::JsonProjection(bindings),
            authority,
            kind: ContextKind::Snapshot,
            fixed: render("FIXED REQUEST FIELDS", fixed)?,
            history: render("SELECTED COMMITTED HISTORY", history)?,
            input: serde_json::to_string(&dynamic)?.into(),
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
            fixed: &'a [ModelContent],
            history: &'a [ModelContent],
            input: &'a CallInput,
        }
        configuration_fingerprint(&ContextFingerprint {
            protocol: "logical-context-v1",
            authority: &self.authority,
            kind: self.kind,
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
        self.wire_input_with_fixed(true)
    }
    pub(crate) fn snapshot_reference_and_tail(
        &self,
        include_fixed: bool,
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
        let mut tail = String::new();
        if let Some(a) = &self.authority {
            let _ = writeln!(
                tail,
                "[NEKOS_AUTHORITY {}]\nOnly this request's supplied context is authoritative. Earlier physical-session inputs and results are not story history.",
                serde_json::to_string(a).unwrap()
            );
        }
        tail.push_str(&self.input.text());
        (reference, tail)
    }
    pub(crate) fn wire_input_with_fixed(&self, include_fixed: bool) -> String {
        if self.kind == ContextKind::History {
            return self.input.text().into_owned();
        }
        let (reference, tail) = self.snapshot_reference_and_tail(include_fixed);
        if let Some(mut reference) = reference {
            reference.push_str("\n\n");
            reference.push_str(&tail);
            reference
        } else {
            tail
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionPolicy {
    pub reuse_snapshots: bool,
    pub history_input_limit: u64,
    pub snapshot_input_limit: u64,
    pub cache_read_ratio: Option<f64>,
}
impl SessionPolicy {
    pub fn for_backend_model(backend: &str, model: &str) -> Self {
        let input_limit = match backend {
            "codex-app-server" => match model.trim() {
                "gpt-6.1-sol" | "gpt-6.2-sol" | "gpt-6.1-terra" => 450_000,
                _ => 256_000,
            },
            "antigravity" => 256_000,
            _ => 128_000,
        };
        Self {
            reuse_snapshots: backend == "codex-app-server",
            history_input_limit: input_limit,
            snapshot_input_limit: input_limit,
            cache_read_ratio: (backend == "codex-app-server").then_some(0.1),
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
    fn policy(&self) -> SessionPolicy {
        SessionPolicy::for_backend_model(self.name(), self.model())
    }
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
    fn explicit_cache(&self) -> Option<&dyn crate::types::ExplicitCache> {
        None
    }
    fn generate<'a>(
        &'a self,
        request: &'a crate::types::Invocation<crate::types::OptionsChecked>,
        context: &'a LogicalContext,
        handle: Option<&'a str>,
        events: &'a dyn SessionEvents,
        delivery: &'a Delivery<'a>,
    ) -> BackendFuture<'a, BackendResponse>;
    fn close<'a>(&'a self, _handle: &'a str) -> BackendFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }
}
/// Records provider session initialization before the transport sends user input.
/// Failure cleanup belongs to the transport and runtime, not the event consumer.
pub trait SessionEvents: Send + Sync {
    fn initialized<'a>(&'a self, handle: &'a str) -> BackendFuture<'a, ()>;
}
struct Events {
    store: Option<Storage>,
    record: Arc<Mutex<BackendConversation>>,
}
impl SessionEvents for Events {
    fn initialized<'a>(&'a self, handle: &'a str) -> BackendFuture<'a, ()> {
        Box::pin(async move {
            let mut r = self.record.lock().await;
            r.handle = Some(handle.into());
            tracing::debug!(backend=%r.backend,model=%r.model,business_session=%r.authority.session_id,lane=%r.authority.lane,native_session=handle,"native session initialized");
            if let Some(s) = &self.store {
                s.save_backend_conversation(r.clone()).await?;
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
    guard: Option<tokio::sync::OwnedMutexGuard<()>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttemptCompletion<'a> {
    TurnCommitted(&'a str),
    ReadOnlyCompleted,
    Aborted,
}

#[derive(Clone)]
pub struct Runtime {
    owner_id: String,
    backend: Arc<dyn Backend>,
    store: Storage,
    policy: SessionPolicy,
    identity: String,
}
impl Runtime {
    fn compute_identity(backend: &dyn Backend, policy: &SessionPolicy) -> String {
        #[derive(Serialize)]
        struct RuntimeIdentity<'a> {
            protocol: &'static str,
            backend: String,
            policy: &'a SessionPolicy,
        }
        configuration_fingerprint(&RuntimeIdentity {
            protocol: "inference-runtime-v1",
            backend: backend.identity(),
            policy,
        })
    }
    pub fn new(backend: Arc<dyn Backend>, store: Storage) -> Self {
        let policy = backend.policy();
        let identity = Self::compute_identity(backend.as_ref(), &policy);
        Self {
            owner_id: uuid::Uuid::now_v7().to_string(),
            backend,
            store,
            policy,
            identity,
        }
    }
    pub fn backend(&self) -> &dyn Backend {
        self.backend.as_ref()
    }
    pub fn policy(&self) -> &SessionPolicy {
        &self.policy
    }
    pub fn with_policy(mut self, policy: SessionPolicy) -> Result<Self> {
        if policy.snapshot_input_limit == 0
            || policy.history_input_limit == 0
            || policy
                .cache_read_ratio
                .is_some_and(|r| !r.is_finite() || r <= 0.0 || r >= 1.0)
        {
            return Err(Error::InvalidConfiguration(
                "invalid backend session policy".into(),
            ));
        }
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
        let records = self.store.backend_conversations_for_attempt(attempt).await?;
        for snapshot in records {
            if snapshot.owner_id != self.owner_id || snapshot.backend_identity != self.identity {
                continue;
            }
            let lock = shared_locks()
                .get(&snapshot.authority.session_id, &snapshot.key)
                .await;
            let _guard = lock.lock().await;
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
                    r.state = ConversationState::Clean;
                    r.authority.parent_turn_id = Some(turn.into());
                    r.authority.attempt_id = None;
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
            self.save(r).await?;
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
        self.execute_checked(&request, context).await
    }
    async fn execute_checked(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        context: &LogicalContext,
    ) -> Result<BackendResponse> {
        if let Err(error) = self.backend.check_configuration() {
            self.backend.invalidate_configuration().await?;
            return Err(error);
        }
        let started = std::time::Instant::now();
        let output = if let Some(limit) = self.backend.execution_timeout() {
            tokio::time::timeout(limit, self.execute_session_call(request, context))
                .await
                .map_err(|_| {
                    Error::RequestTimeout(format!(
                        "{} inference exceeded {}s including preparation and lock wait",
                        self.backend.name(),
                        limit.as_secs()
                    ))
                })?
        } else {
            self.execute_session_call(request, context).await
        };
        tracing::debug!(
            backend = self.backend.name(),
            elapsed_ms = started.elapsed().as_millis(),
            succeeded = output.is_ok(),
            "inference execution returned"
        );
        output
    }
    async fn execute_session_call(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        context: &LogicalContext,
    ) -> Result<BackendResponse> {
        let PreparedSession {
            mut record,
            messages,
            clean_chars,
            reuse,
            reason,
            guard: _guard,
        } = self.prepare_session(request, context).await?;
        let events = Events {
            store: reuse.then(|| self.store.clone()),
            record: Arc::new(Mutex::new(record.clone())),
        };
        let mut cancellation = CancelGuard {
            backend: self.backend.clone(),
            store: events.store.clone(),
            record: events.record.clone(),
            armed: true,
        };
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
                &events,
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
            record.last_input_tokens = 0;
            record.growth_tokens = 0;
            record.seed_chars = clean_chars as u64;
            record.history_count = 0;
            record.history_digest.clear();
            *events.record.lock().await = record.clone();
            self.save(record.clone()).await?;
            result = self
                .backend
                .generate(request, context, None, &events, &delivery)
                .await
                .map(|mut out| {
                    out.output.metrics.request_attempts += 1;
                    out
                });
        }
        if result.is_ok()
            && let Err(error) = self.backend.check_configuration()
        {
            self.backend.invalidate_configuration().await?;
            result = Err(error);
        }
        match result {
            Ok(out) => {
                record.handle = match &out.handle {
                    Some(handle) => Some(handle.clone()),
                    None => events.record.lock().await.handle.clone(),
                };
                self.finish_response(record, context, messages, reuse, &out)
                    .await?;
                cancellation.armed = false;
                Ok(out)
            }
            Err(e) => {
                record = events.record.lock().await.clone();
                record.state = ConversationState::Stale;
                if reuse {
                    self.save(record.clone()).await?;
                }
                if let Some(h) = &record.handle {
                    let _ = self.backend.close(h).await;
                }
                cancellation.armed = false;
                Err(e)
            }
        }
    }
    async fn prepare_session<'a>(
        &self,
        request: &types::Invocation<types::OptionsChecked>,
        context: &'a LogicalContext,
    ) -> Result<PreparedSession<'a>> {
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
        let scope = context.authority.clone().unwrap_or_else(|| Authority {
            session_id: uuid::Uuid::now_v7().to_string(),
            lane: request.name.clone(),
            context_revision: 0,
            parent_turn_id: None,
            attempt_id: None,
            request_id: String::new(),
            committed_turn_ids: vec![],
        });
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
        let reuse = self.backend.supports_sessions()
            && context.authority.is_some()
            && (context.kind == ContextKind::History || self.policy.reuse_snapshots);
        let guard = if reuse || self.backend.explicit_cache().is_some() {
            Some(
                shared_locks()
                    .get(&scope.session_id, &key)
                    .await
                    .lock_owned()
                    .await,
            )
        } else {
            None
        };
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
                last_input_tokens: 0,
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
    ) -> Result<(Option<BackendConversation>, &'static str)> {
        let limit = if context.kind == ContextKind::History {
            self.policy.history_input_limit
        } else {
            self.policy.snapshot_input_limit
        };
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
            let rotate = r.last_input_tokens.saturating_add(next_growth) >= limit
                || self.policy.cache_read_ratio.is_some_and(|ratio| {
                    crate::sessions::economic_period_for(clean_tokens, economic_growth, ratio)
                        .is_some_and(|n| r.calls >= n)
                });
            if incompatible || rotate {
                let reason = if incompatible {
                    "authority_or_history_changed"
                } else {
                    "rotation"
                };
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
        let tokens = out
            .physical_input_tokens
            .unwrap_or(out.output.usage.input_tokens);
        record.growth_tokens = if record.last_input_tokens > 0 {
            let growth = tokens.saturating_sub(record.last_input_tokens);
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
        record.last_input_tokens = tokens;
        if record.cold_input_tokens == 0 {
            record.cold_input_tokens = tokens;
        }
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
            physical_input_tokens = out
                .physical_input_tokens
                .unwrap_or(out.output.usage.input_tokens),
            "inference execution completed"
        );
        Ok(())
    }
}

fn shared_locks() -> &'static sessions::ConversationLocks {
    static LOCKS: std::sync::OnceLock<sessions::ConversationLocks> = std::sync::OnceLock::new();
    LOCKS.get_or_init(sessions::ConversationLocks::default)
}
struct CancelGuard {
    backend: Arc<dyn Backend>,
    store: Option<Storage>,
    record: Arc<Mutex<BackendConversation>>,
    armed: bool,
}
impl Drop for CancelGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let backend = self.backend.clone();
        let store = self.store.clone();
        let record = self.record.clone();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                let mut r = record.lock().await.clone();
                let lock = shared_locks().get(&r.authority.session_id, &r.key).await;
                let _guard = lock.lock().await;
                r.state = ConversationState::Stale;
                if let Some(s) = store
                    && s.backend_conversation(&r.key)
                        .await
                        .ok()
                        .flatten()
                        .is_some_and(|current| current.invocation_id == r.invocation_id)
                {
                    let _ = s.save_backend_conversation(r.clone()).await;
                }
                if let Some(h) = r.handle {
                    let _ = backend.close(&h).await;
                }
                tracing::warn!(
                    backend = backend.name(),
                    lane = %r.authority.lane,
                    "cancelled native inference discarded"
                );
            });
        }
    }
}

/// Business attempt cancellation invalidates all physical lanes touched by that attempt.
pub struct SessionReuseCleanupGuard {
    runtimes: Vec<Runtime>,
    attempt: String,
    armed: bool,
}
impl SessionReuseCleanupGuard {
    pub fn new(runtimes: Vec<Runtime>, attempt: String) -> Self {
        Self {
            runtimes,
            attempt,
            armed: true,
        }
    }
    /// Finish backend lifecycle notifications before disabling cancellation cleanup.
    /// Notification failures are logged; pending context rebuilds on the next call.
    /// Cancellation while awaiting notifications keeps the drop fallback armed.
    pub async fn finish(mut self, completion: AttemptCompletion<'_>) {
        for runtime in &self.runtimes {
            if let Err(error) = runtime.finish_attempt(&self.attempt, completion).await {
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
        let runtimes = std::mem::take(&mut self.runtimes);
        let attempt = std::mem::take(&mut self.attempt);
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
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
}

/// Hold reusable snapshot lanes behind one attempt boundary. Fresh-session backends do not
/// acquire this lease; individual physical conversations still have their own scope lock.
pub async fn lock_session_reuse(
    runtimes: &[&Runtime],
    session: &str,
) -> Option<tokio::sync::OwnedMutexGuard<()>> {
    if !runtimes
        .iter()
        .any(|r| r.backend.supports_sessions() && r.policy.reuse_snapshots)
    {
        return None;
    }
    Some(
        shared_locks()
            .get(session, "attempt-boundary")
            .await
            .lock_owned()
            .await,
    )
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

struct NoopSessionEvents;
impl SessionEvents for NoopSessionEvents {
    fn initialized<'a>(&'a self, _handle: &'a str) -> BackendFuture<'a, ()> {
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
        let events = NoopSessionEvents;
        let run = backend.generate(&request, &context, None, &events, &delivery);
        let mut result = if let Some(limit) = backend.execution_timeout() {
            tokio::time::timeout(limit, run).await.map_err(|_| {
                Error::RequestTimeout(format!(
                    "{} inference exceeded {}s",
                    backend.name(),
                    limit.as_secs()
                ))
            })?
        } else {
            run.await
        };
        if result.is_ok()
            && let Err(error) = backend.check_configuration()
        {
            backend.invalidate_configuration().await?;
            result = Err(error);
        }
        let out = result?;
        if let Some(handle) = &out.handle {
            backend.close(handle).await?;
        }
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
pub use error::{Error, Result};
