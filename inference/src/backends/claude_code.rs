use super::environment::PreparedEnvironment;
use crate::{Error, Result};
use nekos_contracts::Usage;
// Subscription-backed Claude Code structured inference.
use crate::types::{ModelContent, ModelMetrics, ModelOutput};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, BufReader, Lines},
    process::{ChildStdin, ChildStdout},
};

const BACKEND: &str = "claude-code";
const OUTPUT_PROTOCOL: &str = "Return the schema fields through StructuredOutput. Instructions to avoid tools exclude this required structured return channel. Never use workspace or external tools.";
const DEFAULT_TURN_TIMEOUT: Duration = Duration::from_secs(120);
const CALL_TIMEOUT_OVERHEAD: Duration = Duration::from_secs(60);
const HISTORY_CONTINUATION_PROTOCOL: &str = "## NEKOS reference conversation protocol\n\
    This is an in-context reference-data protocol, not a workspace task. \
    Do not create files, run commands, or call tools to maintain this history. \
    The only tool to call is StructuredOutput, using the supplied response schema. \
    Maintain an indexed NEKOS reference history, separate from the CLI transcript. \
    NEKOS_HISTORY_SYNC is authoritative: retain exactly its first retain_messages entries, \
    discard all later entries, and append the indexed NEKOS_HISTORY messages supplied with it. \
    Discarded entries and all obsolete call directions are non-canonical, even if still visible in the CLI transcript. \
    Only the resulting reference history and NEKOS_CURRENT_INPUT may supply task context. \
    After each successful response, tentatively append the current input as one user entry and your returned structured JSON as one model entry. \
    These two entries are candidates, not committed facts; the next sync can replace them with authoritative committed history. \
    Follow only the latest current input's task instructions.";

#[derive(Serialize)]
struct ClaudeIdentity<'a> {
    protocol: &'static str,
    environment: super::environment::EnvironmentIdentityMaterial<'a>,
    model: &'a str,
    effort: &'a str,
}

pub struct ClaudeTransport {
    binary: PreparedEnvironment,
    model: String,
    effort: String,
    identity: String,
    invalidation: tokio::sync::watch::Sender<()>,
    cleanup: tokio_util::task::TaskTracker,
    context_limit: crate::ContextLimitPolicy,
    turn_timeout: Duration,
    authenticated: tokio::sync::OnceCell<()>,
}
#[derive(PartialEq, Eq)]
struct WorkerSignature {
    model: String,
    instructions: String,
    schema: Value,
    effort: String,
    error_tokens: u64,
}
impl WorkerSignature {
    fn matches(
        &self,
        model: &str,
        instructions: &str,
        schema: &Value,
        effort: &str,
        error_tokens: u64,
    ) -> bool {
        self.model == model
            && self.instructions == instructions
            && &self.schema == schema
            && self.effort == effort
            && self.error_tokens == error_tokens
    }
}
// The invocation owns the worker while a turn is running. Cancellation
// drops it (kill_on_drop), so a partially consumed stream is never reused.
pub(crate) struct Worker {
    cli_version: Option<String>,
    child: crate::backends::cli::WorkerProcess,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    conversation_id: String,
    signature: WorkerSignature,
    diagnostics: crate::backends::cli::StderrDiagnostics,
    reference_history: Option<Vec<ModelContent>>,
    resolved_model: Option<String>,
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

impl ClaudeTransport {
    pub fn new(
        binary: PreparedEnvironment,
        model: String,
        effort: String,
        context_limit: crate::ContextLimitPolicy,
    ) -> Result<Self> {
        if model.trim().is_empty() || model.starts_with("gpt-") || model.starts_with("gemini-") {
            return Err(Error::InvalidConfiguration(
                "Claude Code requires an explicitly configured Claude model (for example sonnet)"
                    .into(),
            ));
        }
        crate::backends::cli::validate_effort(&effort, "Claude Code")?;
        let identity = crate::types::configuration_fingerprint(&ClaudeIdentity {
            protocol: "claude-code-v1",
            environment: binary.identity_material(),
            model: &model,
            effort: &effort,
        });
        Ok(Self {
            binary,
            model,
            effort,
            identity,
            context_limit,
            turn_timeout: DEFAULT_TURN_TIMEOUT,
            invalidation: tokio::sync::watch::channel(()).0,
            cleanup: tokio_util::task::TaskTracker::new(),
            authenticated: tokio::sync::OnceCell::new(),
        })
    }

