use crate::inference::types::{StructuredClient, StructuredRequest};
use crate::inference::{Error, Result};
use std::{
    future::Future,
    path::PathBuf,
    pin::Pin,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, Command},
    sync::{Mutex, broadcast},
};

use crate::{
    contracts::Usage,
    inference::types::{ModelMetrics, ModelOutput},
};

const RPC_TIMEOUT: Duration = Duration::from_secs(30);
const TURN_TIMEOUT: Duration = Duration::from_secs(120);
const CALL_TIMEOUT: Duration = Duration::from_secs(180);
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(5);
const USAGE_GRACE: Duration = Duration::from_secs(2);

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
const ZERO_TOOL_POLICY_VERSION: &str = "zero-tools-v4-no-host-context";

fn zero_tool_config() -> Value {
    json!({
        // Dedicated inference threads receive their context from NEKOS prompts.
        "include_collaboration_mode_instructions": false,
        "include_permissions_instructions": false,
        "include_environment_context": false,
        "include_apps_instructions": false,
        "web_search": "disabled",
        "tools": { "view_image": false },
        "agents": { "enabled": false },
        "apps": { "_default": { "enabled": false } },
        "skills": { "include_instructions": false },
        "orchestrator_skills": { "enabled": false, "include_instructions": false },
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

struct Process {
    stdin: Arc<Mutex<ChildStdin>>,
    events: broadcast::Sender<Value>,
    child: Mutex<Option<Child>>,
    reader: tokio::task::JoinHandle<()>,
}

impl Process {
    async fn is_running(&self) -> Result<bool> {
        let mut child = self.child.lock().await;
        match child.as_mut() {
            Some(child) => Ok(child.try_wait()?.is_none()),
            None => Ok(false),
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.reader.abort();
        if let Some(mut child) = self.child.get_mut().take() {
            // Signal synchronously even if the runtime is shutting down. When it
            // is still running, also wait for process exit to reap the child.
            if let Err(error) = child.start_kill() {
                tracing::warn!(%error, "app-server process cleanup failed");
            }
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                runtime.spawn(async move {
                    match tokio::time::timeout(CLEANUP_TIMEOUT, child.wait()).await {
                        Ok(Ok(_)) => {}
                        Ok(Err(error)) => tracing::warn!(%error, "app-server wait failed"),
                        Err(_) => tracing::warn!("app-server cleanup deadline elapsed"),
                    }
                });
            }
        }
    }
}

struct Rpc {
    binary: String,
    next_id: AtomicU64,
    process: Mutex<Option<Arc<Process>>>,
}

impl Rpc {
    fn new(binary: String) -> Self {
        Self {
            binary,
            next_id: AtomicU64::new(1),
            process: Mutex::new(None),
        }
    }

    async fn process(&self) -> Result<Arc<Process>> {
        let mut slot = self.process.lock().await;
        if let Some(process) = slot.as_ref()
            && process.is_running().await?
        {
            return Ok(Arc::clone(process));
        }
        *slot = None;
        let mut child = app_server_command(&self.binary).spawn()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| Error::AppServer("missing stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error::AppServer("missing stdout".into()))?;
        let (events, _) = broadcast::channel(2048);
        let stdin = Arc::new(Mutex::new(stdin));
        let approval_stdin = Arc::clone(&stdin);
        let reader_events = events.clone();
        let reader = tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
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
                            let _ = write_json(
                                &approval_stdin,
                                &json!({"jsonrpc":"2.0", "id":id, "result":result}),
                            )
                            .await;
                        }
                        let _ = reader_events.send(value);
                    }
                    Err(error) => tracing::warn!(%error, "ignored malformed app-server JSON line"),
                }
            }
            let _ = reader_events.send(json!({"method":"nekos/eof"}));
        });
        let process = Arc::new(Process {
            stdin,
            events,
            child: Mutex::new(Some(child)),
            reader,
        });
        self.request_on(&process, "initialize", json!({
            "clientInfo": {"name": "nekos", "title": "NEKOS", "version": env!("CARGO_PKG_VERSION")},
            "capabilities": {"experimentalApi": true}
        })).await?;
        self.notify_on(&process, "initialized", json!({})).await?;
        // Keep the initialization lock until the peer is ready. Cancellation or
        // failure drops this unpublished process, leaving the slot empty.
        *slot = Some(Arc::clone(&process));
        Ok(process)
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let process = self.process().await?;
        self.request_on(&process, method, params).await
    }

    async fn request_on(
        &self,
        process: &Arc<Process>,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        let limit = if matches!(method, "thread/archive" | "turn/interrupt") {
            CLEANUP_TIMEOUT
        } else {
            RPC_TIMEOUT
        };
        bounded(
            method,
            limit,
            self.request_on_inner(process, method, params),
        )
        .await
    }

    async fn request_on_inner(
        &self,
        process: &Arc<Process>,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        tracing::info!(rpc_method = method, "Codex RPC started");
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut receiver = process.events.subscribe();
        write_json(
            &process.stdin,
            &json!({"jsonrpc":"2.0", "id":id, "method":method, "params":params}),
        )
        .await?;
        loop {
            let value = receiver
                .recv()
                .await
                .map_err(|_| Error::AppServer("app-server stdout closed".into()))?;
            if value.get("method").and_then(Value::as_str) == Some("nekos/eof") {
                return Err(Error::AppServer("app-server stdout closed".into()));
            }
            if value.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(error) = value.get("error") {
                    return Err(Error::AppServer(error.to_string()));
                }
                tracing::info!(rpc_method = method, "Codex RPC completed");
                return Ok(value.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }

    async fn notify_on(&self, process: &Arc<Process>, method: &str, params: Value) -> Result<()> {
        write_json(
            &process.stdin,
            &json!({"jsonrpc":"2.0", "method":method, "params":params}),
        )
        .await
    }
}

fn app_server_command(binary: &str) -> Command {
    let mut command = Command::new(binary);
    command
        .arg("app-server")
        // dotenv may load OPENAI_API_KEY for an independently configured
        // OpenAI backend. Codex app-server must instead use `codex login`
        // or CODEX_ACCESS_TOKEN, so do not let that unrelated key override
        // its persisted authentication.
        .env_remove("OPENAI_API_KEY")
        // This is a dedicated inference process. Do not let user-level Codex
        // configuration expose MCP servers or connected apps before a NEKOS
        // thread applies its own zero-tool configuration.
        .arg("-c")
        .arg("mcp_servers={}")
        .arg("-c")
        .arg("apps._default.enabled=false")
        .arg("--listen")
        .arg("stdio://")
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    command
}

async fn write_json(stdin: &Mutex<ChildStdin>, value: &Value) -> Result<()> {
    bounded("stdio write", RPC_TIMEOUT, write_json_inner(stdin, value)).await
}

async fn write_json_inner(stdin: &Mutex<ChildStdin>, value: &Value) -> Result<()> {
    let mut stdin = stdin.lock().await;
    stdin
        .write_all(serde_json::to_string(value)?.as_bytes())
        .await?;
    stdin.write_all(b"\n").await?;
    stdin.flush().await?;
    Ok(())
}

#[derive(Clone)]
pub struct CodexTransport {
    rpc: Arc<Rpc>,
    model: String,
    effort: String,
    cwd: PathBuf,
    cache_read_ratio: f64,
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

impl CodexTransport {
    pub fn new(binary: String, model: String, effort: String) -> Result<Self> {
        let cwd = std::env::temp_dir().join(format!("nekos-codex-{}", std::process::id()));
        std::fs::create_dir_all(&cwd)?;
        Ok(Self {
            rpc: Arc::new(Rpc::new(binary)),
            model,
            effort,
            cwd,
            cache_read_ratio: 0.1,
        })
    }
    pub fn with_cache_read_ratio(mut self, ratio: f64) -> Result<Self> {
        if !ratio.is_finite() || ratio <= 0.0 || ratio >= 1.0 {
            return Err(Error::InvalidConfiguration(
                "Codex cache read ratio must be between 0 and 1".into(),
            ));
        }
        self.cache_read_ratio = ratio;
        Ok(self)
    }
    pub fn model_name(&self) -> &str {
        &self.model
    }
    pub(crate) async fn complete_request(
        &self,
        request: &crate::inference::types::StructuredRequest,
    ) -> Result<ModelOutput<Value>> {
        let request = crate::inference::types::Invocation::new(request.clone()).check()?;
        if request.request().options.max_output_tokens.is_some() {
            return Err(crate::inference::types::CallOptions::unsupported(
                "codex-app-server",
                "max_output_tokens",
            ));
        }
        if request.request().options.cache_key.is_some() {
            return Err(crate::inference::types::CallOptions::unsupported(
                "codex-app-server",
                "cache_key",
            ));
        }
        if request.request().options.thinking_enabled == Some(false) {
            return Err(crate::inference::types::CallOptions::unsupported(
                "codex-app-server",
                "thinking_enabled=false",
            ));
        }
        bounded(
            &format!("structured call {}", request.request().name),
            CALL_TIMEOUT,
            self.complete_request_inner(&request),
        )
        .await
    }
    async fn complete_request_inner(
        &self,
        request: &crate::inference::types::Invocation<crate::inference::types::OptionsChecked>,
    ) -> Result<ModelOutput<Value>> {
        let request = request.request();
        let instructions = &request.instructions;
        let input = request.input.text();
        let started = Instant::now();
        let developer = format!(
            "Return only the structured result. No tools.\n{}",
            request.developer_instructions
        );
        let thread = self
            .start_conversation(instructions, &developer, &self.cwd)
            .await?;
        let mut schema = request.schema.clone();
        crate::inference::backends::http::normalize_strict_schema_for_provider(&mut schema);
        let output = self
            .run_turn(
                &thread,
                &input,
                schema,
                request
                    .options
                    .reasoning_effort
                    .as_deref()
                    .unwrap_or(&self.effort),
            )
            .await;
        if let Err(error) = self.archive_conversation(&thread).await {
            tracing::warn!(%error, "structured thread cleanup failed; thread will not be reused");
        }
        let (value, usage, _) = output?;
        Ok(ModelOutput {
            value,
            usage,
            metrics: ModelMetrics {
                duration_ms: {
                    #[allow(
                        clippy::cast_possible_truncation,
                        reason = "u64 milliseconds span over 584 million years; this measures one operation"
                    )]
                    let millis = started.elapsed().as_millis() as u64;
                    millis
                },
                request_attempts: 1,
                retry_wait_ms: 0,
            },
            context: (),
        })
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
        })).await?;
        find_string(&result, &["thread", "id"])
            .or_else(|| find_string(&result, &["threadId"]))
            .ok_or_else(|| Error::AppServer("thread/start returned no thread id".into()))
    }
    pub(crate) async fn resume_conversation(&self, id: &str) -> Result<()> {
        self.rpc
            .request("thread/resume", json!({"threadId":id}))
            .await
            .map(|_| ())
    }
    pub(crate) async fn archive_conversation(&self, id: &str) -> Result<()> {
        self.rpc
            .request("thread/archive", json!({"threadId":id}))
            .await
            .map(|_| ())
    }
    pub(crate) async fn run_turn<T: DeserializeOwned>(
        &self,
        thread_id: &str,
        text: &str,
        schema: Value,
        effort: &str,
    ) -> Result<(T, Usage, String)> {
        let process = self.rpc.process().await?;
        let events = process.events.subscribe();
        let result = self
            .rpc
            .request_on(
                &process,
                "turn/start",
                json!({
                    "threadId": thread_id, "input": [{"type":"text", "text":text}],
                    "model": self.model, "effort": effort, "outputSchema": schema
                }),
            )
            .await?;
        let turn_id = find_string(&result, &["turn", "id"])
            .or_else(|| find_string(&result, &["turnId"]))
            .ok_or_else(|| Error::AppServer("turn/start returned no turn id".into()))?;
        let result = Self::read_turn(events, thread_id, &turn_id, TURN_TIMEOUT, USAGE_GRACE).await;
        if matches!(result, Err(Error::RequestTimeout(_))) {
            let _ = self
                .rpc
                .request(
                    "turn/interrupt",
                    json!({"threadId":thread_id,"turnId":turn_id}),
                )
                .await;
        }
        result
    }
    async fn read_turn<T: DeserializeOwned>(
        mut events: broadcast::Receiver<Value>,
        thread_id: &str,
        turn_id: &str,
        limit: Duration,
        grace: Duration,
    ) -> Result<(T, Usage, String)> {
        let mut message = None;
        let mut usage = Usage::ZERO;
        let mut usage_seen = false;
        let mut completed = false;
        tracing::info!(%thread_id,%turn_id,"Codex turn started");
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
                    return Ok((serde_json::from_str(message.as_deref().unwrap())?,usage,turn_id.to_owned()));
                }
                Err(_) => {
                    return Err(Error::RequestTimeout(format!("Codex turn {turn_id} (completed={completed}, message={}, usage={usage_seen})",message.is_some())));
                }
            }
                .map_err(|_| Error::AppServer("app-server stdout closed during turn".into()))?;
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
                    usage = parse_usage(
                        params
                            .get("tokenUsage")
                            .and_then(|v| v.get("last"))
                            .unwrap_or(params),
                    );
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
                        return Err(Error::Incomplete(format!(
                            "Codex turn status={status}{detail}"
                        )));
                    }
                    completed = true;
                    completion_deadline = Some((tokio::time::Instant::now() + grace).min(deadline));
                    tracing::info!(%thread_id,%turn_id,usage_seen,message_seen=message.is_some(),"Codex turn completed notification");
                }
                _ => {}
            }
            if completed
                && usage_seen
                && let Some(raw) = message.as_deref()
            {
                return Ok((serde_json::from_str(raw)?, usage, turn_id.to_owned()));
            }
        }
    }
}

