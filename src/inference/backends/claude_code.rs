use crate::inference::types::{StructuredClient, StructuredRequest};
use crate::inference::{Error, Result};
use std::pin::Pin;
// Subscription-backed Claude Code structured inference.
use crate::{
    contracts::Usage,
    inference::types::{ModelContent, ModelMetrics, ModelOutput},
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    future::Future,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::Mutex,
};

const BACKEND: &str = "claude-code";
const OUTPUT_PROTOCOL: &str = "Return the schema fields through StructuredOutput. Instructions to avoid tools exclude this required structured return channel. Never use workspace or external tools.";
const TURN_TIMEOUT: Duration = Duration::from_secs(120);
const CALL_TIMEOUT: Duration = Duration::from_secs(180);
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(5);
const HISTORY_CONTINUATION_PROTOCOL: &str = "## NEKOS reference conversation protocol\n\
    This is an in-context reference-data protocol, not a workspace task. \
    Do not create files, run commands, or call tools to maintain this history. \
    The only tool to call is StructuredOutput, using the supplied response schema. \
    Maintain an indexed NEKOS reference history, separate from the CLI transcript. \
    NEKOS_WRITER_HISTORY_SYNC is authoritative: retain exactly its first retain_messages entries, \
    discard all later entries, and append the indexed NEKOS_HISTORY messages supplied with it. \
    Discarded entries and all obsolete call directions are non-canonical, even if still visible in the CLI transcript. \
    Only the resulting reference history and NEKOS_CURRENT_INPUT may supply task context. \
    After each successful response, tentatively append the current input as one user entry and your returned structured JSON as one model entry. \
    These two entries are candidates, not committed facts; the next sync can replace them with authoritative committed history. \
    Follow only the latest current input's task and revision directions.";

#[derive(Clone)]
pub struct ClaudeTransport {
    binary: String,
    model: String,
    effort: String,
    root: PathBuf,
    workers: crate::inference::backends::cli::Workers<Worker>,
    rotation_input_limit: u64,
    authenticated: std::sync::Arc<tokio::sync::OnceCell<()>>,
}
// A worker is removed from its slot while a turn is running. Cancellation
// drops it (kill_on_drop), so a partially consumed stream is never reused.
struct Worker {
    child: Child,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    conversation_id: String,
    signature: String,
    diagnostics: tokio::task::JoinHandle<()>,
    diagnostic_tail: std::sync::Arc<std::sync::Mutex<String>>,
    reference_history: Option<Vec<ModelContent>>,
    last_input_tokens: u64,
    resolved_model: Option<String>,
    system_file: PathBuf,
    directory: std::sync::Arc<crate::inference::backends::cli::WorkingDirectory>,
}

impl crate::inference::backends::cli::ConversationWorker for Worker {
    fn conversation_id(&self) -> &str {
        &self.conversation_id
    }
}
fn history_sync_input(
    history: &[ModelContent],
    previous: &[ModelContent],
    input: &str,
) -> Result<String> {
    crate::inference::backends::cli::history_sync_input(history, previous, input, "Claude Code")
}
fn validate_effort(effort: &str) -> Result<()> {
    crate::inference::backends::cli::validate_effort(effort, "Claude Code")
}
fn validate_schema(value: &Value, schema: &Value) -> Result<()> {
    crate::inference::backends::cli::validate_schema(value, schema, "Claude Code")
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.diagnostics.abort();
        crate::inference::backends::cli::remove_file(
            self.system_file.clone(),
            self.directory.clone(),
        );
    }
}

fn parse_usage(v: &Value) -> Usage {
    let get = |key| v.get(key).and_then(Value::as_u64).unwrap_or(0);
    let cached = get("cache_read_input_tokens");
    let written = get("cache_creation_input_tokens");
    let input = get("input_tokens")
        .saturating_add(cached)
        .saturating_add(written);
    let output = get("output_tokens");
    let reasoning = v
        .pointer("/output_tokens_details/thinking_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    Usage {
        input_tokens: input,
        cached_input_tokens: cached,
        cache_write_input_tokens: written,
        output_tokens: output,
        // Missing thinking details are not treated as a known visible count.
        visible_output_tokens: if v
            .pointer("/output_tokens_details/thinking_tokens")
            .is_some()
        {
            output.saturating_sub(reasoning)
        } else {
            0
        },
        reasoning_tokens: reasoning,
        total_tokens: input.saturating_add(output),
    }
}

