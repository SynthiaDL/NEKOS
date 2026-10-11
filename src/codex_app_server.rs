use crate::llm::ConversationContinuation;
use crate::llm::{StructuredClient, StructuredRequest};
use crate::role_client::CorrectorOutput;
use crate::wire_schema::{AuditWire, VerificationWire};
use std::pin::Pin;
use std::{
    future::Future,
    path::PathBuf,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use schemars::{JsonSchema, schema_for};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, Command},
    sync::{Mutex, broadcast},
};

use crate::{
    Error, Result,
    llm::{ModelMetrics, ModelOutput},
    role_client::{CorrectorClient, CorrectorScope},
    runtime_types::{AuditResult, Usage, VerificationResult},
    storage::Storage,
};

use crate::conversation::{economic_period, estimate_clean_tokens, should_rotate};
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
const CANONICAL_SYNC_FORMAT_VERSION: &str = "canonical-sync-v3";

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
    child: Mutex<Child>,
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

    async fn reset(&self) {
        let mut process = self.process.lock().await;
        if let Some(old) = process.take() {
            let _ = old.child.lock().await.kill().await;
        }
    }

    async fn process(&self) -> Result<Arc<Process>> {
        let mut slot = self.process.lock().await;
        if let Some(process) = slot.as_ref() {
            return Ok(Arc::clone(process));
        }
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
        let process = Arc::new(Process {
            stdin: Arc::new(Mutex::new(stdin)),
            events: events.clone(),
            child: Mutex::new(child),
        });
        let approval_stdin = Arc::clone(&process.stdin);
        tokio::spawn(async move {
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
                        let _ = events.send(value);
                    }
                    Err(error) => tracing::warn!(%error, "ignored malformed app-server JSON line"),
                }
            }
            let _ = events.send(json!({"method":"nekos/eof"}));
        });
        *slot = Some(Arc::clone(&process));
        drop(slot);
        self.request_on(&process, "initialize", json!({
            "clientInfo": {"name": "nekos", "title": "NEKOS", "version": env!("CARGO_PKG_VERSION")},
            "capabilities": {"experimentalApi": true}
        })).await?;
        self.notify_on(&process, "initialized", json!({})).await?;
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

use crate::conversation::LaneLocks;

pub struct CodexTransport {
    rpc: Arc<Rpc>,
    model: String,
    effort: String,
    cwd: PathBuf,
}
pub struct CodexAppServerClient {
    storage: Storage,
    transport: CodexTransport,
    lane_locks: LaneLocks,
}

impl CodexAppServerClient {
    pub fn new(storage: Storage, binary: String, model: String, effort: String) -> Result<Self> {
        Ok(Self {
            storage,
            transport: CodexTransport::new(binary, model, effort)?,
            lane_locks: LaneLocks::default(),
        })
    }

    #[allow(clippy::too_many_lines)]
    async fn structured<T: DeserializeOwned + JsonSchema>(
        &self,
        scope: CorrectorScope,
        cache_prefix: &str,
        anchored_history: &str,
        shared_input: &str,
        input: &str,
    ) -> Result<CorrectorOutput<T>> {
        let label = format!("corrector {}", scope.lane);
        bounded(
            &label,
            CALL_TIMEOUT,
            self.structured_inner(scope, cache_prefix, anchored_history, shared_input, input),
        )
        .await
    }

