//! Subscription-backed Antigravity ACP inference (`agy acp`).
//!
//! Architecture:
//! - Shared per-schema-fingerprint persistent `agy acp` process pool (`AntigravityPool`),
//!   coordinated by a single-owner actor task (no mutexes) with explicit `max_acp_processes`
//!   LRU eviction and `idle_evict` sweeping.
//! - Each unique JSON Schema mounts a deterministic single-tool eager MCP plugin
//!   (`emit_result`, powered by `nekos-acp-helper mcp <schema.json>`) plus a `PostInvocation`
//!   single-call termination hook (`nekos-acp-helper post-invocation`).
//! - Different system instructions sharing a schema share the same pool process via
//!   per-session `_meta.antigravity.systemPrompt.append` passed on `session/new`, `session/fork`,
//!   and `session/resume`.
//! - Closed ephemeral forks and retired sessions are unloaded via ACP
//!   `session/close` and removed from disk asynchronously in deduplicated batches via
//!   `agy conversations clean --yes <id...>`.

use super::environment::PreparedEnvironment;
use crate::types::{ModelContent, ModelMetrics, ModelOutput, configuration_fingerprint};
use crate::{Error, Result};
use nekos_contracts::Usage;
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout},
    sync::{mpsc, oneshot},
};
use tokio_util::task::TaskTracker;

const BACKEND: &str = "antigravity";
const AGENT_NAME: &str = "nekos-acp";
const ACP_PROTOCOL_VERSION: &str = "acp-v2";
const HELPER_BINARY_NAME: &str = if cfg!(windows) {
    "nekos-acp-helper.exe"
} else {
    "nekos-acp-helper"
};

const DEFAULT_MAX_ACP_PROCESSES: usize = 8;
const DEFAULT_IDLE_EVICT: Duration = Duration::from_mins(30);
const DEFAULT_INIT_TIMEOUT: Duration = Duration::from_secs(20);
const DEFAULT_TURN_TIMEOUT: Duration = Duration::from_secs(90);
const CALL_TIMEOUT_OVERHEAD: Duration = Duration::from_mins(1);
const RPC_TIMEOUT: Duration = Duration::from_secs(30);
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(5);
const CLEANUP_BATCH_DELAY: Duration = Duration::from_millis(250);
const CLEANUP_BATCH_MAX: usize = 16;
const CLEANUP_CLI_MAX_ARGS: usize = 64;
const CLEANUP_CLI_TIMEOUT: Duration = Duration::from_secs(30);
const STDERR_GRACE: Duration = Duration::from_millis(250);

/// Explicit pool sizing and lifecycle settings owned by the `[llm_backends.antigravity]` config.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AntigravityPoolConfig {
    pub max_acp_processes: usize,
    pub idle_evict: Duration,
    pub init_timeout: Duration,
}

impl AntigravityPoolConfig {
    pub fn validate(self) -> Result<Self> {
        if self.max_acp_processes == 0 {
            return Err(Error::InvalidConfiguration(
                "Antigravity max_acp_processes must be at least 1".into(),
            ));
        }
        if self.idle_evict.is_zero() {
            return Err(Error::InvalidConfiguration(
                "Antigravity idle_evict must be at least 1 second".into(),
            ));
        }
        if self.init_timeout.is_zero() {
            return Err(Error::InvalidConfiguration(
                "Antigravity init_timeout must be at least 1 second".into(),
            ));
        }
        Ok(self)
    }
}

/// Shared infrastructure handle across all Antigravity model bindings using the same environment.
#[derive(Clone)]
pub struct AntigravityPool(Arc<PoolInner>);

struct PoolInner {
    binary: PreparedEnvironment,
    config: AntigravityPoolConfig,
    helper: Option<PathBuf>,
    next_id: AtomicU64,
    tasks: TaskTracker,
    connections: TaskTracker,
    shutdown: tokio_util::sync::CancellationToken,
    manager: OnceLock<mpsc::UnboundedSender<PoolCommand>>,
    disk_cleanup: OnceLock<mpsc::UnboundedSender<CleanupCommand>>,
}

struct RpcFrame {
    payload: Vec<u8>,
    reply: oneshot::Sender<Result<()>>,
}

struct RpcReply {
    value: Value,
    calls: Vec<ToolCallEvent>,
}

struct IncomingRequest {
    id: u64,
    prompt_session: Option<String>,
    reply: oneshot::Sender<RpcReply>,
    calls: Vec<ToolCallEvent>,
}

enum Registration {
    Register(IncomingRequest, oneshot::Sender<()>),
    Cancel(u64),
}

struct PendingRequest<'a> {
    commands: &'a mpsc::UnboundedSender<Registration>,
    id: u64,
}

impl Drop for PendingRequest<'_> {
    fn drop(&mut self) {
        let _ = self.commands.send(Registration::Cancel(self.id));
    }
}

#[derive(Clone, Debug)]
struct ToolCallEvent {
    session_id: String,
    name: String,
    payload: Value,
}

struct AcpProcess {
    cli_version: Option<String>,
    workspace: SchemaWorkspace,
    stdin: mpsc::Sender<RpcFrame>,
    registrations: mpsc::UnboundedSender<Registration>,
    stop: tokio_util::sync::CancellationToken,
    exit: Option<tokio::task::JoinHandle<()>>,
    executor: tokio::runtime::Handle,
    tasks: TaskTracker,
}

impl AcpProcess {
    fn is_closed(&self) -> bool {
        self.stop.is_cancelled() || self.registrations.is_closed() || self.stdin.is_closed()
    }
}

impl Drop for AcpProcess {
    fn drop(&mut self) {
        self.stop.cancel();
        if let Some(exit) = self.exit.take() {
            self.tasks.spawn_on(
                async move {
                    let _ = exit.await;
                },
                &self.executor,
            );
        }
    }
}

struct AcquireRequest {
    schema_fp: String,
    schema: Value,
    reply: oneshot::Sender<Result<PoolLease>>,
}

enum PoolCommand {
    Acquire(AcquireRequest),
    Started {
        schema_fp: String,
        generation: u64,
        result: Result<Arc<AcpProcess>>,
    },
    Release {
        schema_fp: String,
        generation: u64,
        broken: bool,
    },
    CheckNeedsResume {
        schema_fp: String,
        generation: u64,
        session_id: String,
        reply: oneshot::Sender<bool>,
    },
    MarkSessionOpen {
        schema_fp: String,
        generation: u64,
        session_id: String,
    },
    TakeSessionForClose {
        session_id: String,
        reply: oneshot::Sender<Option<Arc<AcpProcess>>>,
    },
    Reset(oneshot::Sender<()>),
    Shutdown(oneshot::Sender<()>),
}

enum SlotState {
    Starting {
        generation: u64,
        waiters: Vec<oneshot::Sender<Result<PoolLease>>>,
    },
    Ready {
        generation: u64,
        process: Arc<AcpProcess>,
        in_flight: usize,
        last_used: Instant,
        open_sessions: HashSet<String>,
    },
}

struct PoolLease {
    pool: Arc<PoolInner>,
    schema_fp: String,
    generation: u64,
    process: Arc<AcpProcess>,
    broken: bool,
    active: bool,
}

impl PoolLease {
    fn mark_broken(&mut self) {
        self.broken = true;
    }

    async fn needs_resume(&self, session_id: &str) -> bool {
        let Some(manager) = self.pool.manager.get() else {
            return true;
        };
        let (reply, rx) = oneshot::channel();
        if manager
            .send(PoolCommand::CheckNeedsResume {
                schema_fp: self.schema_fp.clone(),
                generation: self.generation,
                session_id: session_id.to_owned(),
                reply,
            })
            .is_err()
        {
            return true;
        }
        rx.await.unwrap_or(true)
    }

    fn mark_session_open(&self, session_id: &str) {
        if let Some(manager) = self.pool.manager.get() {
            let _ = manager.send(PoolCommand::MarkSessionOpen {
                schema_fp: self.schema_fp.clone(),
                generation: self.generation,
                session_id: session_id.to_owned(),
            });
        }
    }
}

impl Drop for PoolLease {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        if let Some(manager) = self.pool.manager.get() {
            let _ = manager.send(PoolCommand::Release {
                schema_fp: self.schema_fp.clone(),
                generation: self.generation,
                broken: self.broken,
            });
        }
    }
}

enum CleanupCommand {
    Enqueue(String),
    Drain(oneshot::Sender<()>),
    Shutdown(oneshot::Sender<()>),
}

struct PromptCancelGuard {
    pool: Arc<PoolInner>,
    process: Arc<AcpProcess>,
    session_id: Option<String>,
    executor: tokio::runtime::Handle,
}

impl PromptCancelGuard {
    fn disarm(&mut self) {
        self.session_id.take();
    }
}

