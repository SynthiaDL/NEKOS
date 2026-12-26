use super::environment::PreparedEnvironment;
pub mod images;
use crate::{Error, Result};
use nekos_contracts::Usage;
use std::{
    collections::HashMap,
    future::Future,
    path::PathBuf,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::{broadcast, mpsc, oneshot},
};

use crate::types::{ModelMetrics, ModelOutput};

const RPC_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_TURN_TIMEOUT: Duration = Duration::from_secs(120);
const CALL_TIMEOUT_OVERHEAD: Duration = Duration::from_secs(60);
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(5);
const THREAD_CLOSE_TIMEOUT: Duration = Duration::from_secs(5);
const CLOSING_RESUME_RETRIES: u32 = 5;
const CLOSING_RESUME_RETRY_BASE: Duration = Duration::from_millis(50);
const USAGE_GRACE: Duration = Duration::from_secs(2);
const BASE_DEVELOPER_INSTRUCTIONS: &str = "Return only the structured result. No tools.";
const LINEAR_DEVELOPER_INSTRUCTIONS: &str = "Return only the structured result. No tools.\n\n\
    Earlier messages in this thread contain already-synced committed history entries; keep them as cumulative background history. \
    Each new [NEKOS_REQUEST] message appends any newly committed history entries plus the current request payload. \
    Earlier [NEKOS_REQUEST] payloads and earlier assistant replies in this thread are obsolete—only the fixed reference data, cumulative committed history entries, and the latest [NEKOS_REQUEST] payload are authoritative for this response.";

async fn bounded<T>(
    label: &str,
    limit: Duration,
    future: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::time::timeout(limit, future).await.map_err(|_| {
        tracing::error!(
            operation = label,
            timeout_ms = limit.as_millis(),
            "Codex operation timed out"
        );
        Error::RequestTimeout(format!("{label} after {} ms", limit.as_millis()))
    })?
}
const ZERO_TOOL_POLICY_VERSION: &str = "zero-tools-v7-no-project-discovery";

fn zero_tool_config() -> Value {
    json!({
        // Dedicated inference threads receive their context from NEKOS prompts.
        "include_collaboration_mode_instructions": false,
        "include_permissions_instructions": false,
        "include_environment_context": false,
        "include_apps_instructions": false,
        "project_doc_max_bytes": 0,
        "project_root_markers": [],
        "web_search": "disabled",
        "agents": { "enabled": false },
        "apps": { "_default": { "enabled": false } },
        "skills": { "bundled": { "enabled": false }, "include_instructions": false },
        "mcp_servers": {},
        "features": {
            "shell_tool": false,
            "unified_exec": false,
            "multi_agent": false,
            "goals": false,
            "image_generation": false,
            "sleep_tool": false,
            "browser_use": false,
            "computer_use": false,
            "apps": false,
            "plugins": false,
            "skill_search": false,
            "tool_suggest": false
        }
    })
}

fn push_zero_tool_cli_overrides(prefix: &str, value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) if map.is_empty() => out.push(format!("{prefix}={{}}")),
        Value::Object(map) => {
            for (key, nested) in map {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                push_zero_tool_cli_overrides(&path, nested, out);
            }
        }
        Value::Bool(flag) => out.push(format!("{prefix}={flag}")),
        Value::Number(number) => out.push(format!("{prefix}={number}")),
        Value::Array(items) => out.push(format!(
            "{prefix}={}",
            serde_json::to_string(items).expect("array serializes")
        )),
        Value::String(text) => out.push(format!(
            "{prefix}={}",
            serde_json::to_string(text).expect("string serializes")
        )),
        Value::Null => unreachable!("unsupported null zero-tool config override at {prefix}"),
    }
}

fn zero_tool_cli_overrides() -> Vec<String> {
    let mut overrides = Vec::new();
    push_zero_tool_cli_overrides("", &zero_tool_config(), &mut overrides);
    overrides
}