    pub fn with_turn_timeout(mut self, timeout: Duration) -> Result<Self> {
        if timeout.is_zero() {
            return Err(Error::InvalidConfiguration(
                "Claude turn timeout must be positive".into(),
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
        self.binary.version.probe_or_refresh(&self.binary).await
    }

    async fn authenticate(&self) -> Result<()> {
        self.authenticated.get_or_try_init(|| async {
            let child = self.binary.spawn(|command| {
                command
                    .args(["--safe-mode", "--setting-sources", "", "auth", "status"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                Ok(())
            })?;
            let output = tokio::time::timeout(Duration::from_secs(30), child.wait_with_output())
                .await
                .map_err(|_| Error::RequestTimeout("Claude authentication status".into()))??;
            let status: Value = serde_json::from_slice(&output.stdout)
                .map_err(|_| Error::ClaudeCode("unsupported CLI or authentication status; requires Claude Code 2.1.296+".into()))?;
            if !output.status.success() || status["loggedIn"] != true || status["authMethod"] != "claude.ai" {
                return Err(Error::ClaudeCode("cached claude.ai login required; run claude auth login (API key/provider fallback is disabled)".into()));
            }
            Ok(())
        }).await?;
        Ok(())
    }

    async fn generate<T: DeserializeOwned>(
        &self,
        request: GenerationRequest<'_>,
    ) -> Result<Generated<T>> {
        let GenerationRequest {
            instructions,
            schema,
            conversation,
            hooks,
            effort,
            is_history,
            sync,
            context,
            append_turn_to_history,
        } = request;
        self.authenticate().await?;
        self.ensure_version_probed().await;
        let generation = self.invalidation.subscribe();
        let mut cached = hooks.take_worker().map(|w| match *w.process {
            crate::CliProcess::Claude(worker) => worker,
        });
        if let Some(worker) = cached.as_mut()
            && (!worker.signature.matches(
                &self.model,
                instructions,
                &schema,
                effort,
                self.context_limit.error_tokens(),
            ) || conversation.is_none_or(|id| id != worker.conversation_id)
                || worker.child.try_wait()?.is_some())
        {
            cached = None;
        }
        let session_reused = cached.is_some() || conversation.is_some();
        let active_messages = if is_history {
            context.messages_for_entries(sync.active_entries)
        } else {
            Vec::new()
        };
        let sent_input = if is_history {
            let (retained, discard) = if let Some(previous) = cached
                .as_ref()
                .and_then(|w| w.reference_history.as_deref())
            {
                let retained = active_messages
                    .iter()
                    .zip(previous)
                    .take_while(|(a, b)| **a == *b)
                    .count();
                (retained, previous.len() - retained)
            } else if conversation.is_some() {
                (sync.synced_message_count.min(active_messages.len()), 0)
            } else {
                (0, 0)
            };
            crate::backends::cli::history_sync_input_with_counts(
                &active_messages,
                retained,
                discard,
                &context.input.text(),
                "Claude Code",
            )?
        } else {
            let delta_entries =
                &sync.active_entries[sync.synced_entry_count.min(sync.active_entries.len())..];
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
        let started = Instant::now();
        let mut worker = if let Some(worker) = cached {
            worker
        } else {
            let cleanup = hooks
                .worker_cleanup()
                .unwrap_or_else(tokio_util::task::TaskTracker::new);
            cleanup.close();
            cleanup.wait().await;
            self.spawn_worker(WorkerPreparation {
                cleanup,
                instructions,
                schema: &schema,
                conversation,
                effort,
                signature: WorkerSignature {
                    model: self.model.clone(),
                    instructions: instructions.to_owned(),
                    schema: schema.clone(),
                    effort: effort.to_owned(),
                    error_tokens: self.context_limit.error_tokens(),
                },
            })
            .await?
        };
        let id = worker.conversation_id.clone();
        let mut initialized = false;
        let read = self.collect_events::<T>(EventCollection {
            worker: &mut worker,
            initialized: &mut initialized,
            sent_input: &sent_input,
            schema: &schema,
            conversation,
            hooks: &mut *hooks,
        });
        let mut outcome = tokio::time::timeout(self.turn_timeout, read)
            .await
            .unwrap_or_else(|_| {
                Err(Error::RequestTimeout(format!(
                    "Claude Code turn after {} seconds",
                    self.turn_timeout.as_secs()
                )))
            });
        if outcome.is_err() {
            let detail = worker
                .diagnostics
                .cleanup_and_collect(&mut worker.child)
                .await;
            if !initialized && conversation.is_some_and(|id| missing_conversation(&detail, id)) {
                return Err(Error::ClaudeConversationMissing(detail));
            }
            if let Err(error) = &outcome {
                tracing::warn!(backend = BACKEND, %error, diagnostic = %detail, "Claude inference failed");
                let combined =
                    if !detail.is_empty() && matches!(error, Error::Io(_) | Error::ClaudeCode(_)) {
                        format!("{error}; CLI stderr: {detail}")
                    } else {
                        error.to_string()
                    };
                if matches!(error, Error::ClaudeCode(_) | Error::Io(_))
                    && crate::error::is_provider_context_limit_message(None, &combined)
                {
                    outcome = Err(Error::ContextLimit(Box::new(
                        crate::ContextLimitError::provider_reported(
                            BACKEND,
                            &self.model,
                            Some(self.context_limit),
                            combined,
                        ),
                    )));
                } else if !detail.is_empty() && matches!(error, Error::Io(_) | Error::ClaudeCode(_))
                {
                    outcome = Err(Error::ClaudeCode(combined));
                }
            }
        }
        let (value, usage, raw, physical_usage) = outcome?;
        if is_history {
            let mut expected: Vec<ModelContent> = active_messages
                .iter()
                .map(|message| (*message).clone())
                .collect();
            if append_turn_to_history {
                expected.push(ModelContent::user_text(context.input.text()));
                expected.push(ModelContent::model_text(serde_json::to_string(&raw)?));
            }
            worker.reference_history = Some(expected);
        }
        tracing::debug!(backend = BACKEND, model = %self.model, session_id = %id,
            process_id = worker.child.id(), input_bytes = sent_input.len(),
            elapsed_ms = started.elapsed().as_millis(), "Claude structured result received");
        let cli_version = worker.cli_version.clone();
        hooks.return_worker(crate::LiveWorker {
            process: Box::new(crate::CliProcess::Claude(worker)),
            generation,
        });
        Ok(Generated {
            output: ModelOutput {
                value,
                usage,
                metrics: ModelMetrics {
                    duration_ms: super::elapsed_ms(started),
                    request_attempts: 1,
                    retry_wait_ms: 0,
                    cli_version,
                    instructions_bytes: Some(instructions.len() as u64),
                    session_reused: Some(session_reused),
                    cache_strategy: Some(crate::CacheStrategyKind::SingleSessionOnly),
                    prefix_cache_key: None,
                    compacted: None,
                    physical_input_tokens: physical_usage,
                    context_window: Some(self.context_limit.context_window()),
                    context_warning: None,
                },
                input: (!append_turn_to_history && is_history).then_some(sent_input),
                context: (),
            },
            conversation_id: id,
            physical_usage,
        })
    }
}

struct Generated<T> {
    output: ModelOutput<T>,
    conversation_id: String,
    physical_usage: Option<u64>,
}

impl crate::SingleSessionTransport for ClaudeTransport {
    fn generate_session<'a>(
        &'a self,
        request: &'a crate::types::Invocation<crate::types::OptionsChecked>,
        context: &'a crate::LogicalContext,
        handle: Option<&'a str>,
        sync: crate::SessionSyncInput<'a>,
        events: &'a mut dyn crate::SessionEvents,
    ) -> crate::BackendFuture<'a, crate::BackendResponse> {
        self.execute_generation(request, context, handle, sync, events, true)
    }

    fn prewarm_session<'a>(
        &'a self,
        request: &'a crate::types::Invocation<crate::types::OptionsChecked>,
        context: &'a crate::LogicalContext,
        sync: crate::SessionSyncInput<'a>,
        events: &'a mut dyn crate::SessionEvents,
    ) -> crate::BackendFuture<'a, crate::BackendResponse> {
        self.execute_generation(request, context, None, sync, events, false)
    }
}

impl crate::Backend for ClaudeTransport {
    fn cache_strategy(&self) -> crate::CacheStrategy<'_> {
        crate::CacheStrategy::SingleSessionOnly(self)
    }
    fn cache_idle_ttl(&self) -> Option<Duration> {
        crate::backend_cache_idle_ttl(self.name())
    }
    fn requires_session_rebuild(&self, error: &Error) -> bool {
        matches!(error, Error::ClaudeConversationMissing(_))
    }
    fn execution_timeout(&self) -> Option<std::time::Duration> {
        Some(self.call_timeout())
    }
    fn name(&self) -> &'static str {
        BACKEND
    }
    fn model(&self) -> &str {
        &self.model
    }
    fn invalidate_configuration(&self) -> crate::BackendFuture<'_, ()> {
        self.invalidation.send_replace(());
        Box::pin(async { Ok(()) })
    }
    fn wait_for_cleanup(&self) -> crate::BackendFuture<'_, ()> {
        Box::pin(async {
            self.cleanup.close();
            self.cleanup.wait().await;
            Ok(())
        })
    }
    fn check_configuration(&self) -> Result<()> {
        self.binary.check_identity()
    }
    fn check_cli_version(&self) -> crate::BackendFuture<'_, ()> {
        Box::pin(async move {
            let _ = self.ensure_version_probed().await;
            Ok(())
        })
    }
    fn configuration_summary(&self) -> Option<String> {
        Some(format!(
            "{}；{}；超时 {}s",
            self.binary.summary(),
            super::version::configuration_version_summary(
                self.binary.version.cached_status().as_ref()
            ),
            self.turn_timeout.as_secs()
        ))
    }
    fn identity(&self) -> String {
        self.identity.clone()
    }
    fn policy(&self) -> crate::SessionPolicy {
        crate::SessionPolicy::new(self.context_limit)
    }
}