impl StructuredClient for CodexTransport {
    fn backend_adapter(&self) -> Option<std::sync::Arc<dyn crate::inference::Backend>> {
        Some(std::sync::Arc::new(self.clone()))
    }
    fn cache_identity(&self) -> Option<String> {
        Some(crate::inference::types::configuration_fingerprint(
            &json!({"binary":self.rpc.binary,"cwd_root":std::env::temp_dir(),"model":self.model,"effort":self.effort,"policy":ZERO_TOOL_POLICY_VERSION,"cache_read_ratio":self.cache_read_ratio}),
        ))
    }
    fn model_name(&self) -> &str {
        self.model_name()
    }
    fn backend_name(&self) -> &'static str {
        "codex-app-server"
    }
    fn complete_native<'a>(
        &'a self,
        request: &'a StructuredRequest,
    ) -> crate::inference::BackendFuture<'a, crate::inference::types::NativeOutput<Value>> {
        crate::inference::complete_unmanaged_native(std::sync::Arc::new(self.clone()), request)
    }
    fn complete<'a>(
        &'a self,
        r: &'a StructuredRequest,
    ) -> Pin<Box<dyn Future<Output = crate::inference::Result<ModelOutput<Value>>> + Send + 'a>>
    {
        if r.logical_context.is_some() {
            crate::inference::complete_unmanaged(std::sync::Arc::new(self.clone()), r)
        } else {
            Box::pin(self.complete_request(r))
        }
    }
}