impl Drop for PromptCancelGuard {
    fn drop(&mut self) {
        if let Some(session_id) = self.session_id.take() {
            let pool = self.pool.clone();
            let process = self.process.clone();
            self.pool.tasks.spawn_on(
                async move {
                    let _ = pool
                        .notify_on(
                            &process,
                            "session/cancel",
                            json!({ "sessionId": session_id }),
                        )
                        .await;
                },
                &self.executor,
            );
        }
    }
}

pub struct AntigravityTransport {
    pool: AntigravityPool,
    model: String,
    effort: String,
    context_limit: crate::ContextLimitPolicy,
    turn_timeout: Duration,
}

impl AntigravityTransport {
    pub fn new_pool(
        binary: PreparedEnvironment,
        config: AntigravityPoolConfig,
    ) -> Result<AntigravityPool> {
        Self::pool_with_helper(binary, config, Some(resolve_helper_bin(None)?))
    }

    fn pool_with_helper(
        binary: PreparedEnvironment,
        config: AntigravityPoolConfig,
        helper: Option<PathBuf>,
    ) -> Result<AntigravityPool> {
        let config = config.validate()?;
        Ok(AntigravityPool(Arc::new(PoolInner {
            binary,
            config,
            helper,
            next_id: AtomicU64::new(1),
            tasks: TaskTracker::new(),
            connections: TaskTracker::new(),
            shutdown: tokio_util::sync::CancellationToken::new(),
            manager: OnceLock::new(),
            disk_cleanup: OnceLock::new(),
        })))
    }

    pub fn with_shared_pool(
        pool: &AntigravityPool,
        model: String,
        effort: String,
        context_limit: crate::ContextLimitPolicy,
    ) -> Result<Self> {
        validate_model_and_effort(&model, &effort)?;
        Ok(Self {
            pool: pool.clone(),
            model,
            effort,
            context_limit,
            turn_timeout: DEFAULT_TURN_TIMEOUT,
        })
    }

    pub fn new(
        binary: PreparedEnvironment,
        model: String,
        effort: String,
        context_limit: crate::ContextLimitPolicy,
    ) -> Result<Self> {
        let pool = Self::pool_with_helper(
            binary,
            AntigravityPoolConfig {
                max_acp_processes: DEFAULT_MAX_ACP_PROCESSES,
                idle_evict: DEFAULT_IDLE_EVICT,
                init_timeout: DEFAULT_INIT_TIMEOUT,
            },
            None,
        )?;
        Self::with_shared_pool(&pool, model, effort, context_limit)
    }

    pub fn with_pool_config(self, config: AntigravityPoolConfig) -> Result<Self> {
        let pool = Self::pool_with_helper(
            self.pool.0.binary.clone(),
            config,
            self.pool.0.helper.clone(),
        )?;
        Ok(Self { pool, ..self })
    }

    pub fn with_helper_bin(self, helper: PathBuf) -> Result<Self> {
        let pool = Self::pool_with_helper(
            self.pool.0.binary.clone(),
            self.pool.0.config,
            Some(resolve_helper_bin(Some(helper))?),
        )?;
        Ok(Self { pool, ..self })
    }

    pub fn with_init_timeout(self, timeout: Duration) -> Result<Self> {
        let mut cfg = self.pool.0.config;
        cfg.init_timeout = timeout;
        self.with_pool_config(cfg)
    }

    pub fn with_turn_timeout(mut self, timeout: Duration) -> Result<Self> {
        if timeout.is_zero() {
            return Err(Error::InvalidConfiguration(
                "Antigravity turn timeout must be at least 1 second".into(),
            ));
        }
        self.turn_timeout = timeout;
        Ok(self)
    }

    fn check_options(&self, options: &crate::types::CallOptions) -> Result<()> {
        super::cli::validate_options(options, BACKEND)?;
        super::cli::validate_effort(
            options.reasoning_effort.as_deref().unwrap_or(&self.effort),
            BACKEND,
        )
    }

    fn call_timeout(&self) -> Duration {
        self.turn_timeout.saturating_add(CALL_TIMEOUT_OVERHEAD)
    }

    async fn ensure_version_probed(&self) -> super::version::CliVersionStatus {
        self.pool
            .0
            .binary
            .version
            .probe_or_refresh(&self.pool.0.binary)
            .await
    }

    async fn open_or_resume_session(
        &self,
        lease: &mut PoolLease,
        handle: Option<&str>,
        system_append: &str,
    ) -> Result<(String, bool)> {
        let meta = system_prompt_meta(system_append);
        if let Some(existing) = handle {
            if lease.needs_resume(existing).await {
                let res = self
                    .pool
                    .0
                    .request_on(
                        &lease.process,
                        "session/resume",
                        json!({
                            "sessionId": existing,
                            "cwd": lease.process.workspace.path,
                            "mcpServers": lease.process.workspace.mcp_servers,
                            "_meta": meta,
                        }),
                        RPC_TIMEOUT,
                        Some((&self.model, self.context_limit)),
                    )
                    .await;
                if let Err(err) = res {
                    if !matches!(err, Error::AntigravityConversationMissing(_))
                        && lease.process.is_closed()
                    {
                        lease.mark_broken();
                    }
                    return Err(err);
                }
                lease.mark_session_open(existing);
                self.set_session_model(lease, existing).await?;
            }
            Ok((existing.to_owned(), true))
        } else {
            let result = self
                .pool
                .0
                .request_on(
                    &lease.process,
                    "session/new",
                    json!({
                        "cwd": lease.process.workspace.path,
                        "mcpServers": lease.process.workspace.mcp_servers,
                        "_meta": meta,
                    }),
                    RPC_TIMEOUT,
                    Some((&self.model, self.context_limit)),
                )
                .await
                .inspect_err(|_| {
                    if lease.process.is_closed() {
                        lease.mark_broken();
                    }
                })?;
            let session_id = extract_session_id(&result, "session/new")?;
            lease.mark_session_open(&session_id);
            if let Err(err) = self.set_session_model(lease, &session_id).await {
                let _ = self.close_session(&session_id).await;
                return Err(err);
            }
            Ok((session_id, false))
        }
    }

    async fn set_session_model(&self, lease: &mut PoolLease, session_id: &str) -> Result<()> {
        self.pool
            .0
            .request_on(
                &lease.process,
                "session/set_model",
                json!({
                    "sessionId": session_id,
                    "modelId": self.model,
                }),
                RPC_TIMEOUT,
                Some((&self.model, self.context_limit)),
            )
            .await
            .inspect_err(|_| {
                if lease.process.is_closed() {
                    lease.mark_broken();
                }
            })?;
        Ok(())
    }

    async fn execute_prompt_structured(
        &self,
        lease: &mut PoolLease,
        session_id: &str,
        prompt_text: &str,
        schema: &Value,
        options: &crate::types::CallOptions,
    ) -> Result<(Value, Usage, Option<u64>)> {
        let effort = options.reasoning_effort.as_deref().unwrap_or(&self.effort);
        let selected = self
            .pool
            .0
            .request_on(
                &lease.process,
                "session/set_config_option",
                json!({
                    "sessionId": session_id,
                    "configId": "thought_level",
                    "value": effort,
                }),
                RPC_TIMEOUT,
                Some((&self.model, self.context_limit)),
            )
            .await?;
        if !selected["configOptions"].as_array().is_some_and(|options| {
            options
                .iter()
                .any(|option| option["id"] == "thought_level" && option["currentValue"] == effort)
        }) {
            return Err(Error::InvalidCallOptions(format!(
                "Antigravity did not confirm the requested reasoning effort {effort:?}"
            )));
        }
        let mut cancel_guard = PromptCancelGuard {
            pool: self.pool.0.clone(),
            process: lease.process.clone(),
            session_id: Some(session_id.to_owned()),
            executor: tokio::runtime::Handle::current(),
        };
        let rpc_result = self
            .pool
            .0
            .request_with_events(
                &lease.process,
                "session/prompt",
                json!({
                    "sessionId": session_id,
                    "prompt": [{ "type": "text", "text": prompt_text }],
                }),
                self.turn_timeout,
                Some((&self.model, self.context_limit)),
            )
            .await;
        if matches!(rpc_result, Err(Error::RequestTimeout(_))) {
            let cancel = self.pool.0.notify_on(
                &lease.process,
                "session/cancel",
                json!({ "sessionId": session_id }),
            );
            if let Err(error) = bounded("session/cancel", CLEANUP_TIMEOUT, cancel).await {
                tracing::warn!(%error, "failed to cancel timed-out Antigravity prompt");
            }
        }
        cancel_guard.disarm();
        let result = match rpc_result {
            Ok(result) => result,
            Err(err) => {
                if lease.process.is_closed() {
                    lease.mark_broken();
                }
                return Err(err);
            }
        };

        let expected = &lease.process.workspace.tool_name;
        if let Some(ToolCallEvent { name, .. }) =
            result.calls.iter().find(|call| call.name != *expected)
        {
            return Err(Error::InvalidModelOutput(format!(
                "Antigravity invoked unexpected tool {name:?}; only {expected:?} is permitted"
            )));
        }
        let mut calls = result.calls.into_iter();
        let call = calls.next().ok_or_else(|| {
            Error::InvalidModelOutput(format!(
                "Antigravity completed without calling required structured output tool {expected:?}"
            ))
        })?;
        if calls.next().is_some() {
            return Err(Error::InvalidModelOutput(format!(
                "Antigravity called {expected:?} multiple times in one turn; expected exactly 1"
            )));
        }
        let cleaned = strip_protocol_metadata(call.payload, schema);
        crate::backends::cli::validate_schema(&cleaned, schema, "Antigravity")?;

        let (usage, physical_input_tokens) = parse_acp_usage(&result.value);
        Ok((cleaned, usage, physical_input_tokens))
    }