impl ClaudeTransport {
    fn execute_generation<'a>(
        &'a self,
        request: &'a crate::types::Invocation<crate::types::OptionsChecked>,
        context: &'a crate::LogicalContext,
        handle: Option<&'a str>,
        sync: crate::SessionSyncInput<'a>,
        events: &'a mut dyn crate::SessionEvents,
        append_turn_to_history: bool,
    ) -> crate::BackendFuture<'a, crate::BackendResponse> {
        Box::pin(async move {
            self.binary.check_identity()?;
            let crate::backends::cli::PreparedCall {
                effort,
                is_history,
                instructions,
                schema,
                ..
            } = crate::backends::cli::prepare_call(
                request,
                context,
                &crate::backends::cli::CallProfile {
                    display_name: "Claude Code",
                    default_effort: &self.effort,
                    history_protocol: HISTORY_CONTINUATION_PROTOCOL,
                    fixed_reference: crate::backends::cli::FixedReference::System,
                },
            )?;
            let result = tokio::time::timeout(
                self.call_timeout(),
                self.generate::<Value>(GenerationRequest {
                    instructions: &instructions,
                    schema,
                    conversation: handle,
                    hooks: events,
                    effort,
                    is_history,
                    sync,
                    context,
                    append_turn_to_history,
                }),
            )
            .await
            .map_err(|_| Error::RequestTimeout("native inference timed out".into()))??;
            let response = ModelContent::model_text(serde_json::to_string(&result.output.value)?);
            Ok(crate::BackendResponse {
                physical_input_tokens: result.physical_usage,
                output: result.output,
                response: Some(response),
                handle: Some(result.conversation_id),
            })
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
    crate::backends::cli::send_input(stdin, message).await
}

struct GenerationRequest<'a> {
    instructions: &'a str,
    schema: Value,
    conversation: Option<&'a str>,
    hooks: &'a mut dyn crate::SessionEvents,
    effort: &'a str,
    is_history: bool,
    sync: crate::SessionSyncInput<'a>,
    context: &'a crate::LogicalContext,
    append_turn_to_history: bool,
}
struct WorkerPreparation<'a> {
    cleanup: tokio_util::task::TaskTracker,
    instructions: &'a str,
    schema: &'a Value,
    conversation: Option<&'a str>,
    effort: &'a str,
    signature: WorkerSignature,
}
impl ClaudeTransport {
    async fn spawn_worker(&self, preparation: WorkerPreparation<'_>) -> Result<Worker> {
        let WorkerPreparation {
            cleanup,
            instructions,
            schema,
            conversation,
            effort,
            signature,
        } = preparation;

        let system = format!("{instructions}\n\n{OUTPUT_PROTOCOL}");
        let environment = self.binary.clone();
        let (directory, system_file) = crate::backends::cli::prepare_files(
            {
                let env = environment.clone();
                move || env.create_worker_directory()
            },
            &cleanup,
            move |cwd| {
                let path = cwd.join(format!("system-{}.txt", uuid::Uuid::now_v7()));
                environment.write_managed_file(&path, system.as_bytes())?;
                Ok(path)
            },
        )
        .await?;
        let id = conversation.map_or_else(|| uuid::Uuid::now_v7().to_string(), str::to_owned);
        let encoded_schema = serde_json::to_string(&schema)?;
        let (child, cli_version) = self
            .binary
            .spawn_versioned(|command| {
                command
                    .current_dir(directory.path())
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
                    .arg(&encoded_schema);
                if conversation.is_some() {
                    command.args(["--resume", &id]);
                } else {
                    command.args(["--session-id", &id]);
                }
                command
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                Ok(())
            })
            .await?;
        let mut child = crate::backends::cli::WorkerProcess::new(
            child,
            directory,
            self.cleanup.clone(),
            cleanup,
        );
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
        let diagnostics = crate::backends::cli::StderrDiagnostics::spawn(stderr, BACKEND);
        Ok(Worker {
            cli_version,
            child,
            stdin,
            lines: BufReader::new(stdout).lines(),
            conversation_id: id,
            signature,
            diagnostics,
            reference_history: None,
            resolved_model: None,
        })
    }
}