impl crate::inference::Backend for CodexTransport {
    fn execution_timeout(&self) -> Option<std::time::Duration> {
        Some(CALL_TIMEOUT)
    }
    fn policy(&self) -> crate::inference::SessionPolicy {
        let mut p = crate::inference::SessionPolicy::for_backend("codex-app-server");
        p.cache_read_ratio = Some(self.cache_read_ratio);
        p
    }
    fn name(&self) -> &'static str {
        "codex-app-server"
    }
    fn model(&self) -> &str {
        &self.model
    }
    fn identity(&self) -> String {
        StructuredClient::cache_identity(self).unwrap()
    }
    fn generate<'a>(
        &'a self,
        request: &'a crate::inference::types::Invocation<crate::inference::types::OptionsChecked>,
        context: &'a crate::inference::LogicalContext,
        handle: Option<&'a str>,
        events: &'a dyn crate::inference::SessionEvents,
        delivery: &'a crate::inference::Delivery,
    ) -> crate::inference::BackendFuture<'a, crate::inference::BackendResponse> {
        let request = request.request();
        Box::pin(async move {
            delivery.inline_messages()?;
            if context.kind == crate::inference::ContextKind::History {
                return Err(crate::inference::types::CallOptions::unsupported(
                    "codex-app-server",
                    "native history",
                ));
            }
            for (bad, field) in [
                (
                    request.options.max_output_tokens.is_some(),
                    "max_output_tokens",
                ),
                (request.options.cache_key.is_some(), "cache_key"),
                (
                    request.options.thinking_enabled == Some(false),
                    "thinking_enabled=false",
                ),
            ] {
                if bad {
                    return Err(crate::inference::types::CallOptions::unsupported(
                        "codex-app-server",
                        field,
                    ));
                }
            }
            let started = Instant::now();
            let thread = if let Some(h) = handle {
                self.resume_conversation(h).await?;
                h.to_owned()
            } else {
                let h = self
                    .start_conversation(
                        &request.instructions,
                        &format!(
                            "Return only the structured result. No tools.\n{}",
                            request.developer_instructions
                        ),
                        &self.cwd,
                    )
                    .await?;
                events.initialized(&h).await?;
                h
            };
            let mut schema = request.schema.clone();
            crate::inference::backends::http::normalize_strict_schema_for_provider(&mut schema);
            let (value, usage, _) = bounded(
                "scoped inference",
                CALL_TIMEOUT,
                self.run_turn::<Value>(
                    &thread,
                    &context.wire_input(),
                    schema,
                    request
                        .options
                        .reasoning_effort
                        .as_deref()
                        .unwrap_or(&self.effort),
                ),
            )
            .await?;
            Ok(crate::inference::BackendResponse {
                physical_input_tokens: None,
                output: ModelOutput {
                    value,
                    usage,
                    metrics: ModelMetrics {
                        duration_ms: {
                            #[allow(
                                clippy::cast_possible_truncation,
                                reason = "u64 milliseconds span over 584 million years; this measures one operation"
                            )]
                            let millis = started.elapsed().as_millis() as u64;
                            millis
                        },
                        request_attempts: 1,
                        retry_wait_ms: 0,
                    },
                    context: (),
                },
                response: None,
                handle: Some(thread),
            })
        })
    }
    fn close<'a>(&'a self, handle: &'a str) -> crate::inference::BackendFuture<'a, ()> {
        Box::pin(self.archive_conversation(handle))
    }
}