    async fn close_session(&self, handle: &str) -> Result<()> {
        let process = self.pool.0.take_session_for_close(handle).await;
        if let Some(process) = process
            && !process.is_closed()
        {
            let _ = self
                .pool
                .0
                .request_on(
                    &process,
                    "session/close",
                    json!({ "sessionId": handle }),
                    CLEANUP_TIMEOUT,
                    None,
                )
                .await;
        }
        self.pool.0.enqueue_disk_cleanup(handle);
        Ok(())
    }
}

impl crate::IncrementalForkTransport for AntigravityTransport {
    fn supports_history_fork(&self) -> bool {
        true
    }

    fn closes_ephemeral_forks(&self) -> bool {
        true
    }

    fn sync_base_thread<'a>(
        &'a self,
        request: &'a crate::types::Invocation<crate::types::OptionsChecked>,
        handle: Option<&'a str>,
        delta_text: &'a str,
        events: &'a mut dyn crate::SessionEvents,
    ) -> crate::BackendFuture<'a, ModelOutput<Value, String>> {
        let req = request.request();
        Box::pin(async move {
            self.pool.0.binary.check_identity()?;
            self.check_options(&req.options)?;
            self.ensure_version_probed().await;
            let started = Instant::now();
            let mut lease = self.pool.0.acquire(&req.schema).await?;
            let (session_id, reused) = self
                .open_or_resume_session(&mut lease, handle, &req.instructions)
                .await?;
            if !reused {
                events.initialized(&session_id).await?;
            }
            let (value, usage, physical_input_tokens) = self
                .execute_prompt_structured(
                    &mut lease,
                    &session_id,
                    delta_text,
                    &req.schema,
                    &req.options,
                )
                .await?;
            let cli_version = lease.process.cli_version.clone();
            Ok(ModelOutput {
                value,
                usage,
                metrics: ModelMetrics {
                    duration_ms: super::elapsed_ms(started),
                    request_attempts: 1,
                    retry_wait_ms: 0,
                    cli_version,
                    instructions_bytes: Some(req.instructions.len() as u64),
                    session_reused: Some(reused),
                    cache_strategy: Some(crate::CacheStrategyKind::ExplicitCrossSession),
                    prefix_cache_key: None,
                    compacted: None,
                    physical_input_tokens,
                    context_window: Some(self.context_limit.context_window()),
                    context_warning: None,
                },
                input: Some(delta_text.to_owned()),
                context: session_id,
            })
        })
    }

    fn create_ephemeral_fork<'a>(
        &'a self,
        request: &'a crate::types::Invocation<crate::types::OptionsChecked>,
        base_handle: &'a str,
    ) -> crate::BackendFuture<'a, String> {
        let req = request.request();
        Box::pin(async move {
            self.pool.0.binary.check_identity()?;
            self.check_options(&req.options)?;
            let mut lease = self.pool.0.acquire(&req.schema).await?;
            let meta = system_prompt_meta(&req.instructions);
            let result = self
                .pool
                .0
                .request_on(
                    &lease.process,
                    "session/fork",
                    json!({
                        "sessionId": base_handle,
                        "cwd": lease.process.workspace.path,
                        "mcpServers": lease.process.workspace.mcp_servers,
                        "_meta": meta,
                    }),
                    RPC_TIMEOUT,
                    Some((&self.model, self.context_limit)),
                )
                .await
                .inspect_err(|err| {
                    if !matches!(err, Error::AntigravityConversationMissing(_))
                        && lease.process.is_closed()
                    {
                        lease.mark_broken();
                    }
                })?;
            let fork_id = extract_session_id(&result, "session/fork")?;
            lease.mark_session_open(&fork_id);
            if let Err(err) = self.set_session_model(&mut lease, &fork_id).await {
                let _ = self.close_session(&fork_id).await;
                return Err(err);
            }
            Ok(fork_id)
        })
    }

    fn generate_ephemeral_fork<'a>(
        &'a self,
        request: &'a crate::types::Invocation<crate::types::OptionsChecked>,
        fork_handle: &'a str,
        tail_input: &'a str,
    ) -> crate::BackendFuture<'a, crate::BackendResponse> {
        let req = request.request();
        Box::pin(async move {
            self.pool.0.binary.check_identity()?;
            self.check_options(&req.options)?;
            self.ensure_version_probed().await;
            let started = Instant::now();
            let mut lease = self.pool.0.acquire(&req.schema).await?;
            let (session_id, _) = self
                .open_or_resume_session(&mut lease, Some(fork_handle), &req.instructions)
                .await?;
            let (value, usage, physical_input_tokens) = self
                .execute_prompt_structured(
                    &mut lease,
                    &session_id,
                    tail_input,
                    &req.schema,
                    &req.options,
                )
                .await?;
            let response = ModelContent::model_text(serde_json::to_string(&value)?);
            let cli_version = lease.process.cli_version.clone();
            Ok(crate::BackendResponse {
                physical_input_tokens,
                output: ModelOutput {
                    value,
                    usage,
                    metrics: ModelMetrics {
                        duration_ms: super::elapsed_ms(started),
                        request_attempts: 1,
                        retry_wait_ms: 0,
                        cli_version,
                        instructions_bytes: Some(req.instructions.len() as u64),
                        session_reused: Some(true),
                        cache_strategy: Some(crate::CacheStrategyKind::ExplicitCrossSession),
                        prefix_cache_key: None,
                        compacted: None,
                        physical_input_tokens,
                        context_window: Some(self.context_limit.context_window()),
                        context_warning: None,
                    },
                    input: None,
                    context: (),
                },
                response: Some(response),
                handle: None,
            })
        })
    }

    fn generate_linear<'a>(
        &'a self,
        request: &'a crate::types::Invocation<crate::types::OptionsChecked>,
        context: &'a crate::LogicalContext,
        handle: Option<&'a str>,
        delta_entries: &'a [crate::HistoryEntry],
        events: &'a mut dyn crate::SessionEvents,
    ) -> crate::BackendFuture<'a, crate::BackendResponse> {
        let req = request.request();
        Box::pin(async move {
            self.pool.0.binary.check_identity()?;
            self.check_options(&req.options)?;
            self.ensure_version_probed().await;
            let started = Instant::now();
            let session_reused = handle.is_some();
            let system_append = if context.kind.is_history() {
                req.instructions.clone()
            } else {
                let mut append = format!(
                    "{}\n\n{}",
                    req.instructions,
                    crate::backends::cli::SNAPSHOT_INCREMENTAL_PROTOCOL
                );
                if let Some(fixed_block) = context.fixed_system_reference_block()? {
                    append.push_str(&fixed_block);
                }
                append
            };
            let wire_input = if context.kind.is_history() {
                let messages = context.messages_for_entries(delta_entries);
                if messages.is_empty() {
                    context.input.text().into_owned()
                } else {
                    let rendered = messages
                        .iter()
                        .map(|m| {
                            let body = m
                                .parts
                                .iter()
                                .filter_map(|p| p.get("text").and_then(Value::as_str))
                                .collect::<Vec<_>>()
                                .join("\n");
                            format!("### [role: {}]\n{body}", m.role)
                        })
                        .collect::<Vec<_>>()
                        .join("\n\n");
                    format!("{rendered}\n\n{}", context.input.text())
                }
            } else {
                let delta_text = crate::backends::cli::render_entries_for_wire(delta_entries)?;
                let tail = context.snapshot_incremental_tail(session_reused, delta_text.is_some());
                match delta_text {
                    Some(mut delta) => {
                        delta.push_str("\n\n");
                        delta.push_str(&tail);
                        delta
                    }
                    None => tail,
                }
            };

            let mut lease = self.pool.0.acquire(&req.schema).await?;
            let (session_id, reused) = self
                .open_or_resume_session(&mut lease, handle, &system_append)
                .await?;
            if !reused {
                events.initialized(&session_id).await?;
            }
            let (value, usage, physical_input_tokens) = self
                .execute_prompt_structured(
                    &mut lease,
                    &session_id,
                    &wire_input,
                    &req.schema,
                    &req.options,
                )
                .await?;
            let response = ModelContent::model_text(serde_json::to_string(&value)?);
            let cli_version = lease.process.cli_version.clone();
            Ok(crate::BackendResponse {
                physical_input_tokens,
                output: ModelOutput {
                    value,
                    usage,
                    metrics: ModelMetrics {
                        duration_ms: super::elapsed_ms(started),
                        request_attempts: 1,
                        retry_wait_ms: 0,
                        cli_version,
                        instructions_bytes: Some(system_append.len() as u64),
                        session_reused: Some(reused),
                        cache_strategy: Some(crate::CacheStrategyKind::ExplicitCrossSession),
                        prefix_cache_key: None,
                        compacted: None,
                        physical_input_tokens,
                        context_window: Some(self.context_limit.context_window()),
                        context_warning: None,
                    },
                    input: None,
                    context: (),
                },
                response: Some(response),
                handle: Some(session_id),
            })
        })
    }
}