    #[allow(clippy::too_many_lines)]
    async fn structured_inner<T: DeserializeOwned + JsonSchema>(
        &self,
        scope: CorrectorScope,
        cache_prefix: &str,
        anchored_history: &str,
        shared_input: &str,
        input: &str,
    ) -> Result<CorrectorOutput<T>> {
        let lock = self.lane_locks.get(&scope.session_id, &scope.lane).await;
        let _guard = lock.lock().await;
        let started = Instant::now();
        let effort = self.effort_for(&scope).to_owned();
        let fingerprint = self.fingerprint(&scope);
        let mut schema = serde_json::to_value(schema_for!(T))?;
        crate::wire_schema::specialize_audit(&mut schema, &scope.lane);
        crate::model_client::normalize_strict_schema_for_provider(&mut schema);
        // Calibrate the current clean payload's character count against actual cold input
        // tokens. Includes stable instructions/schema, not merely the growing transcript.
        let schema_text = serde_json::to_string(&schema)?;
        let authority_text = scope.authoritative_turn_ids.join(", ");
        let clean_input_chars = [
            self.base_instructions(&scope),
            &scope.developer_instructions,
            cache_prefix,
            anchored_history,
            shared_input,
            input,
            &schema_text,
            &authority_text,
        ]
        .iter()
        .map(|s| s.chars().count() as u64)
        .sum::<u64>()
        .max(1);
        let mut thread = self
            .storage
            .active_corrector_thread(&scope.session_id, &scope.lane)
            .await?;
        let rotate = thread.as_ref().is_some_and(|record| {
            record.fingerprint != fingerprint || should_rotate(record, clean_input_chars)
        });
        if let Some(record) = &thread {
            tracing::info!(lane = %scope.lane, calls = record.usage_calls,
                clean_tokens_estimate = estimate_clean_tokens(record, clean_input_chars),
                growth_tokens = record.ewma_growth_tokens,
                economic_period = economic_period(record, clean_input_chars),
                last_input_tokens = record.last_input_tokens, rotate,
                "Codex thread rotation evaluated (cache price ratio 0.1)");
        }
        if rotate {
            thread = None;
        }
        let cold = thread.is_none();
        let mut record = if let Some(record) = thread {
            self.transport
                .resume_conversation(&record.thread_id)
                .await?;
            record
        } else {
            let developer = &scope.developer_instructions;
            let lane_cwd = self.transport.cwd.join(&fingerprint[..16]);
            std::fs::create_dir_all(&lane_cwd)?;
            let thread_id = self
                .transport
                .start_conversation(self.base_instructions(&scope), developer, &lane_cwd)
                .await?;
            self.storage
                .replace_corrector_thread(
                    &scope.session_id,
                    &scope.lane,
                    &thread_id,
                    &fingerprint,
                    scope.full_context,
                )
                .await?
        };
        self.reconcile(&record, &scope.attempt_id).await?;
        record = self
            .storage
            .active_corrector_thread(&scope.session_id, &scope.lane)
            .await?
            .ok_or_else(|| Error::AppServer("active thread disappeared".into()))?;
        if cold {
            self.storage
                .finish_corrector_sync(record.id, scope.parent_turn_id.as_deref())
                .await?;
            record.last_synced_turn_id = scope.parent_turn_id.clone();
        } else {
            let markers = self
                .storage
                .canonical_markers_after(&scope.session_id, record.last_synced_turn_id.as_deref())
                .await?;
            for (_, marker) in &markers {
                self.transport.inject(&record.thread_id, marker).await?;
            }
            if let Some((turn_id, _)) = markers.last() {
                self.storage
                    .finish_corrector_sync(record.id, Some(turn_id))
                    .await?;
                record.last_synced_turn_id = Some(turn_id.clone());
            }
        }
        self.storage
            .mark_corrector_pending(record.id, &scope.attempt_id)
            .await?;
        record.state = "pending".into();
        let authority = if scope.authoritative_turn_ids.is_empty() {
            "(none)".into()
        } else {
            scope.authoritative_turn_ids.join(", ")
        };
        let incremental_shared = shared_input
            .rfind("## 当前时间")
            .map_or(shared_input, |index| &shared_input[index..]);
        let voice_authority = if shared_input.contains(crate::voice_monitor::INPUT_MARKER) {
            "\nException: Runtime voice classification data has its own independent speech window. Classify every supplied history entry, including entries outside the canonical turn ids above, only for voice_style; do not use them to expand the other audit checks."
        } else {
            ""
        };
        let body = if cold {
            format!(
                "[NEKOS_ATTEMPT request={} attempt={} lane={} parent={} revision={}]\nAuthoritative canonical turn ids: {}{voice_authority}\n\n{}\n\n{}\n\n{}\n\n{}",
                scope.request_id,
                scope.attempt_id,
                scope.lane,
                scope.parent_turn_id.as_deref().unwrap_or("none"),
                scope.context_revision,
                authority,
                cache_prefix,
                anchored_history,
                shared_input,
                input
            )
        } else {
            format!(
                "[NEKOS_ATTEMPT request={} attempt={} lane={} parent={} revision={}]\nFor this call, the only authoritative canonical turn ids are: {}. Ignore older canonical turns outside this set when this lane uses a sliding window.{voice_authority}\n\n{}\n\n{}",
                scope.request_id,
                scope.attempt_id,
                scope.lane,
                scope.parent_turn_id.as_deref().unwrap_or("none"),
                scope.context_revision,
                authority,
                incremental_shared,
                input
            )
        };
        let call = self
            .transport
            .run_turn(&record.thread_id, &body, schema, &effort)
            .await;
        let (value, usage, turn_id) = match call {
            Ok(output) => output,
            Err(error) if matches!(error, Error::AppServer(_)) => {
                self.transport.rpc.reset().await;
                // The failed turn may already have been appended. Restart once, resume the same
                // thread, and append a tombstone; never retry against a forked thread.
                let tombstone = format!(
                    "[NEKOS_NON_CANONICAL_TOMBSTONE attempt={}] The interrupted call may have appended partial input or output. Everything from this attempt is non-canonical.",
                    scope.attempt_id
                );
                let recovered = async {
                    self.transport
                        .resume_conversation(&record.thread_id)
                        .await?;
                    self.transport.inject(&record.thread_id, &tombstone).await?;
                    self.storage.finish_corrector_sync(record.id, None).await
                }
                .await;
                if let Err(recovery_error) = recovered {
                    tracing::warn!(%recovery_error, "deferred ambiguous Codex turn invalidation");
                }
                return Err(error);
            }
            Err(error) => return Err(error),
        };
        self.storage
            .update_corrector_usage(record.id, &usage, cold, clean_input_chars)
            .await?;
        Ok(ModelOutput {
            value,
            usage,
            metrics: ModelMetrics {
                duration_ms: started.elapsed().as_millis() as u64,
                request_attempts: 1,
                retry_wait_ms: 0,
            },
            context: Some(ConversationContinuation {
                thread_id: record.thread_id,
                turn_id,
            }),
        })
    }