fn event_matches_turn(params: &Value, turn_id: &str) -> bool {
    find_string(params, &["turnId"]).as_deref() == Some(turn_id)
        || find_string(params, &["turn", "id"]).as_deref() == Some(turn_id)
}

#[cfg(test)]
mod tests {
    use super::{CodexTransport, bounded};
    use serde_json::{Value, json};
    use std::time::Duration;
    use tokio::sync::broadcast;

    #[tokio::test]
    async fn pending_rpc_has_a_deadline() {
        let result: crate::inference::Result<()> =
            bounded("test RPC", Duration::from_millis(5), std::future::pending()).await;
        assert!(matches!(
            result,
            Err(crate::inference::Error::RequestTimeout(_))
        ));
    }

    fn event_channel(
        completed: bool,
        usage: bool,
        message: bool,
    ) -> (broadcast::Sender<Value>, broadcast::Receiver<Value>) {
        let (tx, rx) = broadcast::channel(16);
        if message {
            tx.send(json!({"method":"item/completed","params":{"turnId":"t","item":{"type":"agentMessage","text":"{\"ok\":true}"}}})).unwrap();
        }
        if completed {
            tx.send(json!({"method":"turn/completed","params":{"turn":{"id":"t","status":"completed"}}})).unwrap();
        }
        if usage {
            tx.send(json!({"method":"thread/tokenUsage/updated","params":{"turnId":"t","tokenUsage":{"last":{"inputTokens":10,"outputTokens":3}}}})).unwrap();
        }
        (tx, rx)
    }