impl crate::Backend for AntigravityTransport {
    fn cache_strategy(&self) -> crate::CacheStrategy<'_> {
        crate::CacheStrategy::ExplicitCrossSession(self)
    }
    fn cache_idle_ttl(&self) -> Option<Duration> {
        crate::backend_cache_idle_ttl(self.name())
    }
    fn missing_session(&self, error: &Error) -> bool {
        matches!(error, Error::AntigravityConversationMissing(_))
    }
    fn execution_timeout(&self) -> Option<Duration> {
        Some(self.call_timeout())
    }
    fn name(&self) -> &'static str {
        BACKEND
    }
    fn model(&self) -> &str {
        &self.model
    }
    fn invalidate_configuration(&self) -> crate::BackendFuture<'_, ()> {
        Box::pin(async move {
            self.pool.0.reset().await;
            Ok(())
        })
    }
    fn wait_for_cleanup(&self) -> crate::BackendFuture<'_, ()> {
        Box::pin(async move {
            self.pool.0.drain_disk_cleanup().await;
            Ok(())
        })
    }
    fn shutdown(&self) -> crate::BackendFuture<'_, ()> {
        Box::pin(async move {
            let pool = &self.pool.0;
            pool.shutdown.cancel();
            let (reply, done) = oneshot::channel();
            if pool
                .manager_sender()
                .send(PoolCommand::Shutdown(reply))
                .is_ok()
            {
                let _ = done.await;
            }
            pool.connections.close();
            pool.connections.wait().await;
            self.pool.0.shutdown_disk_cleanup().await;
            self.pool.0.tasks.close();
            self.pool.0.tasks.wait().await;
            Ok(())
        })
    }
    fn check_configuration(&self) -> Result<()> {
        self.pool.0.binary.check_identity()
    }
    fn check_cli_version(&self) -> crate::BackendFuture<'_, ()> {
        Box::pin(async move {
            let _ = self.ensure_version_probed().await;
            Ok(())
        })
    }
    fn configuration_summary(&self) -> Option<String> {
        Some(format!(
            "{}；{}；ACP 进程池上限 {} / 空闲回收 {}s；启动超时 {}s / 生成超时 {}s",
            self.pool.0.binary.summary(),
            super::version::configuration_version_summary(
                self.pool.0.binary.version.cached_status().as_ref()
            ),
            self.pool.0.config.max_acp_processes,
            self.pool.0.config.idle_evict.as_secs(),
            self.pool.0.config.init_timeout.as_secs(),
            self.turn_timeout.as_secs()
        ))
    }
    fn identity(&self) -> String {
        configuration_fingerprint(&json!({
            "protocol": ACP_PROTOCOL_VERSION,
            "binary": self.pool.0.binary.identity(),
            "cwd": self.pool.0.binary.work_dir(),
            "model": self.model,
            "effort": self.effort,
        }))
    }
    fn policy(&self) -> crate::SessionPolicy {
        crate::SessionPolicy::new(self.context_limit)
    }
    fn close<'a>(&'a self, handle: &'a str) -> crate::BackendFuture<'a, ()> {
        Box::pin(self.close_session(handle))
    }
}

impl PoolInner {
    fn manager_sender(self: &Arc<Self>) -> &mpsc::UnboundedSender<PoolCommand> {
        self.manager.get_or_init(|| {
            let (tx, rx) = mpsc::unbounded_channel();
            let weak = Arc::downgrade(self);
            tokio::spawn(run_pool_actor(weak, rx));
            tx
        })
    }

    async fn acquire(self: &Arc<Self>, schema: &Value) -> Result<PoolLease> {
        let schema_fp = configuration_fingerprint(schema);
        let (reply, rx) = oneshot::channel();
        self.manager_sender()
            .send(PoolCommand::Acquire(AcquireRequest {
                schema_fp,
                schema: schema.clone(),
                reply,
            }))
            .map_err(|_| Error::AppServer("Antigravity ACP pool manager stopped".into()))?;
        rx.await
            .map_err(|_| Error::AppServer("Antigravity ACP pool manager stopped".into()))?
    }

    async fn take_session_for_close(&self, session_id: &str) -> Option<Arc<AcpProcess>> {
        let manager = self.manager.get()?;
        let (reply, rx) = oneshot::channel();
        if manager
            .send(PoolCommand::TakeSessionForClose {
                session_id: session_id.to_owned(),
                reply,
            })
            .is_err()
        {
            return None;
        }
        rx.await.ok().flatten()
    }

    async fn reset(&self) {
        if let Some(manager) = self.manager.get() {
            let (reply, done) = oneshot::channel();
            if manager.send(PoolCommand::Reset(reply)).is_ok() {
                let _ = done.await;
            }
        }
    }

    fn cleanup_sender(self: &Arc<Self>) -> &mpsc::UnboundedSender<CleanupCommand> {
        self.disk_cleanup.get_or_init(|| {
            let (tx, rx) = mpsc::unbounded_channel();
            let binary = self.binary.clone();
            self.tasks.spawn(run_cleanup_actor(binary, rx));
            tx
        })
    }

    fn enqueue_disk_cleanup(self: &Arc<Self>, session_id: &str) {
        if session_id.trim().is_empty() {
            return;
        }
        let _ = self
            .cleanup_sender()
            .send(CleanupCommand::Enqueue(session_id.to_owned()));
    }

    async fn drain_disk_cleanup(&self) {
        if let Some(tx) = self.disk_cleanup.get() {
            let (reply, done) = oneshot::channel();
            if tx.send(CleanupCommand::Drain(reply)).is_ok() {
                let _ = done.await;
            }
        }
    }

    async fn shutdown_disk_cleanup(&self) {
        if let Some(tx) = self.disk_cleanup.get() {
            let (reply, done) = oneshot::channel();
            if tx.send(CleanupCommand::Shutdown(reply)).is_ok() {
                let _ = done.await;
            }
        }
    }

    async fn connect(self: &Arc<Self>, schema_fp: &str, schema: &Value) -> Result<Arc<AcpProcess>> {
        let environment = self.binary.clone();
        let short_fp = schema_fp[..16.min(schema_fp.len())].to_owned();
        let schema = schema.clone();
        let helper = resolve_helper_bin(self.helper.clone())?;
        let workspace = self
            .connections
            .spawn_blocking(move || {
                prepare_schema_workspace(&environment, &short_fp, &schema, &helper)
            })
            .await??;

        let (mut child, cli_version) = self
            .binary
            .spawn_versioned(|command| {
                command
                    .current_dir(&workspace.path)
                    .arg("acp")
                    .arg("--stdio")
                    .arg("--agent")
                    .arg(AGENT_NAME)
                    .arg("--include-default-customizations=false")
                    .arg("--dangerously-skip-permissions")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                Ok(())
            })
            .await?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| Error::AppServer("Antigravity ACP missing stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error::AppServer("Antigravity ACP missing stdout".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| Error::AppServer("Antigravity ACP missing stderr".into()))?;
        let mut diagnostics = crate::backends::cli::StderrDiagnostics::spawn(stderr, BACKEND);

        let stdin = frame_writer(stdin);
        let server_reply_stdin = stdin.clone();
        let response_tasks = self.tasks.clone();
        let (registrations, commands) = mpsc::unbounded_channel();
        let stop = tokio_util::sync::CancellationToken::new();
        let reader_stop = stop.clone();
        let (diag_tx, diag_rx) = oneshot::channel::<crate::backends::cli::StderrDiagnostics>();
        let reader = tokio::spawn(async move {
            route_replies(
                stdout,
                commands,
                server_reply_stdin,
                response_tasks,
                reader_stop,
            )
            .await;
            if let Err(error) = child.terminate_tree().await {
                tracing::warn!(%error, "Antigravity ACP process reap failed");
            }
            drop(diag_rx);
        });

        let process = Arc::new(AcpProcess {
            cli_version,
            workspace,
            stdin,
            registrations,
            stop,
            exit: Some(reader),
            executor: tokio::runtime::Handle::current(),
            tasks: self.tasks.clone(),
        });

        let init_result = self
            .request_on(
                &process,
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "clientCapabilities": {},
                }),
                self.config.init_timeout,
                None,
            )
            .await;
        let init = match init_result {
            Ok(init) => init,
            Err(err) => {
                let tail = diagnostics.collect_tail(STDERR_GRACE).await;
                return Err(attach_stderr_tail(err, &tail));
            }
        };
        check_acp_capabilities(&init)?;