/// Remove alternate authentication and inherited CLI behavior, preserving HOME and
/// `CLAUDE_CONFIG_DIR` so the CLI itself can use the user's cached login.
fn subscription_command(binary: &str) -> Command {
    let mut command = Command::new(binary);
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy();
        if name.starts_with("ANTHROPIC_")
            || name.starts_with("CLAUDE_CODE_USE_")
            || name.starts_with("CLAUDE_CODE_OAUTH_")
            || name.starts_with("CLAUDE_AGENT_SDK_")
            || matches!(
                name.as_ref(),
                "CLAUDE_CODE_SIMPLE"
                    | "CLAUDE_CODE_SKIP_PROMPT_HISTORY"
                    | "CLAUDE_CODE_RESUME_INTERRUPTED_TURN"
                    | "CLAUDE_CODE_DISABLE_STRUCTURED_OUTPUT"
                    | "CLAUDECODE"
                    | "GEMINI_API_KEY"
                    | "OPENAI_API_KEY"
            )
        {
            command.env_remove(key);
        }
    }
    command.kill_on_drop(true);
    command
}

impl ClaudeTransport {
    pub fn new(
        binary: String,
        model: String,
        effort: String,
        rotation_input_limit: u64,
    ) -> Result<Self> {
        if model.trim().is_empty() || model.starts_with("gpt-") || model.starts_with("gemini-") {
            return Err(Error::InvalidConfiguration(
                "Claude Code requires an explicitly configured Claude model (for example sonnet)"
                    .into(),
            ));
        }
        validate_effort(&effort)?;
        if rotation_input_limit == 0 {
            return Err(Error::InvalidConfiguration(
                "Claude rotation input limit must be positive".into(),
            ));
        }
        let root = std::env::temp_dir().join("nekos-claude-code");
        Ok(Self {
            root,
            binary,
            model,
            effort,
            rotation_input_limit,
            workers: std::sync::Arc::new(Mutex::new(HashMap::new())),
            authenticated: std::sync::Arc::new(tokio::sync::OnceCell::new()),
        })
    }

    pub fn model_name(&self) -> &str {
        &self.model
    }