enum Registration {
    Register(u64, oneshot::Sender<Value>, oneshot::Sender<()>),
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

struct Process {
    cli_version: Option<String>,
    stdin: mpsc::Sender<RpcFrame>,
    events: broadcast::Sender<Arc<Value>>,
    registrations: mpsc::UnboundedSender<Registration>,
    exit: Option<tokio::task::JoinHandle<()>>,
    executor: tokio::runtime::Handle,
    tasks: tokio_util::task::TaskTracker,
}
impl Drop for Process {
    fn drop(&mut self) {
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

enum ConnectionCommand {
    Get(oneshot::Sender<Result<Arc<Process>>>),
    Reset(oneshot::Sender<()>),
}

#[derive(Clone)]
pub struct CodexRpc(Arc<Rpc>);

struct Rpc {
    binary: PreparedEnvironment,
    tasks: tokio_util::task::TaskTracker,
    next_id: AtomicU64,
    connections: std::sync::OnceLock<mpsc::UnboundedSender<ConnectionCommand>>,
}

impl Rpc {
    fn new(binary: PreparedEnvironment) -> Self {
        Self {
            binary,
            tasks: tokio_util::task::TaskTracker::new(),
            next_id: AtomicU64::new(1),
            connections: std::sync::OnceLock::new(),
        }
    }

    async fn process(self: &Arc<Self>) -> Result<Arc<Process>> {
        let commands = self.connections.get_or_init(|| {
            let (tx, mut rx) = mpsc::unbounded_channel();
            let owner = Arc::downgrade(self);
            tokio::spawn(async move {
                let mut current: Option<Arc<Process>> = None;
                while let Some(command) = rx.recv().await {
                    match command {
                        ConnectionCommand::Reset(reply) => {
                            current.take();
                            let _ = reply.send(());
                        }
                        ConnectionCommand::Get(mut reply) => {
                            if let Some(process) = &current
                                && !process.registrations.is_closed()
                                && !process.stdin.is_closed()
                            {
                                let _ = reply.send(Ok(process.clone()));
                                continue;
                            }
                            current.take();
                            let Some(rpc) = owner.upgrade() else { break };
                            let result = tokio::select! {
                                biased;
                                () = reply.closed() => continue,
                                result = rpc.connect(configure_app_server) => result,
                            };
                            if let Ok(peer) = &result {
                                current = Some(peer.clone());
                            }
                            let _ = reply.send(result);
                        }
                    }
                }
            });
            tx
        });
        let (reply, ready) = oneshot::channel();
        commands
            .send(ConnectionCommand::Get(reply))
            .map_err(|_| Error::AppServer("connection manager stopped".into()))?;
        ready
            .await
            .map_err(|_| Error::AppServer("connection manager stopped".into()))?
    }

    async fn reset(&self) {
        if let Some(commands) = self.connections.get() {
            let (reply, done) = oneshot::channel();
            if commands.send(ConnectionCommand::Reset(reply)).is_ok() {
                let _ = done.await;
            }
        }
    }

    async fn connect(&self, configure: fn(&mut Command)) -> Result<Arc<Process>> {
        let (mut child, cli_version) = self
            .binary
            .spawn_versioned(|command| {
                configure(command);
                Ok(())
            })
            .await?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| Error::AppServer("missing stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error::AppServer("missing stdout".into()))?;
        let (events, _) = broadcast::channel(2048);
        let stdin = frame_writer(stdin);
        let approval_stdin = stdin.clone();
        let responses = self.tasks.clone();
        let reader_events = events.clone();
        let (registrations, commands) = mpsc::unbounded_channel();
        let reader = tokio::spawn(async move {
            route_replies(stdout, commands, approval_stdin, reader_events, responses).await;
            if let Err(error) = child.terminate_tree().await {
                tracing::warn!(%error, "Codex process reap failed");
            }
        });
        let process = Arc::new(Process {
            cli_version,
            stdin,
            events,
            registrations,
            exit: Some(reader),
            executor: tokio::runtime::Handle::current(),
            tasks: self.tasks.clone(),
        });
        self.request_on(&process, "initialize", json!({
            "clientInfo": {"name": "nekos", "title": "NEKOS", "version": env!("CARGO_PKG_VERSION")},
            "capabilities": {"experimentalApi": true}
        }), None).await?;
        self.notify_on(&process, "initialized", json!({})).await?;
        Ok(process)
    }

    async fn request(
        self: &Arc<Self>,
        method: &str,
        params: Value,
        policy: Option<(&str, crate::ContextLimitPolicy)>,
    ) -> Result<Value> {
        let process = self.process().await?;
        self.request_on(&process, method, params, policy).await
    }

    async fn request_on(
        &self,
        process: &Process,
        method: &str,
        params: Value,
        policy: Option<(&str, crate::ContextLimitPolicy)>,
    ) -> Result<Value> {
        let limit = if matches!(
            method,
            "thread/archive" | "thread/unsubscribe" | "turn/interrupt"
        ) {
            CLEANUP_TIMEOUT
        } else {
            RPC_TIMEOUT
        };
        bounded(method, limit, async {
            tracing::debug!(rpc_method = method, "Codex RPC started");
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            let (reply, receiver) = oneshot::channel();
            let (ack, registered) = oneshot::channel();
            process
                .registrations
                .send(Registration::Register(id, reply, ack))
                .map_err(|_| Error::AppServer("app-server stdout closed".into()))?;
            let _registration = PendingRequest {
                commands: &process.registrations,
                id,
            };
            registered
                .await
                .map_err(|_| Error::AppServer("app-server stdout closed".into()))?;
            // Move potentially large inline images into the frame, and release
            // the payload as soon as it is written, before waiting for a reply.
            let thread = params
                .get("threadId")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let mut frame = json!({"jsonrpc":"2.0", "id":id, "method":method});
            frame["params"] = params;
            write_json(&process.stdin, &frame).await?;
            drop(frame);
            let mut value = receiver
                .await
                .map_err(|_| Error::AppServer("app-server stdout closed".into()))?;
            if let Some(error) = value.get("error") {
                if let Some((model, policy)) = policy {
                    let detail = error.get("message").and_then(Value::as_str).unwrap_or("");
                    let code = error
                        .get("data")
                        .and_then(turn_error_code)
                        .or_else(|| turn_error_code(error));
                    if crate::error::is_provider_context_limit_message(code.as_deref(), detail) {
                        return Err(Error::ContextLimit(Box::new(
                            crate::ContextLimitError::provider_reported(
                                "codex-app-server",
                                model,
                                Some(policy),
                                detail,
                            ),
                        )));
                    }
                }
                return Err(rpc_error(method, thread.as_deref(), error));
            }
            tracing::debug!(rpc_method = method, "Codex RPC completed");
            Ok(value.get_mut("result").map_or(Value::Null, Value::take))
        })
        .await
    }

    async fn notify_on(&self, process: &Process, method: &str, params: Value) -> Result<()> {
        write_json(
            &process.stdin,
            &json!({"jsonrpc":"2.0", "method":method, "params":params}),
        )
        .await
    }
}

fn configure_app_server(command: &mut Command) {
    command
        .arg("app-server")
        // This is a dedicated inference process. Apply the full zero-tool
        // policy before initialize so neither startup refreshes nor
        // cross-process thread/resume can fall back to default Codex tools,
        // skills, or environment context.
        .arg("-c")
        .arg("cli_auth_credentials_store=\"file\"")
        // Unload unsubscribed base threads immediately so reloading them via
        // thread/resume resets Codex's incremental WebSocket continuation state
        // without waiting on a grace timer.
        .arg("-c")
        .arg("thread_unload_delay_secs=0");
    for entry in zero_tool_cli_overrides() {
        command.arg("-c").arg(entry);
    }
    command
        .arg("--listen")
        .arg("stdio://")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
}

async fn route_replies(
    stdout: impl tokio::io::AsyncRead + Unpin,
    mut commands: mpsc::UnboundedReceiver<Registration>,
    approval_stdin: mpsc::Sender<RpcFrame>,
    reader_events: broadcast::Sender<Arc<Value>>,
    responses: tokio_util::task::TaskTracker,
) {
    let mut lines = BufReader::new(stdout).lines();
    let mut replies = HashMap::new();
    loop {
        let line = tokio::select! {
            command = commands.recv() => {
                match command {
                    Some(Registration::Register(id, sender, ack)) => { replies.insert(id, sender); let _ = ack.send(()); }
                    Some(Registration::Cancel(id)) => { replies.remove(&id); }
                    None => break,
                }
                continue;
            }
            line = lines.next_line() => match line { Ok(Some(line)) => line, _ => break },
        };
        match serde_json::from_str::<Value>(&line) {
            Ok(value) => {
                if let (Some(id), Some(method)) = (
                    value.get("id").cloned(),
                    value.get("method").and_then(Value::as_str),
                ) && method.to_ascii_lowercase().contains("approval")
                {
                    let result = if method == "item/permissions/requestApproval" {
                        json!({"permissions":{"fileSystem":null,"network":null},"scope":"turn"})
                    } else {
                        json!({"decision":"decline"})
                    };
                    let stdin = approval_stdin.clone();
                    responses.spawn(async move {
                        let _ =
                            write_json(&stdin, &json!({"jsonrpc":"2.0","id":id,"result":result}))
                                .await;
                    });
                }
                if value.get("method").is_none() {
                    if let Some(id) = value.get("id").and_then(Value::as_u64)
                        && let Some(sender) = replies.remove(&id)
                    {
                        let _ = sender.send(value);
                    }
                } else if value.get("id").is_none() {
                    let _ = reader_events.send(Arc::new(value));
                }
            }
            Err(error) => tracing::warn!(%error, "ignored malformed app-server JSON line"),
        }
    }
    commands.close();
    drop(replies);
    let _ = reader_events.send(Arc::new(json!({"method":"nekos/eof"})));
}

struct RpcFrame {
    bytes: Vec<u8>,
    written: oneshot::Sender<Result<()>>,
}

fn frame_writer(
    mut stdin: impl tokio::io::AsyncWrite + Unpin + Send + 'static,
) -> mpsc::Sender<RpcFrame> {
    let (send, mut frames) = mpsc::channel::<RpcFrame>(32);
    tokio::spawn(async move {
        while let Some(frame) = frames.recv().await {
            if frame.written.is_closed() {
                continue;
            }
            // Once the first byte may be on the wire, finish the frame even
            // if its caller disappears. A failed write retires the entire pipe.
            let result = bounded("stdio frame", RPC_TIMEOUT, async {
                stdin.write_all(&frame.bytes).await?;
                stdin.flush().await?;
                Ok(())
            })
            .await;
            let failed = result.is_err();
            let _ = frame.written.send(result);
            if failed {
                break;
            }
        }
    });
    send
}

async fn write_json(stdin: &mpsc::Sender<RpcFrame>, value: &Value) -> Result<()> {
    let mut bytes = serde_json::to_vec(value)?;
    bytes.push(b'\n');
    bounded("stdio write", RPC_TIMEOUT, async {
        let (written, wait) = oneshot::channel();
        stdin
            .send(RpcFrame { bytes, written })
            .await
            .map_err(|_| Error::AppServer("app-server stdin closed".into()))?;
        wait.await
            .map_err(|_| Error::AppServer("app-server stdin closed".into()))?
    })
    .await
}

#[derive(Serialize)]
struct CodexIdentity<'a> {
    policy: &'static str,
    environment: super::environment::EnvironmentIdentityMaterial<'a>,
    cwd_root: &'a std::path::Path,
    model: &'a str,
    effort: &'a str,
}

pub struct CodexTransport {
    rpc: Arc<Rpc>,
    model: String,
    effort: String,
    identity: String,
    context_limit: crate::ContextLimitPolicy,
    cwd: PathBuf,
    turn_timeout: Duration,
}

fn turn_error_code(error: &Value) -> Option<String> {
    let info = error.get("codexErrorInfo")?;
    if let Some(code) = info.as_str() {
        return Some(code.to_owned());
    }
    info.as_object()
        .and_then(|object| object.keys().next())
        .cloned()
}

fn is_fail_fast_retry_error(code: Option<&str>) -> bool {
    matches!(
        code,
        Some(
            "serverOverloaded"
                | "policyCapacityUnavailable"
                | "rateLimitExceeded"
                | "usageLimitExceeded"
                | "sessionBudgetExceeded"
                | "unauthorized"
                | "modelNotFound"
                | "badRequest"
                | "contextWindowExceeded"
        )
    )
}

fn turn_failure_detail(params: &Value) -> String {
    let error = params
        .pointer("/turn/error")
        .or_else(|| params.get("error"));
    let Some(error) = error else {
        return String::new();
    };
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .or_else(|| error.as_str())
        .map_or_else(|| error.to_string(), str::to_owned);
    format!(": {message}")
}

fn find_string(value: &Value, path: &[&str]) -> Option<String> {
    path.iter()
        .try_fold(value, |value, key| value.get(*key))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn parse_usage(value: &Value) -> Usage {
    let get = |key| value.get(key).and_then(Value::as_u64).unwrap_or(0);
    let output = get("outputTokens");
    let reasoning = get("reasoningOutputTokens");
    Usage {
        input_tokens: get("inputTokens"),
        cached_input_tokens: get("cachedInputTokens"),
        cache_write_input_tokens: get("cacheWriteInputTokens"),
        output_tokens: output,
        visible_output_tokens: output.saturating_sub(reasoning),
        reasoning_tokens: reasoning,
        total_tokens: get("totalTokens"),
    }
}

fn environment_summary(binary: &PreparedEnvironment) -> String {
    format!(
        "{}；{}",
        binary.summary(),
        super::version::configuration_version_summary(binary.version.cached_status().as_ref()),
    )
}

impl CodexTransport {
    pub fn new_rpc(binary: PreparedEnvironment) -> CodexRpc {
        CodexRpc(Arc::new(Rpc::new(binary)))
    }
    pub fn with_shared_rpc(
        rpc: &CodexRpc,
        model: String,
        effort: String,
        context_limit: crate::ContextLimitPolicy,
    ) -> Result<Self> {
        let cwd = rpc.0.binary.work_dir().to_path_buf();
        std::fs::create_dir_all(&cwd)?;
        let identity = crate::types::configuration_fingerprint(&CodexIdentity {
            policy: ZERO_TOOL_POLICY_VERSION,
            environment: rpc.0.binary.identity_material(),
            cwd_root: &cwd,
            model: &model,
            effort: &effort,
        });
        Ok(Self {
            rpc: Arc::clone(&rpc.0),
            model,
            effort,
            identity,
            context_limit,
            cwd,
            turn_timeout: DEFAULT_TURN_TIMEOUT,
        })
    }
    pub fn new(
        binary: PreparedEnvironment,
        model: String,
        effort: String,
        context_limit: crate::ContextLimitPolicy,
    ) -> Result<Self> {
        Self::with_shared_rpc(&Self::new_rpc(binary), model, effort, context_limit)
    }
    pub fn with_turn_timeout(mut self, timeout: Duration) -> Result<Self> {
        if timeout.is_zero() {
            return Err(Error::InvalidConfiguration(
                "Codex turn timeout must be positive".into(),
            ));
        }
        self.turn_timeout = timeout;
        Ok(self)
    }
    fn call_timeout(&self) -> Duration {
        self.turn_timeout.saturating_add(CALL_TIMEOUT_OVERHEAD)
    }
    pub fn model_name(&self) -> &str {
        &self.model
    }
    async fn ensure_version_probed(&self) -> super::version::CliVersionStatus {
        self.rpc
            .binary
            .version
            .probe_or_refresh(&self.rpc.binary)
            .await
    }
    /// Native session lifecycle; canonical story synchronization belongs to the consumer.
    pub(crate) async fn start_conversation(
        &self,
        instructions: &str,
        developer: &str,
        cwd: &std::path::Path,
    ) -> Result<String> {
        let result=self.rpc.request("thread/start",json!({
            "model":self.model,"cwd":cwd,"approvalPolicy":"never",
            "sandbox":"danger-full-access","baseInstructions":instructions,"developerInstructions":developer,
            "serviceName":"nekos","dynamicTools":[],"environments":[],
            "selectedCapabilityRoots":[],"runtimeWorkspaceRoots":[],"config":zero_tool_config()
        }), Some((&self.model, self.context_limit))).await?;
        find_string(&result, &["thread", "id"])
            .or_else(|| find_string(&result, &["threadId"]))
            .ok_or_else(|| Error::AppServer("thread/start returned no thread id".into()))
    }
    pub(crate) async fn resume_conversation(&self, id: &str) -> Result<()> {
        let process = self.rpc.process().await?;
        self.resume_conversation_on(&process, id).await
    }
    async fn resume_conversation_on(&self, process: &Process, id: &str) -> Result<()> {
        self.rpc
            .request_on(
                process,
                "thread/resume",
                json!({
                    "threadId": id,
                    "excludeTurns": true,
                    "model": self.model,
                    "cwd": self.cwd,
                    "approvalPolicy": "never",
                    "sandbox": "danger-full-access",
                    "config": zero_tool_config()
                }),
                Some((&self.model, self.context_limit)),
            )
            .await
            .map(|_| ())
    }
    /// Unloads a loaded base thread before resuming it from disk so Codex
    /// resets its in-memory WebSocket `previous_response_id` continuation state
    /// and executes the next sync turn non-incrementally, keeping its prompt
    /// prefix cache aligned with subsequent non-incremental `thread/fork` calls.
    pub(crate) async fn reload_conversation(&self, id: &str) -> Result<()> {
        let process = self.rpc.process().await?;
        let events = process.events.subscribe();
        let unsub = self
            .rpc
            .request_on(
                &process,
                "thread/unsubscribe",
                json!({"threadId": id}),
                None,
            )
            .await?;
        let status = find_string(&unsub, &["status"]);
        tracing::debug!(
            thread_id = id,
            status = status.as_deref().unwrap_or("unknown"),
            "Codex base thread unsubscribe completed"
        );
        if status.as_deref() == Some("unsubscribed") {
            let closed = wait_for_thread_closed(events, id, THREAD_CLOSE_TIMEOUT).await?;
            tracing::debug!(
                thread_id = id,
                closed,
                "Codex base thread unload wait finished"
            );
        }
        for attempt in 0..=CLOSING_RESUME_RETRIES {
            match self.resume_conversation_on(&process, id).await {
                Ok(()) => return Ok(()),
                Err(error)
                    if attempt < CLOSING_RESUME_RETRIES && is_thread_closing_error(&error, id) =>
                {
                    let delay = CLOSING_RESUME_RETRY_BASE * (attempt + 1);
                    tracing::debug!(
                        thread_id = id,
                        attempt = attempt + 1,
                        delay_ms = delay.as_millis(),
                        "Codex base thread still closing; retrying thread/resume"
                    );
                    tokio::time::sleep(delay).await;
                }
                Err(error) => return Err(error),
            }
        }
        unreachable!("closing retry loop returns on final attempt")
    }
    pub(crate) async fn archive_conversation(&self, id: &str) -> Result<()> {
        self.rpc
            .request("thread/archive", json!({"threadId":id}), None)
            .await
            .map(|_| ())
    }
    pub(crate) async fn fork_ephemeral_conversation(
        &self,
        base_id: &str,
        instructions: &str,
        developer: &str,
        cwd: &std::path::Path,
    ) -> Result<String> {
        let result = self
            .rpc
            .request(
                "thread/fork",
                json!({
                    "threadId": base_id,
                    "ephemeral": true,
                    "excludeTurns": true,
                    "model": self.model,
                    "cwd": cwd,
                    "approvalPolicy": "never",
                    "sandbox": "danger-full-access",
                    "baseInstructions": instructions,
                    "developerInstructions": developer,
                    "config": zero_tool_config()
                }),
                Some((&self.model, self.context_limit)),
            )
            .await?;
        find_string(&result, &["thread", "id"])
            .or_else(|| find_string(&result, &["threadId"]))
            .ok_or_else(|| Error::AppServer("thread/fork returned no thread id".into()))
    }

    pub(crate) async fn run_turn<T: DeserializeOwned + Send + 'static>(
        &self,
        thread_id: &str,
        text: &str,
        schema: Value,
        effort: &str,
    ) -> Result<(T, Usage, Option<u64>, Option<String>)> {
        let process = self.rpc.process().await?;
        let cli_version = process.cli_version.clone();
        let events = process.events.subscribe();
        let params = json!({
            "threadId": thread_id, "input": [{"type":"text", "text":text}],
            "model": self.model, "effort": effort, "outputSchema": schema
        });
        let thread_id = thread_id.to_owned();
        let rpc = self.rpc.clone();
        let model = self.model.clone();
        let context_limit = self.context_limit;
        let limit = self.turn_timeout;
        let abandoned = tokio_util::sync::CancellationToken::new();
        let interest = abandoned.clone().drop_guard();
        // Once turn/start may be on the wire, collect its bounded reply even if
        // the caller leaves. Interrupt only on the process that owns this turn.
        let worker = self.rpc.tasks.spawn(async move {
            if abandoned.is_cancelled() {
                return Err(Error::Incomplete("Codex turn cancelled before start".into()));
            }
            let reply = rpc.request_on(&process, "turn/start", params, Some((&model, context_limit))).await?;
            let turn_id = find_string(&reply, &["turn", "id"])
                .or_else(|| find_string(&reply, &["turnId"]))
                .ok_or_else(|| Error::AppServer("turn/start returned no turn id".into()))?;
            let result = tokio::select! {
                biased;
                () = abandoned.cancelled() => Err(Error::Incomplete("Codex turn cancelled".into())),
                result = Self::read_turn(events, &thread_id, &turn_id, &model, Some(context_limit), limit, USAGE_GRACE) => result,
            };
            if result.is_err()
                && let Err(error) = rpc.request_on(&process, "turn/interrupt",
                    json!({"threadId": thread_id, "turnId": turn_id}), None).await
            {
                tracing::warn!(%turn_id, %error, "Codex interrupt failed");
            }
            result
        });
        let result = worker.await?;
        drop(interest);
        result.map(|(value, usage, tokens, _)| (value, usage, tokens, cli_version))
    }
    async fn read_turn<T: DeserializeOwned>(
        mut events: broadcast::Receiver<Arc<Value>>,
        thread_id: &str,
        turn_id: &str,
        model: &str,
        context_limit: Option<crate::ContextLimitPolicy>,
        limit: Duration,
        grace: Duration,
    ) -> Result<(T, Usage, Option<u64>, String)> {
        let mut message = None;
        let mut usage = Usage::ZERO;
        let mut physical_input_tokens = None;
        let mut usage_seen = false;
        let mut completed = false;
        tracing::debug!(%thread_id,%turn_id,"Codex turn started");
        let deadline = tokio::time::Instant::now() + limit;
        let mut completion_deadline = None;
        loop {
            let next =
                tokio::time::timeout_at(completion_deadline.unwrap_or(deadline), events.recv())
                    .await;
            let event = match next {
                Ok(event) => event,
                Err(_) if completed && message.is_some() => {
                    tracing::warn!(%thread_id,%turn_id,"Codex completed without usage; retaining available usage only");
                    return Ok((serde_json::from_str(message.as_deref().unwrap())?,usage,physical_input_tokens,turn_id.to_owned()));
                }
                Err(_) => {
                    return Err(Error::RequestTimeout(format!("Codex turn {turn_id} (completed={completed}, message={}, usage={usage_seen})",message.is_some())));
                }
            }
                .map_err(|error| match error {
                    broadcast::error::RecvError::Closed => Error::AppServer("app-server stdout closed during turn".into()),
                    broadcast::error::RecvError::Lagged(count) => Error::AppServer(format!("Codex turn {turn_id} missed {count} notifications")),
                })?;
            let method = event.get("method").and_then(Value::as_str).unwrap_or("");
            if method == "nekos/eof" {
                return Err(Error::AppServer(
                    "app-server stdout closed during turn".into(),
                ));
            }
            let params = event.get("params").unwrap_or(&Value::Null);
            if !event_matches_turn(params, turn_id) {
                continue;
            }
            match method {
                "item/completed" => {
                    let item = params.get("item").unwrap_or(params);
                    let kind = item.get("type").and_then(Value::as_str).unwrap_or("");
                    if kind == "agentMessage" {
                        message = find_string(item, &["text"])
                            .or_else(|| find_string(item, &["content"]));
                    } else if matches!(
                        kind,
                        "commandExecution"
                            | "fileChange"
                            | "mcpToolCall"
                            | "dynamicToolCall"
                            | "collabAgentToolCall"
                            | "subAgentActivity"
                            | "webSearch"
                            | "imageView"
                            | "imageGeneration"
                            | "sleep"
                            | "functionCallOutput"
                    ) {
                        return Err(Error::AppServer(format!(
                            "lane attempted forbidden tool item: {kind}"
                        )));
                    }
                }
                "thread/tokenUsage/updated" => {
                    let last = params.pointer("/tokenUsage/last").unwrap_or(params);
                    usage = parse_usage(last);
                    physical_input_tokens = last.get("inputTokens").and_then(Value::as_u64);
                    usage_seen = true;
                }
                "turn/completed" => {
                    let status = params
                        .get("turn")
                        .and_then(|v| v.get("status"))
                        .and_then(Value::as_str)
                        .or_else(|| params.get("status").and_then(Value::as_str))
                        .unwrap_or("completed");
                    if status != "completed" {
                        let detail = turn_failure_detail(params);
                        let code = params
                            .pointer("/turn/error")
                            .or_else(|| params.get("error"))
                            .and_then(turn_error_code);
                        if crate::error::is_provider_context_limit_message(code.as_deref(), &detail)
                        {
                            return Err(Error::ContextLimit(Box::new(
                                crate::ContextLimitError::provider_reported(
                                    "codex-app-server",
                                    model,
                                    context_limit,
                                    format!("Codex turn status={status}{detail}"),
                                ),
                            )));
                        }
                        return Err(Error::Incomplete(format!(
                            "Codex turn status={status}{detail}"
                        )));
                    }
                    completed = true;
                    completion_deadline = Some((tokio::time::Instant::now() + grace).min(deadline));
                    tracing::debug!(%thread_id,%turn_id,usage_seen,message_seen=message.is_some(),"Codex turn completed notification");
                }
                "error" => {
                    let will_retry = params
                        .get("willRetry")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let error = params.get("error").unwrap_or(&Value::Null);
                    let code = turn_error_code(error);
                    let message = error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown Codex error");
                    tracing::warn!(
                        %thread_id,
                        %turn_id,
                        will_retry,
                        code = code.as_deref().unwrap_or("none"),
                        %message,
                        "Codex turn error notification"
                    );
                    let context_rejected =
                        crate::error::is_provider_context_limit_message(code.as_deref(), message);
                    if !will_retry || context_rejected || is_fail_fast_retry_error(code.as_deref())
                    {
                        let label = code.as_deref().unwrap_or("error");
                        if context_rejected {
                            return Err(Error::ContextLimit(Box::new(
                                crate::ContextLimitError::provider_reported(
                                    "codex-app-server",
                                    model,
                                    context_limit,
                                    format!("Codex turn {turn_id} failed ({label}): {message}"),
                                ),
                            )));
                        }
                        return Err(Error::AppServer(format!(
                            "Codex turn {turn_id} failed ({label}): {message}"
                        )));
                    }
                }
                _ => {}
            }
            if completed
                && usage_seen
                && let Some(raw) = message.as_deref()
            {
                return Ok((
                    serde_json::from_str(raw)?,
                    usage,
                    physical_input_tokens,
                    turn_id.to_owned(),
                ));
            }
        }
    }
}

// Only a definitive rejection of a pre-generation thread lookup permits replay.
fn rpc_error(method: &str, thread: Option<&str>, error: &Value) -> Error {
    if matches!(method, "thread/resume" | "thread/fork")
        && matches!(error["code"].as_i64(), Some(-32600 | -32602))
        && let (Some(id), Some(message)) = (thread, error["message"].as_str())
        && ["thread not found: ", "no rollout found for thread id "]
            .iter()
            .any(|prefix| message.strip_prefix(prefix) == Some(id))
    {
        return Error::CodexThreadMissing(id.into());
    }
    Error::AppServer(error.to_string())
}

impl crate::IncrementalForkTransport for CodexTransport {
    fn sync_base_thread<'a>(
        &'a self,
        request: &'a crate::types::Invocation<crate::types::OptionsChecked>,
        handle: Option<&'a str>,
        delta: &'a crate::BaseSyncInput,
        events: &'a mut dyn crate::SessionEvents,
    ) -> crate::BackendFuture<'a, ModelOutput<Value, String>> {
        let request = request.request();
        Box::pin(async move {
            self.rpc.binary.check_identity()?;
            self.ensure_version_probed().await;
            let started = Instant::now();
            let thread = if let Some(h) = handle {
                self.reload_conversation(h).await?;
                h.to_owned()
            } else {
                let h = self
                    .start_conversation(
                        &request.instructions,
                        BASE_DEVELOPER_INSTRUCTIONS,
                        &self.cwd,
                    )
                    .await?;
                events.initialized(&h).await?;
                h
            };
            let mut schema = request.schema.clone();
            crate::backends::schema::normalize_strict_schema_for_provider(&mut schema);
            let (value, usage, physical_input_tokens, cli_version) = bounded(
                "base thread sync",
                self.call_timeout(),
                self.run_turn::<Value>(&thread, &delta.text(), schema, "low"),
            )
            .await?;
            Ok(ModelOutput {
                value,
                usage,
                metrics: ModelMetrics {
                    duration_ms: super::elapsed_ms(started),
                    request_attempts: 1,
                    retry_wait_ms: 0,
                    cli_version,
                    instructions_bytes: Some(request.instructions.len() as u64),
                    session_reused: Some(handle.is_some()),
                    cache_strategy: Some(crate::CacheStrategyKind::ExplicitCrossSession),
                    prefix_cache_key: None,
                    compacted: None,
                    physical_input_tokens,
                    context_window: Some(self.context_limit.context_window()),
                    context_warning: None,
                },
                input: Some(delta.text()),
                context: thread,
            })
        })
    }