        // Hand ownership of stderr draining to the process reader task for its full lifetime.
        let _ = diag_tx.send(diagnostics);

        Ok(process)
    }

    async fn request_on(
        &self,
        process: &AcpProcess,
        method: &str,
        params: Value,
        limit: Duration,
        policy: Option<(&str, crate::ContextLimitPolicy)>,
    ) -> Result<Value> {
        self.request_with_events(process, method, params, limit, policy)
            .await
            .map(|r| r.value)
    }

    async fn request_with_events(
        &self,
        process: &AcpProcess,
        method: &str,
        params: Value,
        limit: Duration,
        policy: Option<(&str, crate::ContextLimitPolicy)>,
    ) -> Result<RpcReply> {
        bounded(method, limit, async {
            tracing::debug!(rpc_method = method, "Antigravity ACP RPC started");
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            let (reply, receiver) = oneshot::channel();
            let (ack, registered) = oneshot::channel();
            let session_id = params.get("sessionId").and_then(Value::as_str);
            let incoming = IncomingRequest {
                id,
                prompt_session: session_id
                    .filter(|_| method == "session/prompt")
                    .map(str::to_owned),
                reply,
                calls: Vec::new(),
            };
            process
                .registrations
                .send(Registration::Register(incoming, ack))
                .map_err(|_| Error::AppServer("Antigravity ACP stdout closed".into()))?;
            let _registration = PendingRequest {
                commands: &process.registrations,
                id,
            };
            registered
                .await
                .map_err(|_| Error::AppServer("Antigravity ACP stdout closed".into()))?;
            write_json(
                &process.stdin,
                &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
            )
            .await?;
            let mut response = receiver
                .await
                .map_err(|_| Error::AppServer("Antigravity ACP stdout closed".into()))?;
            if let Some(error) = response.value.get("error") {
                if let Some((model, policy)) = policy {
                    let detail = error.get("message").and_then(Value::as_str).unwrap_or("");
                    let code = error
                        .get("data")
                        .and_then(|d| d.get("code"))
                        .and_then(Value::as_str);
                    if crate::error::is_provider_context_limit_message(code, detail) {
                        return Err(Error::ContextLimit(Box::new(
                            crate::ContextLimitError::provider_reported(
                                BACKEND,
                                model,
                                Some(policy),
                                detail,
                            ),
                        )));
                    }
                }
                return Err(classify_acp_error(method, session_id, error));
            }
            tracing::debug!(rpc_method = method, "Antigravity ACP RPC completed");
            response.value = response
                .value
                .get_mut("result")
                .map_or(Value::Null, Value::take);
            Ok(response)
        })
        .await
    }

    async fn notify_on(&self, process: &AcpProcess, method: &str, params: Value) -> Result<()> {
        write_json(
            &process.stdin,
            &json!({"jsonrpc": "2.0", "method": method, "params": params}),
        )
        .await
    }
}

async fn run_pool_actor(
    owner: std::sync::Weak<PoolInner>,
    mut rx: mpsc::UnboundedReceiver<PoolCommand>,
) {
    let mut slots: HashMap<String, SlotState> = HashMap::new();
    let mut pending: VecDeque<AcquireRequest> = VecDeque::new();
    let mut next_gen: u64 = 1;

    loop {
        let next_evict = next_idle_deadline(&slots, owner.upgrade().map(|o| o.config.idle_evict));
        let command = match next_evict {
            Some(deadline) => {
                tokio::select! {
                    biased;
                    cmd = rx.recv() => cmd,
                    () = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {
                        if let Some(pool) = owner.upgrade() {
                            evict_expired_idle(&mut slots, pool.config.idle_evict);
                            drain_pending(&pool, &mut slots, &mut pending, &mut next_gen);
                        }
                        continue;
                    }
                }
            }
            None => rx.recv().await,
        };
        let Some(command) = command else {
            break;
        };
        match command {
            PoolCommand::Acquire(req) => {
                let Some(pool) = owner.upgrade() else {
                    let _ = req
                        .reply
                        .send(Err(Error::AppServer("Antigravity ACP pool dropped".into())));
                    continue;
                };
                handle_acquire(&pool, &mut slots, &mut pending, &mut next_gen, req);
            }
            PoolCommand::Started {
                schema_fp,
                generation,
                result,
            } => {
                if let Some(SlotState::Starting {
                    generation: current_gen,
                    ..
                }) = slots.get(&schema_fp)
                    && *current_gen == generation
                {
                    let Some(SlotState::Starting { waiters, .. }) = slots.remove(&schema_fp) else {
                        unreachable!();
                    };
                    match result {
                        Ok(process) => {
                            let Some(pool) = owner.upgrade() else {
                                for waiter in waiters {
                                    let _ = waiter.send(Err(Error::AppServer(
                                        "Antigravity ACP pool dropped".into(),
                                    )));
                                }
                                continue;
                            };
                            let mut in_flight = 0usize;
                            for waiter in waiters {
                                if try_deliver_lease(
                                    &pool, &schema_fp, generation, &process, waiter,
                                ) {
                                    in_flight += 1;
                                }
                            }
                            slots.insert(
                                schema_fp,
                                SlotState::Ready {
                                    generation,
                                    process,
                                    in_flight,
                                    last_used: Instant::now(),
                                    open_sessions: HashSet::new(),
                                },
                            );
                            drain_pending(&pool, &mut slots, &mut pending, &mut next_gen);
                        }
                        Err(err) => {
                            let msg = err.to_string();
                            let mut first = Some(err);
                            for waiter in waiters {
                                let err = first
                                    .take()
                                    .unwrap_or_else(|| Error::AppServer(msg.clone()));
                                let _ = waiter.send(Err(err));
                            }
                            if let Some(pool) = owner.upgrade() {
                                drain_pending(&pool, &mut slots, &mut pending, &mut next_gen);
                            }
                        }
                    }
                }
            }
            PoolCommand::Release {
                schema_fp,
                generation,
                broken,
            } => {
                let mut remove = false;
                if let Some(SlotState::Ready {
                    generation: current_gen,
                    process,
                    in_flight,
                    last_used,
                    ..
                }) = slots.get_mut(&schema_fp)
                    && *current_gen == generation
                {
                    *in_flight = in_flight.saturating_sub(1);
                    *last_used = Instant::now();
                    if broken || process.is_closed() {
                        remove = true;
                    }
                }
                if remove {
                    slots.remove(&schema_fp);
                }
                if let Some(pool) = owner.upgrade() {
                    drain_pending(&pool, &mut slots, &mut pending, &mut next_gen);
                }
            }
            PoolCommand::CheckNeedsResume {
                schema_fp,
                generation,
                session_id,
                reply,
            } => {
                let needs = match slots.get(&schema_fp) {
                    Some(SlotState::Ready {
                        generation: current_gen,
                        open_sessions,
                        ..
                    }) if *current_gen == generation => !open_sessions.contains(&session_id),
                    _ => true,
                };
                let _ = reply.send(needs);
            }
            PoolCommand::MarkSessionOpen {
                schema_fp,
                generation,
                session_id,
            } => {
                if let Some(SlotState::Ready {
                    generation: current_gen,
                    open_sessions,
                    ..
                }) = slots.get_mut(&schema_fp)
                    && *current_gen == generation
                {
                    open_sessions.insert(session_id);
                }
            }
            PoolCommand::TakeSessionForClose { session_id, reply } => {
                let mut found = None;
                for state in slots.values_mut() {
                    if let SlotState::Ready {
                        process,
                        open_sessions,
                        ..
                    } = state
                        && open_sessions.remove(&session_id)
                    {
                        found = Some(process.clone());
                        break;
                    }
                }
                let _ = reply.send(found);
            }
            PoolCommand::Shutdown(reply) => {
                rx.close();
                slots.clear();
                drop(pending);
                drop(rx);
                let _ = reply.send(());
                return;
            }
            PoolCommand::Reset(reply) => {
                slots.clear();
                while let Some(req) = pending.pop_front() {
                    let _ = req
                        .reply
                        .send(Err(Error::Incomplete("Antigravity ACP pool reset".into())));
                }
                let _ = reply.send(());
            }
        }
    }
}