    #[tokio::test]
    async fn completed_message_does_not_require_usage_notification() {
        for usage in [false, true] {
            let (_tx, rx) = event_channel(true, usage, true);
            let (value, _, id) = CodexTransport::read_turn::<Value>(
                rx,
                "thread",
                "t",
                Duration::from_millis(100),
                Duration::from_millis(5),
            )
            .await
            .unwrap();
            assert_eq!(value["ok"], true);
            assert_eq!(id, "t");
        }
    }

    #[tokio::test]
    async fn missing_completion_or_body_times_out_instead_of_succeeding() {
        for (completed, message) in [(false, true), (true, false), (false, false)] {
            let (_tx, rx) = event_channel(completed, false, message);
            let result = CodexTransport::read_turn::<Value>(
                rx,
                "thread",
                "t",
                Duration::from_millis(15),
                Duration::from_millis(5),
            )
            .await;
            assert!(matches!(
                result,
                Err(crate::inference::Error::RequestTimeout(_))
            ));
        }
    }

    #[tokio::test]
    async fn unrelated_events_do_not_reset_the_deadline() {
        let (tx, rx) = event_channel(false, false, false);
        for _ in 0..8 {
            tx.send(json!({"method":"turn/completed","params":{"turn":{"id":"other","status":"completed"}}})).unwrap();
        }
        assert!(matches!(
            CodexTransport::read_turn::<Value>(
                rx,
                "thread",
                "t",
                Duration::from_millis(5),
                Duration::from_millis(2)
            )
            .await,
            Err(crate::inference::Error::RequestTimeout(_))
        ));
    }