    async fn authenticate(&self) -> Result<()> {
        self.authenticated.get_or_try_init(|| async {
            let output = tokio::time::timeout(Duration::from_secs(30),
                subscription_command(&self.binary).args(["--safe-mode", "--setting-sources", "", "auth", "status"]).output())
                .await.map_err(|_| Error::RequestTimeout("Claude authentication status".into()))??;
            let status: Value = serde_json::from_slice(&output.stdout)
                .map_err(|_| Error::ClaudeCode("unsupported CLI or authentication status; requires Claude Code 2.1.296+".into()))?;
            if !output.status.success() || status["loggedIn"] != true || status["authMethod"] != "claude.ai" {
                return Err(Error::ClaudeCode("cached claude.ai login required; run claude auth login (API key/provider fallback is disabled)".into()));
            }
            Ok(())
        }).await?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    async fn generate<T: DeserializeOwned, H: crate::inference::sessions::ConversationHooks>(
        &self,
        request: GenerationRequest<'_, H>,
    ) -> Result<Generated<T>> {
        let GenerationRequest {
            cwd,
            instructions,
            input,
            schema,
            conversation,
            hooks,
            effort,
            reference_history,
        } = request;
        self.authenticate().await?;
        let slot = crate::inference::backends::cli::worker_slot(&self.workers, cwd).await;
        let mut slot = slot.lock().await;
        let directory = crate::inference::backends::cli::WorkingDirectory::acquire(cwd).await;
        let signature = crate::inference::types::configuration_fingerprint(&json!([
            instructions,
            schema,
            effort,
            self.rotation_input_limit
        ]));
        // Owning the worker outside the pool makes cancellation kill_on_drop.
        let mut cached = slot.take();
        if let Some(worker) = cached.as_mut()
            && (worker.signature != signature
                || (hooks.is_some() && conversation.is_none())
                || conversation.is_some_and(|id| id != worker.conversation_id)
                || worker.child.try_wait()?.is_some()
                || (hooks.is_none() && worker.last_input_tokens >= self.rotation_input_limit)
                || reference_history.is_some_and(|history| {
                    worker
                        .reference_history
                        .as_ref()
                        .is_none_or(|previous| !history.starts_with(previous))
                }))
        {
            cached = None;
        }
        let sent_input = if let Some(history) = reference_history {
            history_sync_input(
                history,
                cached
                    .as_ref()
                    .and_then(|w| w.reference_history.as_deref())
                    .unwrap_or_default(),
                input,
            )?
        } else {
            input.to_owned()
        };
        let started = Instant::now();
        let mut worker = if let Some(worker) = cached {
            worker
        } else {
            self.spawn_worker(WorkerPreparation {
                cwd,
                instructions,
                schema: &schema,
                conversation,
                effort,
                signature,
                directory,
            })
            .await?
        };
        let id = worker.conversation_id.clone();
        let mut state = CollectionState { initialized: false };
        let read = self.collect_events::<T, H>(EventCollection {
            worker: &mut worker,
            state: &mut state,
            sent_input: &sent_input,
            schema: &schema,
            conversation,
            hooks,
        });
        let mut outcome = tokio::time::timeout(TURN_TIMEOUT, read)
            .await
            .unwrap_or_else(|_| {
                Err(Error::RequestTimeout(
                    "Claude Code turn after 120 seconds".into(),
                ))
            });
        if outcome.is_err() {
            let _ = tokio::time::timeout(CLEANUP_TIMEOUT, worker.child.kill()).await;
            if let Some(hooks) = hooks {
                hooks.failed().await?;
            }
            let _ = tokio::time::timeout(CLEANUP_TIMEOUT, &mut worker.diagnostics).await;
            let detail = worker.diagnostic_tail.lock().unwrap().clone();
            if !state.initialized
                && conversation.is_some_and(|id| missing_conversation(&detail, id))
            {
                return Err(Error::ClaudeConversationMissing(detail));
            }
            if let Err(error) = &outcome {
                tracing::warn!(backend = BACKEND, %error, diagnostic = %detail, "Claude inference failed");
                if !detail.is_empty() && matches!(error, Error::Io(_) | Error::ClaudeCode(_)) {
                    outcome = Err(Error::ClaudeCode(format!("{error}; CLI stderr: {detail}")));
                }
            }
        }
        let (value, usage, raw, physical_usage) = outcome?;
        if let Some(history) = reference_history {
            let mut expected = history.to_vec();
            expected.push(ModelContent::user_text(input));
            expected.push(ModelContent::model_text(serde_json::to_string(&raw)?));
            worker.reference_history = Some(expected);
        }
        tracing::info!(backend = BACKEND, model = %self.model, session_id = %id,
            process_id = worker.child.id(), input_bytes = sent_input.len(),
            elapsed_ms = started.elapsed().as_millis(), "Claude structured result received");
        *slot = Some(worker);
        // Concurrent activity may temporarily grow the pool beyond its idle cap.
        crate::inference::backends::cli::trim_idle_workers(&self.workers).await;
        Ok(Generated {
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
            conversation_id: id,
            physical_usage,
        })
    }

    pub(crate) async fn complete_request(
        &self,
        request: &StructuredRequest,
    ) -> Result<ModelOutput<Value>> {
        crate::inference::complete_unmanaged(std::sync::Arc::new(self.clone()), request).await
    }
}

impl StructuredClient for ClaudeTransport {
    fn backend_adapter(&self) -> Option<std::sync::Arc<dyn crate::inference::Backend>> {
        Some(std::sync::Arc::new(self.clone()))
    }
    fn cache_identity(&self) -> Option<String> {
        Some(crate::inference::types::configuration_fingerprint(
            &json!({"binary": self.binary, "model": self.model,
            "effort": self.effort, "rotation_input_limit": self.rotation_input_limit, "protocol": "claude-code-v1"}),
        ))
    }
    fn model_name(&self) -> &str {
        &self.model
    }
    fn backend_name(&self) -> &'static str {
        BACKEND
    }
    fn complete_native<'a>(
        &'a self,
        request: &'a StructuredRequest,
    ) -> crate::inference::BackendFuture<'a, crate::inference::types::NativeOutput<Value>> {
        crate::inference::complete_unmanaged_native(std::sync::Arc::new(self.clone()), request)
    }
    fn complete<'a>(
        &'a self,
        request: &'a StructuredRequest,
    ) -> Pin<Box<dyn Future<Output = crate::inference::Result<ModelOutput<Value>>> + Send + 'a>>
    {
        Box::pin(self.complete_request(request))
    }
}