fn try_deliver_lease(
    pool: &Arc<PoolInner>,
    schema_fp: &str,
    generation: u64,
    process: &Arc<AcpProcess>,
    reply: oneshot::Sender<Result<PoolLease>>,
) -> bool {
    if reply.is_closed() {
        return false;
    }
    let lease = PoolLease {
        pool: pool.clone(),
        schema_fp: schema_fp.to_owned(),
        generation,
        process: process.clone(),
        broken: false,
        active: true,
    };
    match reply.send(Ok(lease)) {
        Ok(()) => true,
        Err(Ok(mut lease)) => {
            lease.active = false;
            false
        }
        Err(Err(_)) => false,
    }
}

fn handle_acquire(
    pool: &Arc<PoolInner>,
    slots: &mut HashMap<String, SlotState>,
    pending: &mut VecDeque<AcquireRequest>,
    next_gen: &mut u64,
    req: AcquireRequest,
) {
    if req.reply.is_closed() {
        return;
    }
    if let Some(state) = slots.get_mut(&req.schema_fp) {
        match state {
            SlotState::Ready {
                generation,
                process,
                in_flight,
                last_used,
                ..
            } if !process.is_closed() => {
                if try_deliver_lease(pool, &req.schema_fp, *generation, process, req.reply) {
                    *in_flight += 1;
                    *last_used = Instant::now();
                }
                return;
            }
            SlotState::Starting { waiters, .. } => {
                waiters.push(req.reply);
                return;
            }
            SlotState::Ready { .. } => {
                // Dead process; replace it below.
                slots.remove(&req.schema_fp);
            }
        }
    }

    if slots.len() >= pool.config.max_acp_processes && !evict_one_lru_idle(slots) {
        pending.push_back(req);
        return;
    }

    let Some(tx) = pool.manager.get().cloned() else {
        let _ = req.reply.send(Err(Error::AppServer(
            "Antigravity ACP pool manager unavailable".into(),
        )));
        return;
    };

    let generation = *next_gen;
    *next_gen = next_gen.saturating_add(1);
    let schema_fp = req.schema_fp.clone();
    let schema = req.schema;

    slots.insert(
        schema_fp.clone(),
        SlotState::Starting {
            generation,
            waiters: vec![req.reply],
        },
    );
    let pool_clone = pool.clone();
    pool.connections.spawn(async move {
        let result = tokio::select! {
            biased;
            () = pool_clone.shutdown.cancelled() => Err(Error::Incomplete("Antigravity ACP pool shut down".into())),
            result = pool_clone.connect(&schema_fp, &schema) => result,
        };
        let _ = tx.send(PoolCommand::Started {
            schema_fp,
            generation,
            result,
        });
    });
}

fn drain_pending(
    pool: &Arc<PoolInner>,
    slots: &mut HashMap<String, SlotState>,
    pending: &mut VecDeque<AcquireRequest>,
    next_gen: &mut u64,
) {
    let mut deferred = VecDeque::new();
    while let Some(req) = pending.pop_front() {
        if req.reply.is_closed() {
            continue;
        }
        let existing_live = match slots.get(&req.schema_fp) {
            Some(SlotState::Starting { .. }) => true,
            Some(SlotState::Ready { process, .. }) => !process.is_closed(),
            None => false,
        };
        if existing_live || slots.len() < pool.config.max_acp_processes || evict_one_lru_idle(slots)
        {
            handle_acquire(pool, slots, &mut deferred, next_gen, req);
        } else {
            deferred.push_back(req);
        }
    }
    *pending = deferred;
}

fn evict_one_lru_idle(slots: &mut HashMap<String, SlotState>) -> bool {
    let victim = slots
        .iter()
        .filter_map(|(k, state)| match state {
            SlotState::Ready {
                process,
                in_flight: 0,
                last_used,
                ..
            } => Some((k.clone(), !process.is_closed(), *last_used)),
            _ => None,
        })
        .min_by_key(|(_, alive, last_used)| (*alive, *last_used))
        .map(|(k, _, _)| k);
    if let Some(key) = victim {
        tracing::debug!(schema_fp = %key, "evicting LRU idle Antigravity ACP process");
        slots.remove(&key);
        true
    } else {
        false
    }
}

fn next_idle_deadline(
    slots: &HashMap<String, SlotState>,
    idle_evict: Option<Duration>,
) -> Option<Instant> {
    let idle_evict = idle_evict?;
    slots
        .values()
        .filter_map(|state| match state {
            SlotState::Ready {
                in_flight: 0,
                last_used,
                ..
            } => Some(*last_used + idle_evict),
            _ => None,
        })
        .min()
}

fn evict_expired_idle(slots: &mut HashMap<String, SlotState>, idle_evict: Duration) {
    let now = Instant::now();
    slots.retain(|key, state| {
        if let SlotState::Ready {
            in_flight: 0,
            last_used,
            ..
        } = state
            && now.duration_since(*last_used) >= idle_evict
        {
            tracing::debug!(schema_fp = %key, "evicting idle Antigravity ACP process");
            return false;
        }
        true
    });
}

async fn run_cleanup_actor(
    binary: PreparedEnvironment,
    mut rx: mpsc::UnboundedReceiver<CleanupCommand>,
) {
    let mut queued: BTreeSet<String> = BTreeSet::new();
    let mut flush_deadline: Option<tokio::time::Instant> = None;

    loop {
        let command = match flush_deadline {
            Some(deadline) => {
                tokio::select! {
                    biased;
                    cmd = rx.recv() => cmd,
                    () = tokio::time::sleep_until(deadline) => {
                        flush_cleanup_batch(&binary, &mut queued).await;
                        flush_deadline = None;
                        continue;
                    }
                }
            }
            None => rx.recv().await,
        };
        let Some(command) = command else {
            flush_cleanup_batch(&binary, &mut queued).await;
            break;
        };
        match command {
            CleanupCommand::Enqueue(id) => {
                queued.insert(id);
                if queued.len() >= CLEANUP_BATCH_MAX {
                    flush_cleanup_batch(&binary, &mut queued).await;
                    flush_deadline = None;
                } else if flush_deadline.is_none() {
                    flush_deadline = Some(tokio::time::Instant::now() + CLEANUP_BATCH_DELAY);
                }
            }
            CleanupCommand::Drain(reply) => {
                flush_cleanup_batch(&binary, &mut queued).await;
                flush_deadline = None;
                let _ = reply.send(());
            }
            CleanupCommand::Shutdown(reply) => {
                flush_cleanup_batch(&binary, &mut queued).await;
                let _ = reply.send(());
                break;
            }
        }
    }
}

async fn flush_cleanup_batch(binary: &PreparedEnvironment, queued: &mut BTreeSet<String>) {
    if queued.is_empty() {
        return;
    }
    let ids: Vec<String> = std::mem::take(queued).into_iter().collect();
    for chunk in ids.chunks(CLEANUP_CLI_MAX_ARGS) {
        let chunk_owned: Vec<String> = chunk.to_vec();
        let spawn_result = binary.spawn(|command| {
            command
                .arg("conversations")
                .arg("clean")
                .arg("--yes")
                .args(&chunk_owned)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            Ok(())
        });
        let mut child = match spawn_result {
            Ok(child) => child,
            Err(error) => {
                tracing::warn!(%error, count = chunk.len(), "Antigravity conversation cleanup spawn failed");
                continue;
            }
        };
        let mut stderr_diag = child
            .stderr
            .take()
            .map(|stderr| crate::backends::cli::StderrDiagnostics::spawn(stderr, BACKEND));
        let wait_result = tokio::time::timeout(CLEANUP_CLI_TIMEOUT, child.wait()).await;
        match wait_result {
            Ok(Ok(status)) if status.success() => {
                tracing::debug!(
                    count = chunk.len(),
                    "cleaned retired Antigravity conversations"
                );
            }
            Ok(Ok(status)) => {
                let tail = match stderr_diag.as_mut() {
                    Some(diag) => diag.collect_tail(STDERR_GRACE).await,
                    None => String::new(),
                };
                tracing::warn!(%status, count = chunk.len(), stderr = %tail, "Antigravity conversation cleanup exited non-zero");
            }
            Ok(Err(error)) => {
                tracing::warn!(%error, count = chunk.len(), "Antigravity conversation cleanup wait failed");
            }
            Err(_) => {
                tracing::warn!(
                    count = chunk.len(),
                    "Antigravity conversation cleanup timed out"
                );
                let _ = child.terminate_tree().await;
            }
        }
    }
}