    fn create_ephemeral_fork<'a>(
        &'a self,
        request: &'a crate::types::Invocation<crate::types::OptionsChecked>,
        base_handle: &'a str,
    ) -> crate::BackendFuture<'a, String> {
        Box::pin(async move {
            self.rpc.binary.check_identity()?;
            self.fork_ephemeral_conversation(
                base_handle,
                &request.request().instructions,
                BASE_DEVELOPER_INSTRUCTIONS,
                &self.cwd,
            )
            .await
        })
    }

    fn generate_ephemeral_fork<'a>(
        &'a self,
        request: &'a crate::types::Invocation<crate::types::OptionsChecked>,
        fork_id: &'a str,
        tail_input: &'a str,
    ) -> crate::BackendFuture<'a, crate::BackendResponse> {
        let request = request.request();
        Box::pin(async move {
            self.rpc.binary.check_identity()?;
            self.ensure_version_probed().await;
            let started = Instant::now();
            let mut schema = request.schema.clone();
            crate::backends::schema::normalize_strict_schema_for_provider(&mut schema);
            let (value, usage, physical_input_tokens, cli_version) = bounded(
                "ephemeral fork inference",
                self.call_timeout(),
                self.run_turn::<Value>(
                    fork_id,
                    tail_input,
                    schema,
                    request
                        .options
                        .reasoning_effort
                        .as_deref()
                        .unwrap_or(&self.effort),
                ),
            )
            .await?;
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
                        instructions_bytes: Some(request.instructions.len() as u64),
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
                response: None,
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
        let request = request.request();
        Box::pin(async move {
            self.rpc.binary.check_identity()?;
            if context.kind.is_history() {
                return Err(crate::types::CallOptions::unsupported(
                    "codex-app-server",
                    "native history",
                ));
            }
            self.ensure_version_probed().await;
            let session_reused = handle.is_some();
            let fixed_system_block = context.fixed_system_reference_block()?;
            let started = Instant::now();
            let thread = if let Some(h) = handle {
                self.resume_conversation(h).await?;
                h.to_owned()
            } else {
                let developer = match &fixed_system_block {
                    Some(block) => format!("{LINEAR_DEVELOPER_INSTRUCTIONS}{block}"),
                    None => LINEAR_DEVELOPER_INSTRUCTIONS.to_owned(),
                };
                let h = self
                    .start_conversation(&request.instructions, &developer, &self.cwd)
                    .await?;
                events.initialized(&h).await?;
                h
            };
            let mut schema = request.schema.clone();
            crate::backends::schema::normalize_strict_schema_for_provider(&mut schema);
            let delta_text = crate::backends::cli::render_entries_for_wire(delta_entries)?;
            let tail = context.snapshot_incremental_tail(session_reused, delta_text.is_some());
            let wire_input = match delta_text {
                Some(mut delta) => {
                    delta.push_str("\n\n");
                    delta.push_str(&tail);
                    delta
                }
                None => tail,
            };
            let (value, usage, physical_input_tokens, cli_version) = bounded(
                "scoped inference",
                self.call_timeout(),
                self.run_turn::<Value>(
                    &thread,
                    &wire_input,
                    schema,
                    request
                        .options
                        .reasoning_effort
                        .as_deref()
                        .unwrap_or(&self.effort),
                ),
            )
            .await?;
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
                        instructions_bytes: Some(
                            (request.instructions.len()
                                + fixed_system_block.as_deref().map_or(0, str::len))
                                as u64,
                        ),
                        session_reused: Some(session_reused),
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
                response: None,
                handle: Some(thread),
            })
        })
    }
}