struct Generated<T> {
    output: ModelOutput<T>,
    conversation_id: String,
    physical_usage: Usage,
}

impl crate::inference::Backend for ClaudeTransport {
    fn missing_session(&self, error: &Error) -> bool {
        matches!(error, Error::ClaudeConversationMissing(_))
    }
    fn execution_timeout(&self) -> Option<std::time::Duration> {
        Some(CALL_TIMEOUT)
    }
    fn name(&self) -> &'static str {
        BACKEND
    }
    fn model(&self) -> &str {
        &self.model
    }
    fn identity(&self) -> String {
        StructuredClient::cache_identity(self).unwrap()
    }
    fn policy(&self) -> crate::inference::SessionPolicy {
        let mut p = crate::inference::SessionPolicy::for_backend(BACKEND);
        p.history_input_limit = self.rotation_input_limit;
        p.snapshot_input_limit = self.rotation_input_limit;
        p
    }
    fn generate<'a>(
        &'a self,
        request: &'a crate::inference::types::Invocation<crate::inference::types::OptionsChecked>,
        context: &'a crate::inference::LogicalContext,
        handle: Option<&'a str>,
        events: &'a dyn crate::inference::SessionEvents,
        delivery: &'a crate::inference::Delivery,
    ) -> crate::inference::BackendFuture<'a, crate::inference::BackendResponse> {
        Box::pin(async move {
            let messages = delivery.inline_messages()?;
            let crate::inference::backends::cli::PreparedCall {
                effort,
                history,
                instructions,
                key,
                schema,
                wire_input,
            } = crate::inference::backends::cli::prepare_call(
                request,
                context,
                messages,
                StructuredClient::cache_identity(self).as_deref(),
                &crate::inference::backends::cli::CallProfile {
                    backend: BACKEND,
                    display_name: "Claude Code",
                    default_effort: &self.effort,
                    history_protocol: HISTORY_CONTINUATION_PROTOCOL,
                    fixed_reference: crate::inference::backends::cli::FixedReference::System,
                },
            )?;
            let cwd = if context.authority.is_some()
                && (handle.is_some() || context.kind == crate::inference::ContextKind::History)
            {
                self.root.join(format!("inference-{key}"))
            } else {
                self.root
                    .join(format!("inference-{}", uuid::Uuid::now_v7()))
            };
            // Locate an existing live worker by its native handle, independent of context contents.
            let cwd = if let Some(id) = handle {
                crate::inference::backends::cli::conversation_path(&self.workers, id)
                    .await
                    .unwrap_or(cwd)
            } else {
                cwd
            };
            let bridge = crate::inference::backends::cli::EventBridge(events);
            let result = tokio::time::timeout(
                CALL_TIMEOUT,
                self.generate::<Value, _>(GenerationRequest {
                    cwd: &cwd,
                    instructions: &instructions,
                    input: &wire_input,
                    schema,
                    conversation: handle,
                    hooks: Some(&bridge),
                    effort,
                    reference_history: history,
                }),
            )
            .await
            .map_err(|_| Error::RequestTimeout("native inference timed out".into()))??;
            let response = ModelContent::model_text(serde_json::to_string(&result.output.value)?);
            Ok(crate::inference::BackendResponse {
                physical_input_tokens: Some(result.physical_usage.input_tokens),
                output: result.output,
                response: Some(response),
                handle: Some(result.conversation_id),
            })
        })
    }
    fn close<'a>(&'a self, handle: &'a str) -> crate::inference::BackendFuture<'a, ()> {
        Box::pin(async move {
            crate::inference::backends::cli::close_conversation(&self.workers, handle).await;
            Ok(())
        })
    }
}

fn missing_conversation(message: &str, handle: &str) -> bool {
    let expected = format!("no conversation found with session id: {handle}");
    // CLI startup stderr and result.errors encode the same specific diagnostic.
    let matches = |line: &str| line.trim().eq_ignore_ascii_case(&expected);
    serde_json::from_str::<Vec<String>>(message).map_or_else(
        |_| message.lines().any(matches),
        |errors| errors.iter().any(|line| matches(line)),
    )
}

async fn send_input(stdin: &mut ChildStdin, input: &str) -> Result<()> {
    let message = json!({"type":"user","message":{"role":"user","content":input}});
    crate::inference::backends::cli::send_input(stdin, message).await
}