struct SchemaWorkspace {
    path: PathBuf,
    tool_name: String,
    mcp_servers: Value,
}

fn prepare_schema_workspace(
    environment: &PreparedEnvironment,
    short_fp: &str,
    schema: &Value,
    helper_bin: &Path,
) -> std::io::Result<SchemaWorkspace> {
    let workspace = environment.work_dir().join(format!("acp-{short_fp}"));
    let agents_dir = workspace.join(".agents").join("agents");
    let plugin_name = format!("p_{short_fp}");
    let plugin_dir = workspace.join(&plugin_name);

    let schema_path = plugin_dir.join("schema.json");
    let schema_json = serde_json::to_vec(schema)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    environment.write_managed_file(&schema_path, &schema_json)?;

    let plugin_manifest = serde_json::to_vec(&json!({
        "name": plugin_name,
        "version": "0.1.0",
        "description": "NEKOS structured output schema plugin",
    }))
    .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    environment.write_managed_file(&plugin_dir.join("plugin.json"), &plugin_manifest)?;

    let helper_str = helper_bin
        .to_str()
        .ok_or_else(|| std::io::Error::other("MCP helper path must be UTF-8"))?;
    let args = [
        "mcp",
        schema_path
            .to_str()
            .ok_or_else(|| std::io::Error::other("MCP schema path must be UTF-8"))?,
    ];
    let mcp_config = serde_json::to_vec_pretty(&json!({
        "mcpServers": {
            "out": {
                "command": helper_str,
                "args": args,
                "tools": {
                    "emit_result": { "eager": true }
                }
            }
        }
    }))
    .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    environment.write_managed_file(&plugin_dir.join("mcp_config.json"), &mcp_config)?;

    let hook_cmd = format_post_invocation_command(helper_bin);
    let hooks_json = serde_json::to_vec_pretty(&json!({
        "nekos-single-call": {
            "PostInvocation": [
                {
                    "type": "command",
                    "command": hook_cmd,
                    "timeout": 10
                }
            ]
        }
    }))
    .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    environment.write_managed_file(&workspace.join(".agents").join("hooks.json"), &hooks_json)?;

    let quoted_plugin_dir = serde_json::to_string(&plugin_dir.to_string_lossy().into_owned())
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let tool_name = format!("mcp_{plugin_name}_out_emit_result");
    let agent_md = format!(
        "---\n\
name: {AGENT_NAME}\n\
description: NEKOS structured inference agent\n\
mainAgent: true\n\
subagent: false\n\
inheritMcp: false\n\
excludeDefaultComponents: true\n\
skills: []\n\
plugins:\n\
  - {quoted_plugin_dir}\n\
commandExecutionPolicy: \"off\"\n\
---\n\
## Antigravity output protocol\n\
Return the requested schema fields by calling `{tool_name}` once with a JSON object matching its declared input schema. \
Do not call any other tool or return the business payload only as plain text. \
Any instruction to avoid tools refers to workspace or external tools; `{tool_name}` is the required structured response channel and the sole exception.\n"
    );
    environment.write_managed_file(
        &agents_dir.join(format!("{AGENT_NAME}.md")),
        agent_md.as_bytes(),
    )?;

    Ok(SchemaWorkspace {
        path: workspace,
        tool_name,
        mcp_servers: json!([{
            "name": format!("{plugin_name}_out"), "command": helper_str, "args": args, "env": [],
        }]),
    })
}

fn format_post_invocation_command(helper_bin: &Path) -> String {
    let raw = helper_bin.to_string_lossy();
    #[cfg(windows)]
    {
        format!("\"{raw}\" post-invocation")
    }
    #[cfg(not(windows))]
    {
        format!("'{}' post-invocation", raw.replace('\'', "'\\''"))
    }
}

fn resolve_helper_bin(override_path: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(path) = override_path {
        if path.is_file() {
            return Ok(path);
        }
        return Err(Error::InvalidConfiguration(format!(
            "configured Antigravity ACP helper binary does not exist: {}",
            path.display()
        )));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        if exe.file_stem().is_some_and(|name| name == "nekos") {
            return Ok(exe);
        }
        let sibling = dir.join(HELPER_BINARY_NAME);
        if sibling.is_file() {
            return Ok(sibling);
        }
        // Integration test binaries live under `target/<profile>/deps/`.
        if dir.file_name().is_some_and(|n| n == "deps")
            && let Some(parent) = dir.parent()
        {
            let target_bin = parent.join(HELPER_BINARY_NAME);
            if target_bin.is_file() {
                return Ok(target_bin);
            }
        }
    }
    Err(Error::InvalidConfiguration(format!(
        "Antigravity ACP helper binary {HELPER_BINARY_NAME:?} not found beside executable; build nekos with {HELPER_BINARY_NAME}"
    )))
}

fn validate_model_and_effort(model: &str, effort: &str) -> Result<()> {
    if model.trim().is_empty() {
        return Err(Error::InvalidConfiguration(
            "Antigravity requires an explicit model slug (agy models)".into(),
        ));
    }
    if !matches!(effort, "low" | "medium" | "high" | "xhigh" | "max") {
        return Err(Error::InvalidConfiguration(format!(
            "unsupported Antigravity effort {effort:?}; use low, medium, high, xhigh, or max"
        )));
    }
    Ok(())
}

fn system_prompt_meta(instructions: &str) -> Value {
    json!({
        "antigravity": {
            "systemPrompt": {
                "append": instructions
            }
        }
    })
}

fn check_acp_capabilities(init: &Value) -> Result<()> {
    let caps = init.get("agentCapabilities").ok_or_else(|| {
        Error::InvalidConfiguration("Antigravity ACP initialize omitted agentCapabilities".into())
    })?;
    let has_fork = caps
        .get("sessionCapabilities")
        .and_then(|s| s.get("fork"))
        .is_some_and(|v| !v.is_null() && v != &Value::Bool(false));
    if !has_fork {
        return Err(Error::InvalidConfiguration(
            "Antigravity CLI does not advertise ACP session/fork capability; upgrade agy CLI to >= 1.5.23"
                .into(),
        ));
    }
    let has_append = caps
        .get("_meta")
        .and_then(|m| m.get("antigravity"))
        .and_then(|a| a.get("systemPrompt"))
        .and_then(|sp| sp.get("append"))
        .and_then(Value::as_bool)
        == Some(true);
    if !has_append {
        return Err(Error::InvalidConfiguration(
            "Antigravity CLI does not advertise ACP _meta.antigravity.systemPrompt.append capability"
                .into(),
        ));
    }
    Ok(())
}

fn extract_session_id(result: &Value, method: &str) -> Result<String> {
    result
        .get("sessionId")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .ok_or_else(|| Error::AppServer(format!("Antigravity ACP {method} returned no sessionId")))
}

fn extract_tool_call_event(msg: &Value) -> Option<ToolCallEvent> {
    if msg.get("method").and_then(Value::as_str) != Some("session/update") {
        return None;
    }
    let params = msg.get("params")?;
    let session_id = params.get("sessionId").and_then(Value::as_str)?.to_owned();
    let update = params.get("update")?;
    if update.get("sessionUpdate").and_then(Value::as_str) != Some("tool_call") {
        return None;
    }
    let name = update.get("name").and_then(Value::as_str)?.to_owned();
    let payload = update
        .get("rawInput")
        .or_else(|| update.get("args"))
        .cloned()
        .unwrap_or(Value::Null);
    Some(ToolCallEvent {
        session_id,
        name,
        payload,
    })
}

fn strip_protocol_metadata(mut value: Value, schema: &Value) -> Value {
    if let Some(object) = value.as_object_mut() {
        for key in ["toolAction", "toolSummary"] {
            if schema.get("properties").and_then(|p| p.get(key)).is_none() {
                object.remove(key);
            }
        }
    }
    value
}

fn parse_acp_usage(result: &Value) -> (Usage, Option<u64>) {
    let Some(u) = result.get("usage").filter(|v| v.is_object()) else {
        tracing::warn!("Antigravity ACP session/prompt omitted usage object");
        return (Usage::ZERO, None);
    };
    for field in [
        "inputTokens",
        "cachedReadTokens",
        "outputTokens",
        "thoughtTokens",
        "totalTokens",
    ] {
        if u.get(field).and_then(Value::as_u64).is_none() {
            tracing::warn!(
                field,
                "Antigravity ACP omitted a usage counter; keeping zero for that field"
            );
        }
    }
    let get = |key| u.get(key).and_then(Value::as_u64).unwrap_or(0);
    let uncached = get("inputTokens");
    let cached = get("cachedReadTokens");
    let cache_write = get("cachedWriteTokens");
    let output = get("outputTokens");
    let reasoning = get("thoughtTokens");
    let total_reported = get("totalTokens");

    let input_tokens = uncached.saturating_add(cached);
    let total_tokens = total_reported.saturating_add(cached);
    let usage = Usage {
        input_tokens,
        cached_input_tokens: cached,
        cache_write_input_tokens: cache_write,
        output_tokens: output,
        visible_output_tokens: output.saturating_sub(reasoning),
        reasoning_tokens: reasoning,
        total_tokens,
    };
    let physical = input_tokens.saturating_add(cache_write);
    (usage, (physical > 0).then_some(physical))
}