impl crate::Backend for CodexTransport {
    fn cache_strategy(&self) -> crate::CacheStrategy<'_> {
        crate::CacheStrategy::ExplicitCrossSession(self)
    }
    fn cache_idle_ttl(&self) -> Option<Duration> {
        crate::backend_cache_idle_ttl(self.name())
    }
    fn requires_session_rebuild(&self, error: &Error) -> bool {
        matches!(error, Error::CodexThreadMissing(_))
    }
    fn wait_for_cleanup(&self) -> crate::BackendFuture<'_, ()> {
        Box::pin(async {
            self.rpc.tasks.close();
            self.rpc.tasks.wait().await;
            Ok(())
        })
    }
    fn shutdown(&self) -> crate::BackendFuture<'_, ()> {
        Box::pin(async {
            self.wait_for_cleanup().await?;
            self.rpc.reset().await;
            self.wait_for_cleanup().await
        })
    }
    fn execution_timeout(&self) -> Option<std::time::Duration> {
        Some(self.call_timeout())
    }
    fn policy(&self) -> crate::SessionPolicy {
        crate::SessionPolicy::new(self.context_limit)
    }
    fn name(&self) -> &'static str {
        "codex-app-server"
    }
    fn model(&self) -> &str {
        &self.model
    }
    fn invalidate_configuration(&self) -> crate::BackendFuture<'_, ()> {
        Box::pin(async move {
            self.rpc.reset().await;
            Ok(())
        })
    }
    fn check_configuration(&self) -> Result<()> {
        self.rpc.binary.check_identity()
    }
    fn check_cli_version(&self) -> crate::BackendFuture<'_, ()> {
        Box::pin(async move {
            let _ = self.ensure_version_probed().await;
            Ok(())
        })
    }
    fn configuration_summary(&self) -> Option<String> {
        Some(format!(
            "{}；超时 {}s",
            environment_summary(&self.rpc.binary),
            self.turn_timeout.as_secs()
        ))
    }
    fn identity(&self) -> String {
        self.identity.clone()
    }
    fn close<'a>(&'a self, handle: &'a str) -> crate::BackendFuture<'a, ()> {
        Box::pin(self.archive_conversation(handle))
    }
}