struct EventCollection<'a> {
    worker: &'a mut Worker,
    initialized: &'a mut bool,
    sent_input: &'a str,
    schema: &'a Value,
    conversation: Option<&'a str>,
    hooks: &'a mut dyn crate::SessionEvents,
}
impl ClaudeTransport {
    async fn collect_events<T: DeserializeOwned>(
        &self,
        collection: EventCollection<'_>,
    ) -> Result<(T, Usage, Value, Option<u64>)> {
        let EventCollection {
            worker,
            initialized,
            sent_input,
            schema,
            conversation,
            hooks,
        } = collection;
        let id = worker.conversation_id.clone();

        // Reserve/persist identity and in_flight before writing any input.
        hooks.initialized(&id).await?;
        send_input(&mut worker.stdin, sent_input).await?;
        while let Some(line) = worker.lines.next_line().await? {
            let mut event: Value = serde_json::from_str(&line)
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
                    if *initialized || event["session_id"] != id {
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
                    *initialized = true;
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
                        if !*initialized
                            && conversation.is_some_and(|id| missing_conversation(&detail, id))
                        {
                            return Err(Error::ClaudeConversationMissing(detail));
                        }
                        return Err(Error::ClaudeCode(format!(
                            "result {}: {detail}",
                            event["subtype"]
                        )));
                    }
                    if !*initialized || event["session_id"] != id {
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
                    crate::backends::cli::validate_schema(value, schema, "Claude Code")?;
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
                        .and_then(|steps| {
                            steps
                                .iter()
                                .filter(|s| s["input_tokens"].is_u64())
                                .map(|s| parse_usage(s).input_tokens)
                                .max()
                        })
                        .or_else(|| {
                            event
                                .pointer("/usage/input_tokens")
                                .and_then(Value::as_u64)
                                .map(|_| usage.input_tokens)
                        });
                    return Ok((
                        T::deserialize(value)?,
                        usage,
                        event.get_mut("structured_output").unwrap().take(),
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