    #[allow(clippy::unused_self)]
    fn base_instructions<'a>(&'a self, scope: &'a CorrectorScope) -> &'a str {
        &scope.base_instructions
    }

    fn effort_for<'a>(&'a self, scope: &CorrectorScope) -> &'a str {
        let _ = scope;
        &self.transport.effort
    }

    fn fingerprint(&self, scope: &CorrectorScope) -> String {
        let mut hash = Sha256::new();
        for value in [
            scope.config_fingerprint.as_str(),
            self.transport.model.as_str(),
            self.effort_for(scope),
            self.base_instructions(scope),
            scope.developer_instructions.as_str(),
            ZERO_TOOL_POLICY_VERSION,
            CANONICAL_SYNC_FORMAT_VERSION,
        ] {
            hash.update(value.as_bytes());
            hash.update([0]);
        }
        format!("{:x}", hash.finalize())
    }

    async fn reconcile(
        &self,
        record: &crate::runtime_types::CorrectorThread,
        attempt_id: &str,
    ) -> Result<()> {
        match record.state.as_str() {
            "needs_commit_sync" => {
                let turn_id = record
                    .pending_turn_id
                    .as_deref()
                    .ok_or_else(|| Error::AppServer("commit sync has no turn id".into()))?;
                let marker = self.storage.canonical_turn_marker(turn_id).await?;
                self.transport.inject(&record.thread_id, &marker).await?;
                self.storage
                    .finish_corrector_sync(record.id, Some(turn_id))
                    .await
            }
            "pending" if record.pending_attempt_id.as_deref() == Some(attempt_id) => Ok(()),
            "needs_invalidation" | "pending" => {
                let marker = format!(
                    "[NEKOS_NON_CANONICAL_TOMBSTONE attempt={}] All candidate inputs and model outputs for this attempt are non-canonical. Never use them as story history.",
                    record.pending_attempt_id.as_deref().unwrap_or("unknown")
                );
                self.transport.inject(&record.thread_id, &marker).await?;
                self.storage.finish_corrector_sync(record.id, None).await
            }
            _ => Ok(()),
        }
    }
}