fn event_matches_turn(params: &Value, turn_id: &str) -> bool {
    find_string(params, &["turnId"]).as_deref() == Some(turn_id)
        || find_string(params, &["turn", "id"]).as_deref() == Some(turn_id)
}

fn event_matches_thread(params: &Value, thread_id: &str) -> bool {
    find_string(params, &["threadId"]).as_deref() == Some(thread_id)
        || find_string(params, &["thread", "id"]).as_deref() == Some(thread_id)
}

fn is_thread_closing_error(error: &Error, thread_id: &str) -> bool {
    let Error::AppServer(message) = error else {
        return false;
    };
    message.contains(&format!("thread {thread_id} is closing"))
        && message.contains("retry thread/resume")
}

async fn wait_for_thread_closed(
    mut events: broadcast::Receiver<Arc<Value>>,
    thread_id: &str,
    limit: Duration,
) -> Result<bool> {
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        let next = tokio::time::timeout_at(deadline, events.recv()).await;
        let event = match next {
            Ok(Ok(event)) => event,
            Ok(Err(broadcast::error::RecvError::Closed)) => {
                return Err(Error::AppServer(
                    "app-server stdout closed while unloading base thread".into(),
                ));
            }
            Ok(Err(broadcast::error::RecvError::Lagged(count))) => {
                tracing::debug!(
                    %thread_id,
                    missed = count,
                    "broadcast lagged while waiting for Codex thread/closed; proceeding to thread/resume"
                );
                return Ok(false);
            }
            Err(_) => {
                tracing::warn!(
                    %thread_id,
                    timeout_ms = limit.as_millis(),
                    "timed out waiting for Codex thread/closed; proceeding to thread/resume"
                );
                return Ok(false);
            }
        };
        let method = event.get("method").and_then(Value::as_str).unwrap_or("");
        if method == "nekos/eof" {
            return Err(Error::AppServer(
                "app-server stdout closed while unloading base thread".into(),
            ));
        }
        if method == "thread/closed"
            && event_matches_thread(event.get("params").unwrap_or(&Value::Null), thread_id)
        {
            return Ok(true);
        }
    }
}

#[cfg(test)]
#[path = "codex_app_server_tests.rs"]
mod tests;