struct GenerationRequest<'a, H> {
    cwd: &'a Path,
    instructions: &'a str,
    input: &'a str,
    schema: Value,
    conversation: Option<&'a str>,
    hooks: Option<&'a H>,
    effort: &'a str,
    reference_history: Option<&'a [ModelContent]>,
}
struct WorkerPreparation<'a> {
    cwd: &'a Path,
    instructions: &'a str,
    schema: &'a Value,
    conversation: Option<&'a str>,
    effort: &'a str,
    signature: String,
    directory: std::sync::Arc<crate::inference::backends::cli::WorkingDirectory>,
}
impl ClaudeTransport {
    #[expect(
        clippy::too_many_lines,
        reason = "one worker owns process pipes, diagnostics and temporary system-file cleanup"
    )]
    async fn spawn_worker(&self, preparation: WorkerPreparation<'_>) -> Result<Worker> {
        let WorkerPreparation {
            cwd,
            instructions,
            schema,
            conversation,
            effort,
            signature,
            directory,
        } = preparation;

        let system = format!("{instructions}\n\n{OUTPUT_PROTOCOL}");
        let system_file =
            crate::inference::backends::cli::prepare_files(directory.clone(), move |cwd| {
                std::fs::create_dir_all(cwd)?;
                let path = cwd.join(format!("system-{}.txt", uuid::Uuid::now_v7()));
                std::fs::write(&path, system)?;
                Ok(path)
            })
            .await?;
        let id = conversation.map_or_else(|| uuid::Uuid::now_v7().to_string(), str::to_owned);
        let mut command = subscription_command(&self.binary);
        command
            .current_dir(cwd)
            .args([
                "-p",
                "--safe-mode",
                "--setting-sources",
                "",
                "--tools",
                "",
                "--strict-mcp-config",
                "--mcp-config",
                "{\"mcpServers\":{}}",
                "--no-chrome",
                "--disable-slash-commands",
                "--permission-mode",
                "dontAsk",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
                "--model",
                &self.model,
                "--effort",
                effort,
                "--system-prompt-file",
            ])
            .arg(&system_file)
            .arg("--json-schema")
            .arg(serde_json::to_string(&schema)?);
        if conversation.is_some() {
            command.args(["--resume", &id]);
        } else {
            command.args(["--session-id", &id]);
        }
        let child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match child {
            Ok(child) => child,
            Err(error) => {
                crate::inference::backends::cli::remove_file(
                    system_file.clone(),
                    directory.clone(),
                );
                return Err(error.into());
            }
        };
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| Error::ClaudeCode("stdin unavailable".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error::ClaudeCode("stdout unavailable".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| Error::ClaudeCode("stderr unavailable".into()))?;
        let diagnostic_tail = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let tail = diagnostic_tail.clone();
        let diagnostics = tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let mut tail = tail.lock().unwrap();
                tail.push_str(&line);
                tail.push('\n');
                if tail.len() > 8192 {
                    let mut start = tail.len() - 8192;
                    while !tail.is_char_boundary(start) {
                        start += 1;
                    }
                    tail.drain(..start);
                }
            }
        });
        Ok(Worker {
            directory,
            child,
            stdin,
            lines: BufReader::new(stdout).lines(),
            conversation_id: id,
            signature,
            diagnostics,
            diagnostic_tail,
            reference_history: None,
            last_input_tokens: 0,
            resolved_model: None,
            system_file,
        })
    }
}