fn event_matches_turn(params: &Value, turn_id: &str) -> bool {
    find_string(params, &["turnId"]).as_deref() == Some(turn_id)
        || find_string(params, &["turn", "id"]).as_deref() == Some(turn_id)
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

impl CorrectorClient for CodexAppServerClient {
    fn model_name(&self) -> &str {
        &self.transport.model
    }
    fn backend_name(&self) -> &'static str {
        "codex-app-server"
    }
    fn serializes_session_attempts(&self) -> bool {
        true
    }

    async fn sync_committed_attempt(&self, attempt_id: &str) -> Result<()> {
        for record in self
            .storage
            .corrector_threads_for_attempt(attempt_id)
            .await?
        {
            self.transport
                .resume_conversation(&record.thread_id)
                .await?;
            self.reconcile(&record, attempt_id).await?;
        }
        Ok(())
    }

    async fn audit_scoped(
        &self,
        scope: CorrectorScope,
        a: &str,
        b: &str,
        c: &str,
        d: &str,
        _: &str,
    ) -> Result<CorrectorOutput<AuditResult>> {
        self.structured::<AuditWire>(scope, a, b, c, d)
            .await
            .map(|out| ModelOutput {
                value: out.value.into(),
                usage: out.usage,
                metrics: out.metrics,
                context: out.context,
            })
    }
    async fn verify_scoped(
        &self,
        scope: CorrectorScope,
        a: &str,
        b: &str,
        c: &str,
        d: &str,
        _: &str,
    ) -> Result<CorrectorOutput<VerificationResult>> {
        self.structured::<VerificationWire>(scope, a, b, c, d)
            .await
            .map(|out| ModelOutput {
                value: out.value.into(),
                usage: out.usage,
                metrics: out.metrics,
                context: out.context,
            })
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
        })
    }
    pub fn model_name(&self) -> &str {
        &self.model
    }
    pub(crate) async fn complete_request(
        &self,
        request: &crate::llm::StructuredRequest,
    ) -> Result<ModelOutput<Value>> {
        request.options.validate()?;
        if request.options.max_output_tokens.is_some() {
            return Err(crate::llm::CallOptions::unsupported(
                "codex-app-server",
                "max_output_tokens",
            ));
        }
        if request.options.cache_key.is_some() {
            return Err(crate::llm::CallOptions::unsupported(
                "codex-app-server",
                "cache_key",
            ));
        }
        if request.options.thinking_enabled == Some(false) {
            return Err(crate::llm::CallOptions::unsupported(
                "codex-app-server",
                "thinking_enabled=false",
            ));
        }
        bounded(
            &format!("structured call {}", request.name),
            CALL_TIMEOUT,
            self.complete_request_inner(request),
        )
        .await
    }
    async fn complete_request_inner(
        &self,
        request: &crate::llm::StructuredRequest,
    ) -> Result<ModelOutput<Value>> {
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
        crate::model_client::normalize_strict_schema_for_provider(&mut schema);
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
                duration_ms: started.elapsed().as_millis() as u64,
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
    pub(crate) async fn inject(&self, thread_id: &str, text: &str) -> Result<()> {
        self.rpc
            .request(
                "thread/inject_items",
                json!({
                    "threadId": thread_id,
                    "items": [{
                        "type":"message", "role":"user",
                        "content":[{"type":"input_text", "text":text}]
                    }]
                }),
            )
            .await
            .map(|_| ())
    }
}

impl StructuredClient for CodexTransport {
    fn model_name(&self) -> &str {
        self.model_name()
    }
    fn backend_name(&self) -> &'static str {
        "codex-app-server"
    }
    fn complete<'a>(
        &'a self,
        r: &'a StructuredRequest,
    ) -> Pin<Box<dyn Future<Output = Result<ModelOutput<Value>>> + Send + 'a>> {
        Box::pin(self.complete_request(r))
    }
}

#[cfg(test)]
mod tests {
    use super::{CodexTransport, bounded};
    use crate::conversation::HARD_INPUT_LIMIT;
    use serde_json::{Value, json};
    use std::time::Duration;
    use tokio::sync::broadcast;