fn classify_acp_error(method: &str, session_id: Option<&str>, error: &Value) -> Error {
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("unknown ACP error");
    let data = error.get("data").filter(|d| !d.is_null());
    let detail = match data {
        Some(Value::String(s)) if !s.trim().is_empty() => format!("{message}: {s}"),
        Some(other) => format!("{message}: {other}"),
        None => message.to_owned(),
    };
    if matches!(method, "session/resume" | "session/fork")
        && session_id.is_some()
        && is_missing_session_error(&detail)
    {
        return Error::AntigravityConversationMissing(detail);
    }
    Error::AppServer(format!("Antigravity ACP {method} failed: {detail}"))
}

fn is_missing_session_error(detail: &str) -> bool {
    let lower = detail.to_ascii_lowercase();
    lower.contains("session not found")
        || lower.contains("conversation not found")
        || lower.contains("unknown session")
        || lower.contains("no such session")
        || lower.contains("no conversation found")
        || lower.contains("cannot load session")
        || lower.contains("does not exist")
}

fn attach_stderr_tail(error: Error, tail: &str) -> Error {
    if tail.trim().is_empty() {
        return error;
    }
    match error {
        Error::AppServer(msg) => Error::AppServer(format!("{msg}\nstderr:\n{tail}")),
        Error::RequestTimeout(msg) => Error::RequestTimeout(format!("{msg}\nstderr:\n{tail}")),
        Error::Incomplete(msg) => Error::Incomplete(format!("{msg}\nstderr:\n{tail}")),
        other => other,
    }
}

fn frame_writer(mut stdin: ChildStdin) -> mpsc::Sender<RpcFrame> {
    let (tx, mut rx) = mpsc::channel::<RpcFrame>(64);
    tokio::spawn(async move {
        while let Some(frame) = rx.recv().await {
            let result = async {
                stdin.write_all(&frame.payload).await?;
                stdin.write_all(b"\n").await?;
                stdin.flush().await?;
                Ok(())
            }
            .await;
            let failed = result.is_err();
            let _ = frame.reply.send(result);
            if failed {
                break;
            }
        }
    });
    tx
}

async fn write_json(stdin: &mpsc::Sender<RpcFrame>, payload: &Value) -> Result<()> {
    let encoded = serde_json::to_vec(payload)?;
    let (reply, done) = oneshot::channel();
    stdin
        .send(RpcFrame {
            payload: encoded,
            reply,
        })
        .await
        .map_err(|_| Error::AppServer("Antigravity ACP stdin closed".into()))?;
    done.await
        .map_err(|_| Error::AppServer("Antigravity ACP stdin closed".into()))?
}

async fn route_replies(
    stdout: ChildStdout,
    mut commands: mpsc::UnboundedReceiver<Registration>,
    stdin: mpsc::Sender<RpcFrame>,
    responses: TaskTracker,
    stop: tokio_util::sync::CancellationToken,
) {
    let mut lines = BufReader::new(stdout).lines();
    let mut pending = HashMap::<u64, IncomingRequest>::new();
    let mut prompts = HashMap::<String, u64>::new();
    loop {
        tokio::select! {
            biased;
            () = stop.cancelled() => break,
            command = commands.recv() => match command {
                Some(Registration::Register(request, ack)) => {
                    if let Some(session) = &request.prompt_session {
                        prompts.insert(session.clone(), request.id);
                    }
                    pending.insert(request.id, request);
                    let _ = ack.send(());
                }
                Some(Registration::Cancel(id)) => {
                    if let Some(request) = pending.remove(&id)
                        && let Some(session) = request.prompt_session {
                        prompts.remove(&session);
                    }
                }
                None => break,
            },
            line = lines.next_line() => match line {
                Ok(Some(line)) => {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
                        tracing::debug!(line = trimmed, "ignoring non-JSON Antigravity ACP stdout line");
                        continue;
                    };
                    if let Some(id) = value.get("id")
                        && value.get("method").is_some()
                    {
                        let response = json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": {
                                "code": -32601,
                                "message": "client requests are not enabled"
                            }
                        });
                        let stdin = stdin.clone();
                        responses.spawn(async move {
                            let _ = write_json(&stdin, &response).await;
                        });
                        continue;
                    }
                    if let Some(id) = value.get("id").and_then(Value::as_u64) {
                        if let Some(request) = pending.remove(&id) {
                            if let Some(session) = request.prompt_session {
                                prompts.remove(&session);
                            }
                            let _ = request.reply.send(RpcReply { value, calls: request.calls });
                        }
                        continue;
                    }
                    if let Some(event) = extract_tool_call_event(&value)
                        && let Some(request) = prompts.get(&event.session_id).and_then(|id| pending.get_mut(id))
                        && request.calls.len() < 2
                    {
                        // Two calls already disqualify a response; bound memory per active prompt.
                        request.calls.push(event);
                    }
                }
                Ok(None) | Err(_) => break,
            }
        }
    }
}

async fn bounded<T>(
    label: &str,
    limit: Duration,
    future: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    tokio::time::timeout(limit, future)
        .await
        .unwrap_or_else(|_| {
            Err(Error::RequestTimeout(format!(
                "Antigravity ACP {label} exceeded {}s",
                limit.as_secs()
            )))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acp_usage_adds_cached_read_into_total_input_and_tracks_physical() {
        let result = json!({
            "stopReason": "end_turn",
            "usage": {
                "inputTokens": 2049,
                "cachedReadTokens": 15938,
                "cachedWriteTokens": 0,
                "outputTokens": 84,
                "thoughtTokens": 42,
                "totalTokens": 2133
            }
        });
        let (usage, physical) = parse_acp_usage(&result);
        assert_eq!(usage.input_tokens, 17_987);
        assert_eq!(usage.cached_input_tokens, 15_938);
        assert_eq!(usage.cache_write_input_tokens, 0);
        assert_eq!(usage.output_tokens, 84);
        assert_eq!(usage.visible_output_tokens, 42);
        assert_eq!(usage.reasoning_tokens, 42);
        assert_eq!(usage.total_tokens, 18_071);
        assert_eq!(physical, Some(17_987));
    }

    #[test]
    fn capability_check_requires_fork_and_system_prompt_append() {
        let valid = json!({
            "agentCapabilities": {
                "sessionCapabilities": { "fork": {} },
                "_meta": { "antigravity": { "systemPrompt": { "append": true } } }
            }
        });
        assert!(check_acp_capabilities(&valid).is_ok());

        let no_fork = json!({
            "agentCapabilities": {
                "sessionCapabilities": { "resume": {} },
                "_meta": { "antigravity": { "systemPrompt": { "append": true } } }
            }
        });
        assert!(check_acp_capabilities(&no_fork).is_err());

        let no_append = json!({
            "agentCapabilities": {
                "sessionCapabilities": { "fork": {} },
                "_meta": { "antigravity": { "systemPrompt": { "append": false } } }
            }
        });
        assert!(check_acp_capabilities(&no_append).is_err());
    }

    #[test]
    fn strip_protocol_metadata_only_removes_undeclared_fields() {
        let schema = json!({
            "type": "object",
            "properties": { "narrative": { "type": "string" } },
            "required": ["narrative"],
            "additionalProperties": false
        });
        let stripped = strip_protocol_metadata(
            json!({ "narrative": "hello", "toolSummary": "emit" }),
            &schema,
        );
        assert_eq!(stripped, json!({ "narrative": "hello" }));

        let schema_with_summary = json!({
            "type": "object",
            "properties": { "toolSummary": { "type": "string" } },
            "required": ["toolSummary"]
        });
        let kept = strip_protocol_metadata(json!({ "toolSummary": "kept" }), &schema_with_summary);
        assert_eq!(kept, json!({ "toolSummary": "kept" }));
    }

    #[test]
    fn missing_session_classification_only_applies_to_resume_and_fork() {
        let err = classify_acp_error(
            "session/resume",
            Some("sess-1"),
            &json!({"code": -32000, "message": "session not found"}),
        );
        assert!(matches!(err, Error::AntigravityConversationMissing(_)));

        let prompt_err = classify_acp_error(
            "session/prompt",
            Some("sess-1"),
            &json!({"code": -32000, "message": "session not found"}),
        );
        assert!(!matches!(
            prompt_err,
            Error::AntigravityConversationMissing(_)
        ));
    }
}