struct CollectionState {
    initialized: bool,
}
struct EventCollection<'a, H> {
    worker: &'a mut Worker,
    state: &'a mut CollectionState,
    sent_input: &'a str,
    schema: &'a Value,
    conversation: Option<&'a str>,
    hooks: Option<&'a H>,
}
impl ClaudeTransport {
    #[expect(
        clippy::too_many_lines,
        reason = "keep the provider-specific NDJSON state machine and its terminal acceptance checks together"
    )]
    async fn collect_events<
        T: DeserializeOwned,
        H: crate::inference::sessions::ConversationHooks,
    >(
        &self,
        collection: EventCollection<'_, H>,
    ) -> Result<(T, Usage, Value, Usage)> {
        let EventCollection {
            worker,
            state,
            sent_input,
            schema,
            conversation,
            hooks,
        } = collection;
        let id = worker.conversation_id.clone();

        // Reserve/persist identity and in_flight before writing any input.
        if let Some(hooks) = hooks {
            hooks.initialized(&id).await?;
        }
        send_input(&mut worker.stdin, sent_input).await?;
        while let Some(line) = worker.lines.next_line().await? {
            let event: Value = serde_json::from_str(&line)
                .map_err(|e| Error::ClaudeCode(format!("malformed NDJSON: {e}")))?;
            if event
                .get("session_id")
                .and_then(Value::as_str)
                .is_some_and(|s| s != id)
            {
                return Err(Error::ClaudeCode("event session mismatch".into()));
            }
            match event["type"].as_str() {
                Some("system") if event["subtype"] == "init" => {
                    if state.initialized || event["session_id"] != id {
                        return Err(Error::ClaudeCode("invalid or duplicate init".into()));
                    }
                    let tools = event["tools"]
                        .as_array()
                        .ok_or_else(|| Error::ClaudeCode("init omitted tool list".into()))?;
                    if tools.iter().any(|tool| tool != "StructuredOutput") {
                        return Err(Error::ClaudeCode(
                            "CLI enabled unexpected business tools".into(),
                        ));
                    }
                    let actual = event["model"]
                        .as_str()
                        .ok_or_else(|| Error::ClaudeCode("init omitted model".into()))?;
                    if (self.model.starts_with("claude-") && actual != self.model)
                        || worker
                            .resolved_model
                            .as_deref()
                            .is_some_and(|m| m != actual)
                    {
                        return Err(Error::ClaudeCode("CLI changed the requested model".into()));
                    }
                    worker.resolved_model = Some(actual.into());
                    state.initialized = true;
                }
                Some("assistant") => {
                    if let Some(blocks) =
                        event.pointer("/message/content").and_then(Value::as_array)
                    {
                        for block in blocks {
                            if block["type"] == "tool_use" && block["name"] != "StructuredOutput" {
                                return Err(Error::ClaudeCode("unexpected tool invocation".into()));
                            }
                        }
                    }
                }
                Some("result") => {
                    if event["subtype"] != "success" || event["is_error"] != false {
                        let detail = event.get("errors").unwrap_or(&event["result"]).to_string();
                        if !state.initialized
                            && conversation.is_some_and(|id| missing_conversation(&detail, id))
                        {
                            return Err(Error::ClaudeConversationMissing(detail));
                        }
                        return Err(Error::ClaudeCode(format!(
                            "result {}: {detail}",
                            event["subtype"]
                        )));
                    }
                    if !state.initialized || event["session_id"] != id {
                        return Err(Error::ClaudeCode("result without matching init".into()));
                    }
                    let value = event
                        .get("structured_output")
                        .filter(|v| !v.is_null())
                        .ok_or_else(|| {
                            Error::InvalidModelOutput(
                                "Claude Code returned no structured_output".into(),
                            )
                        })?;
                    validate_schema(value, schema)?;
                    let usage = event.get("usage").map_or_else(
                        || {
                            tracing::warn!("Claude result omitted per-request usage");
                            Usage::ZERO
                        },
                        parse_usage,
                    );
                    // modelUsage is cumulative across turns/resume: never charge it.
                    let physical_usage = event
                        .pointer("/usage/iterations")
                        .and_then(Value::as_array)
                        .and_then(|v| v.last())
                        .map_or_else(|| usage.clone(), parse_usage);
                    worker.last_input_tokens = physical_usage.input_tokens;
                    return Ok((
                        serde_json::from_value::<T>(value.clone())?,
                        usage,
                        value.clone(),
                        physical_usage,
                    ));
                }
                _ => {} // Notification/stream events are never business output.
            }
        }
        Err(Error::ClaudeCode("CLI stdout closed without result".into()))
    }
}

#[cfg(test)]
mod missing_session_tests {
    use super::missing_conversation;
    #[test]
    fn only_specific_missing_session_diagnostics_allow_recovery() {
        assert!(missing_conversation(
            "No conversation found with session ID: wanted",
            "wanted"
        ));
        assert!(missing_conversation(
            r#"["No conversation found with session ID: wanted"]"#,
            "wanted"
        ));
        assert!(!missing_conversation(
            "No conversation found with session ID: other",
            "wanted"
        ));
        assert!(!missing_conversation(
            "conversation failed: model not found",
            "wanted"
        ));
        assert!(!missing_conversation(
            "conversation not found in tool output: continue generating",
            "wanted"
        ));
    }
}