    #[tokio::test]
    async fn explicit_failed_completion_is_not_accepted_as_missing_usage() {
        let (tx, rx) = event_channel(false, false, true);
        tx.send(json!({"method":"turn/completed","params":{"turn":{"id":"t","status":"failed"}}}))
            .unwrap();
        assert!(matches!(
            CodexTransport::read_turn::<Value>(
                rx,
                "thread",
                "t",
                Duration::from_millis(20),
                Duration::from_millis(5)
            )
            .await,
            Err(crate::inference::Error::Incomplete(_))
        ));
    }
    use super::{app_server_command, turn_failure_detail, zero_tool_config};

    #[test]
    fn zero_tool_policy_disables_all_tool_sources() {
        let config = zero_tool_config();
        assert_eq!(
            config.pointer("/web_search"),
            Some(&serde_json::json!("disabled"))
        );
        assert_eq!(
            config.pointer("/tools/view_image"),
            Some(&serde_json::json!(false))
        );
        assert_eq!(
            config.pointer("/agents/enabled"),
            Some(&serde_json::json!(false))
        );
        assert_eq!(
            config.pointer("/apps/_default/enabled"),
            Some(&serde_json::json!(false))
        );
        assert_eq!(
            config.pointer("/skills/include_instructions"),
            Some(&serde_json::json!(false))
        );
        assert_eq!(
            config.pointer("/orchestrator_skills/include_instructions"),
            Some(&serde_json::json!(false))
        );
        assert_eq!(config.pointer("/mcp_servers"), Some(&serde_json::json!({})));
        assert!(
            config["features"]
                .as_object()
                .is_some_and(|features| features.values().all(|enabled| enabled == false))
        );
    }

    #[test]
    fn app_server_uses_codex_auth_instead_of_openai_backend_key() {
        let command = app_server_command("codex");
        assert!(command.as_std().get_envs().any(|(key, value)| {
            key == std::ffi::OsStr::new("OPENAI_API_KEY") && value.is_none()
        }));
    }

    #[test]
    fn failed_turn_includes_app_server_error_message() {
        let params = serde_json::json!({
            "turn": {"error": {"message": "invalid_json_schema: missing known_by"}}
        });
        assert_eq!(
            turn_failure_detail(&params),
            ": invalid_json_schema: missing known_by"
        );
    }
}