    #[tokio::test]
    async fn pending_rpc_has_a_deadline() {
        let result: crate::Result<()> =
            bounded("test RPC", Duration::from_millis(5), std::future::pending()).await;
        assert!(matches!(result, Err(crate::Error::RequestTimeout(_))));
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
            assert!(matches!(result, Err(crate::Error::RequestTimeout(_))));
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
            Err(crate::Error::RequestTimeout(_))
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
            Err(crate::Error::Incomplete(_))
        ));
    }
    use super::{app_server_command, should_rotate, turn_failure_detail, zero_tool_config};
    use crate::{
        model_client::normalize_strict_schema_for_provider, runtime_types::CorrectorThread,
    };

    fn record() -> CorrectorThread {
        CorrectorThread {
            id: 1,
            session_id: "s".into(),
            lane: "audit:x".into(),
            thread_id: "t".into(),
            fingerprint: "f".into(),
            full_context: false,
            last_synced_turn_id: None,
            state: "clean".into(),
            pending_attempt_id: None,
            pending_turn_id: None,
            cold_seed_tokens: 10_000,
            last_input_tokens: 8_000,
            last_cached_input_tokens: 7_000,
            last_cache_write_input_tokens: 0,
            ewma_new_tokens: 1_000,
            usage_calls: 2,
            seed_input_chars: 10_000,
            ewma_growth_tokens: 1_000,
        }
    }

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
    fn audit_lane_schemas_keep_only_meaningful_fields() {
        for lane in [
            "continuity_reality",
            "provenance_authority",
            "stable_character",
            "response_selection_drift",
            "conditional_performance",
            "interaction_continuity",
        ] {
            let mut schema = serde_json::to_value(schemars::schema_for!(super::AuditWire)).unwrap();
            crate::wire_schema::specialize_audit(&mut schema, &format!("audit:{lane}:plan1"));
            normalize_strict_schema_for_provider(&mut schema);
            let props = schema["properties"].as_object().unwrap();
            assert_eq!(
                props.contains_key("elapsed_minutes"),
                lane == "continuity_reality"
            );
            assert_eq!(
                props.contains_key("voice_style"),
                lane == "stable_character"
            );
            assert!(props.contains_key("requires_revision") && props.contains_key("review"));
            let required = schema["required"].as_array().unwrap();
            assert_eq!(required.len(), props.len());
            assert!(
                props
                    .keys()
                    .all(|key| required.contains(&serde_json::json!(key)))
            );
            assert_eq!(schema["additionalProperties"], false);
            let mut payload = serde_json::json!({"requires_revision": false, "review": "pass"});
            if lane == "continuity_reality" {
                payload["elapsed_minutes"] = 2.into();
            }
            let decoded: super::AuditWire = serde_json::from_value(payload).unwrap();
            assert_eq!(
                decoded.elapsed_minutes,
                (lane == "continuity_reality").then_some(2)
            );
        }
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

    #[test]
    fn economic_cycle_applies_to_full_and_window_context() {
        let mut value = record();
        value.cold_seed_tokens = 40_000;
        value.ewma_growth_tokens = 6_000;
        value.last_input_tokens = 100_000;
        assert_eq!(super::economic_period(&value, 10_000), Some(10));
        for full in [true, false] {
            value.full_context = full;
            value.usage_calls = 9;
            assert!(!should_rotate(&value, 10_000));
            value.usage_calls = 10;
            assert!(should_rotate(&value, 10_000));
            // The current clean input grows to 80K; do not reuse the old 40K estimate.
            assert_eq!(super::estimate_clean_tokens(&value, 20_000), 80_000);
            assert!(!should_rotate(&value, 20_000));
            // A shrunken sliding window instead makes a rebuild worthwhile sooner.
            assert!(should_rotate(&value, 5_000));
        }
        value.last_cached_input_tokens = 0;
        value.ewma_new_tokens = 100_000;
        value.usage_calls = 2;
        assert!(!should_rotate(&value, 10_000));
    }

    #[test]
    fn rotation_handles_legacy_and_no_growth() {
        let mut value = record();
        value.seed_input_chars = 0;
        assert!(should_rotate(&value, 10_000));
        value = record();
        value.ewma_growth_tokens = 0;
        assert!(!should_rotate(&value, 10_000));
        value.ewma_growth_tokens = 20_000;
        assert_eq!(super::economic_period(&value, 10_000), Some(2));
    }

    #[test]
    fn hard_limit_overrides_economics_for_both_context_modes() {
        let mut value = record();
        value.last_input_tokens = HARD_INPUT_LIMIT;
        assert!(should_rotate(&value, 10_000));
        value.full_context = true;
        assert!(should_rotate(&value, 10_000));
    }
}
