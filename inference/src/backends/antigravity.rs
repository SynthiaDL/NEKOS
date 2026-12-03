use super::environment::PreparedEnvironment;
use crate::{Error, Result};
use nekos_contracts::Usage;
// Subscription-backed, headless Antigravity inference. `finish` is the only
// enabled tool: it carries the JSON result, without workspace operations.
use crate::types::{ModelContent, ModelMetrics, ModelOutput};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, BufReader, Lines},
    process::{ChildStdin, ChildStdout},
};

const BACKEND: &str = "antigravity";
const AGENT: &str = "nekos-inference";
// Application prompts prohibit workspace tools, but the CLI requires finish
// even for a pure JSON response. Keep that transport exception explicit.
const OUTPUT_PROTOCOL: &str = "## Antigravity output protocol\n\
    Return the requested schema fields through the finish tool using a non-empty JSON object that matches the supplied schema. \
    Do not emit an empty function call or return the business payload only as plain text. \
    Any instruction above to avoid tools means no workspace, external, or other tools; finish is the required structured response channel and is the sole exception. \
    Follow the finish tool's declared parameter schema; do not invent a wrapper around the requested fields.";
const DEFAULT_INIT_TIMEOUT: Duration = Duration::from_secs(20);
const DEFAULT_TURN_TIMEOUT: Duration = Duration::from_secs(120);
const CALL_TIMEOUT_OVERHEAD: Duration = Duration::from_secs(60);
// DeparturePermission headroom below the CLI's observed ~192 KB user-text truncation.
const MAX_INLINE_HISTORY_BYTES: usize = 128_000;
const BOOTSTRAP_CHUNK_TARGET_BYTES: usize = 100_000;
const HISTORY_CONTINUATION_PROTOCOL: &str = "## NEKOS reference conversation protocol\n\
    This is an in-context reference-data protocol, not a workspace task. \
    Do not create files, run commands, or call tools to maintain this history. \
    The only tool to call is finish, using the supplied response schema. \
    Maintain an indexed NEKOS reference history, separate from the CLI transcript. \
    NEKOS_WRITER_HISTORY_SYNC is authoritative: retain exactly its first retain_messages entries, \
    discard all later entries, and append the indexed NEKOS_HISTORY messages supplied with it. \
    When history arrives in multiple bootstrap_chunk turns, accumulate every chunk in order into the reference history and acknowledge with minimal valid JSON until the final request arrives. \
    Discarded entries and all obsolete call directions are non-canonical, even if still visible in the CLI transcript. \
    Only the resulting reference history and NEKOS_CURRENT_INPUT may supply task context. \
    After each successful response, tentatively append the current input as one user entry and your returned structured JSON as one model entry. \
    These two entries are candidates, not committed facts; the next sync can replace them with authoritative committed history. \
    Follow only the latest current input's task and revision directions.";

pub struct AntigravityTransport {
    binary: PreparedEnvironment,
    model: String,
    effort: String,
    context_limit: crate::ContextLimitPolicy,
    root: PathBuf,
    invalidation: tokio::sync::watch::Sender<()>,
    cleanup: tokio_util::task::TaskTracker,
    init_timeout: Duration,
    turn_timeout: Duration,
}
// The invocation owns the worker while a turn is running. Cancellation
// drops it (kill_on_drop), so a partially consumed stream is never reused.
pub(crate) struct Worker {
    cli_version: Option<String>,
    child: crate::backends::cli::WorkerProcess,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    conversation_id: String,
    signature: String,
    diagnostics: crate::backends::cli::StderrDiagnostics,
    reference_history: Option<Vec<ModelContent>>,
}

fn structured_payload(mut value: Value, schema: &Value) -> Value {
    // agy can leak finish's display metadata into structured_output. Only
    // remove known top-level protocol fields, never fields owned by the caller.
    if let Some(object) = value.as_object_mut() {
        for key in ["toolAction", "toolSummary"] {
            if schema.get("properties").and_then(|p| p.get(key)).is_none() {
                object.remove(key);
            }
        }
    }
    value
}

fn parse_usage(v: &Value) -> Usage {
    for field in [
        "input_tokens",
        "cache_read_tokens",
        "output_tokens",
        "thinking_tokens",
        "total_tokens",
    ] {
        if v.get(field).and_then(Value::as_u64).is_none() {
            tracing::warn!(
                field,
                "agy omitted a usage counter; keeping zero for that field"
            );
        }
    }

    let get = |key| v.get(key).and_then(Value::as_u64).unwrap_or(0);
    let cached = get("cache_read_tokens");
    let output = get("output_tokens");
    let reasoning = get("thinking_tokens");
    Usage {
        input_tokens: get("input_tokens").saturating_add(cached),
        cached_input_tokens: cached,
        cache_write_input_tokens: get("cache_write_tokens"),
        output_tokens: output,
        visible_output_tokens: output.saturating_sub(reasoning),
        reasoning_tokens: reasoning,
        total_tokens: get("total_tokens").saturating_add(cached),
    }
}

impl AntigravityTransport {
    pub fn new(
        binary: PreparedEnvironment,
        model: String,
        effort: String,
        context_limit: crate::ContextLimitPolicy,
    ) -> Result<Self> {
        if model.trim().is_empty() {
            return Err(Error::InvalidConfiguration(
                "Antigravity requires an explicit model slug (agy models)".into(),
            ));
        }
        if !matches!(effort.as_str(), "low" | "medium" | "high" | "xhigh" | "max") {
            return Err(Error::InvalidConfiguration(format!(
                "unsupported Antigravity effort {effort:?}; use low, medium, high, xhigh, or max"
            )));
        }
        let root = binary.work_dir().to_path_buf();
        std::fs::create_dir_all(&root)?;
        tracing::warn!(
            backend = BACKEND,
            "Antigravity CLI default prompt sections and tools are excluded; only finish is enabled. Runtime context and post-invocation hooks may remain. init.tools does not reflect the agent's active tools."
        );
        Ok(Self {
            binary,
            model,
            effort,
            context_limit,
            root,
            invalidation: tokio::sync::watch::channel(()).0,
            cleanup: tokio_util::task::TaskTracker::new(),
            init_timeout: DEFAULT_INIT_TIMEOUT,
            turn_timeout: DEFAULT_TURN_TIMEOUT,
        })
    }
    pub fn with_init_timeout(mut self, timeout: Duration) -> Result<Self> {
        if timeout.is_zero() {
            return Err(Error::InvalidConfiguration(
                "Antigravity init timeout must be positive".into(),
            ));
        }
        self.init_timeout = timeout;
        Ok(self)
    }
    pub fn with_turn_timeout(mut self, timeout: Duration) -> Result<Self> {
        if timeout.is_zero() {
            return Err(Error::InvalidConfiguration(
                "Antigravity turn timeout must be positive".into(),
            ));
        }
        self.turn_timeout = timeout;
        Ok(self)
    }
    fn call_timeout(&self) -> Duration {
        self.init_timeout
            .saturating_add(self.turn_timeout)
            .saturating_add(CALL_TIMEOUT_OVERHEAD)
    }
    pub fn model_name(&self) -> &str {
        &self.model
    }
    async fn ensure_version_probed(&self) -> super::version::CliVersionStatus {
        self.binary.version.probe_or_refresh(&self.binary).await
    }
    fn prepare_agent(
        environment: &PreparedEnvironment,
        cwd: &Path,
        instructions: &str,
    ) -> std::io::Result<()> {
        let agent_file = cwd
            .join(".agents")
            .join("agents")
            .join(format!("{AGENT}.md"));
        let content = format!(
            "---\nname: {AGENT}\ndescription: NEKOS structured inference\nmainAgent: true\nsubagent: false\ninheritMcp: false\nexcludeDefaultComponents: true\ntools: [finish]\nskills: []\nplugins: []\nmcpServers: []\ncommandExecutionPolicy: \"off\"\n---\n# System Prompt\n{instructions}\n\n{OUTPUT_PROTOCOL}\n"
        );
        environment.write_managed_file(&agent_file, content.as_bytes())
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
        self.ensure_version_probed().await;
        // Agent instructions remain 100% static across turns so the live worker signature never breaks.
        let signature = serde_json::to_string(&(instructions, &schema, effort))?;
        let generation = self.invalidation.subscribe();
        let mut cached = hooks.take_worker().and_then(|w| match *w.process {
            crate::CliProcess::Antigravity(worker) => Some(worker),
            crate::CliProcess::Claude(_) => None,
        });
        if let Some(worker) = cached.as_mut()
            && (conversation.is_none_or(|id| id != worker.conversation_id)
                || worker.child.try_wait()?.is_some()
                || worker.signature != signature)
        {
            cached = None;
        }
        let session_reused = cached.is_some() || conversation.is_some();
        let active_messages = if is_history {
            context.messages_for_entries(sync.active_entries)
        } else {
            Vec::new()
        };
        let (bootstrap_chunks, final_input) = if is_history {
            plan_history_turns(
                &active_messages,
                cached
                    .as_ref()
                    .and_then(|w| w.reference_history.as_deref()),
                conversation.is_some(),
                sync.synced_message_count,
                &context.input.text(),
            )?
        } else {
            let delta_entries =
                &sync.active_entries[sync.synced_entry_count.min(sync.active_entries.len())..];
            plan_snapshot_turns(context, delta_entries, session_reused)?
        };
        let instructions_bytes = instructions.len() as u64;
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
                signature,
            })
            .await?
        };
        let mut initialized = !worker.conversation_id.is_empty();
        let mut total_usage = Usage::ZERO;
        let mut peak_physical: Option<u64> = None;
        let mut reference_response: Option<ModelContent> = None;
        let total_turns = bootstrap_chunks.len().saturating_add(1);
        let run_timeout = self
            .init_timeout
            .saturating_add(
                self.turn_timeout
                    .saturating_mul(u32::try_from(total_turns).unwrap_or(u32::MAX)),
            )
            .saturating_add(CALL_TIMEOUT_OVERHEAD);
        let outcome: Result<T> = tokio::time::timeout(run_timeout, async {
            for (idx, chunk_input) in bootstrap_chunks.iter().enumerate() {
                let mut state = CollectionState {
                    initialized,
                    conversation_id: worker.conversation_id.clone(),
                    reference_response: None,
                    step_usage: HashMap::new(),
                    finished: false,
                };
                let (_, chunk_usage, chunk_physical) = self
                    .collect_events::<Value>(EventCollection {
                        worker: &mut worker,
                        state: &mut state,
                        sent_input: chunk_input,
                        schema: &schema,
                        conversation,
                        hooks: &mut *hooks,
                        started,
                        retain_reference_response: false,
                        notify_initialized: idx == 0,
                        turn_resumed: idx > 0 || session_reused,
                    })
                    .await?;
                initialized = state.initialized;
                total_usage += &chunk_usage;
                if let Some(tokens) = chunk_physical {
                    peak_physical = Some(peak_physical.map_or(tokens, |prev| prev.max(tokens)));
                }
            }
            let mut state = CollectionState {
                initialized,
                conversation_id: worker.conversation_id.clone(),
                reference_response: None,
                step_usage: HashMap::new(),
                finished: false,
            };
            let (value, turn_usage, turn_physical) = self
                .collect_events::<T>(EventCollection {
                    worker: &mut worker,
                    state: &mut state,
                    sent_input: &final_input,
                    schema: &schema,
                    conversation,
                    hooks: &mut *hooks,
                    started,
                    retain_reference_response: is_history,
                    notify_initialized: bootstrap_chunks.is_empty(),
                    turn_resumed: !bootstrap_chunks.is_empty() || session_reused,
                })
                .await?;
            initialized = state.initialized;
            reference_response = state.reference_response;
            total_usage += &turn_usage;
            if let Some(tokens) = turn_physical {
                peak_physical = Some(peak_physical.map_or(tokens, |prev| prev.max(tokens)));
            }
            Ok(value)
        })
        .await
        .unwrap_or_else(|_| Err(Error::RequestTimeout("native inference timed out".into())));

        let diagnostic_tail = if outcome.is_err() {
            worker
                .diagnostics
                .cleanup_and_collect(&mut worker.child)
                .await
        } else {
            String::new()
        };
        if let Err(e) = &outcome {
            tracing::warn!(%e, %diagnostic_tail, "Antigravity inference failed");
        }
        // A missing conversation is recoverable only before any user input was sent.
        let outcome = if !initialized
            && conversation.is_some_and(|id| missing_conversation(&diagnostic_tail, id))
        {
            Err(Error::AntigravityConversationMissing(diagnostic_tail))
        } else if let Err(error) = outcome {
            let combined = if diagnostic_tail.is_empty() {
                error.to_string()
            } else {
                format!("{error}; CLI stderr: {diagnostic_tail}")
            };
            if matches!(error, Error::Antigravity(_) | Error::Io(_))
                && crate::error::is_provider_context_limit_message(None, &combined)
            {
                Err(Error::ContextLimit(Box::new(
                    crate::ContextLimitError::provider_reported(
                        BACKEND,
                        &self.model,
                        Some(self.context_limit),
                        combined,
                    ),
                )))
            } else {
                Err(error)
            }
        } else {
            outcome
        };
        let value = outcome?;
        if is_history {
            let mut expected: Vec<ModelContent> = active_messages
                .iter()
                .map(|message| (*message).clone())
                .collect();
            if append_turn_to_history {
                expected.push(ModelContent::user_text(context.input.text()));
                expected.push(reference_response.expect("validated structured response"));
            }
            worker.reference_history = Some(expected);
        }
        let conversation_id = worker.conversation_id.clone();
        let cli_version = worker.cli_version.clone();
        hooks.return_worker(crate::LiveWorker {
            process: Box::new(crate::CliProcess::Antigravity(worker)),
            generation,
        });
        Ok(Generated {
            output: ModelOutput {
                value,
                usage: total_usage,
                metrics: ModelMetrics {
                    duration_ms: super::elapsed_ms(started),
                    request_attempts: 1,
                    retry_wait_ms: 0,
                    cli_version,
                    instructions_bytes: Some(instructions_bytes),
                    session_reused: Some(session_reused),
                    cache_strategy: Some(crate::CacheStrategyKind::SingleSessionOnly),
                    prefix_cache_key: None,
                    compacted: None,
                    physical_input_tokens: peak_physical,
                    context_window: Some(self.context_limit.context_window()),
                    context_warning: None,
                },
                input: (!append_turn_to_history && is_history).then_some(final_input),
                context: (),
            },
            conversation_id,
            physical_input_tokens: peak_physical,
        })
    }
}

struct Generated<T> {
    output: ModelOutput<T>,
    conversation_id: String,
    physical_input_tokens: Option<u64>,
}

fn plan_history_turns(
    active_messages: &[&ModelContent],
    previous_in_worker: Option<&[ModelContent]>,
    resumed_conversation: bool,
    synced_message_count: usize,
    raw_input: &str,
) -> Result<(Vec<String>, String)> {
    let (retained, discard) = if let Some(previous) = previous_in_worker {
        let retained = active_messages
            .iter()
            .zip(previous)
            .take_while(|(a, b)| **a == *b)
            .count();
        (retained, previous.len() - retained)
    } else if resumed_conversation {
        (synced_message_count.min(active_messages.len()), 0)
    } else {
        (0, 0)
    };
    let inline = crate::backends::cli::history_sync_input_with_counts(
        active_messages,
        retained,
        discard,
        raw_input,
        "Antigravity",
    )?;
    if inline.len() <= MAX_INLINE_HISTORY_BYTES {
        return Ok((Vec::new(), inline));
    }
    let final_input = crate::backends::cli::history_sync_input_with_counts(
        active_messages,
        active_messages.len(),
        0,
        raw_input,
        "Antigravity",
    )?;
    if final_input.len() > MAX_INLINE_HISTORY_BYTES {
        return Err(Error::InvalidModelOutput(
            "Antigravity current input plus sync protocol exceeds the safe inline limit".into(),
        ));
    }
    let chunks = crate::backends::cli::build_history_bootstrap_chunks(
        active_messages,
        retained,
        discard,
        BOOTSTRAP_CHUNK_TARGET_BYTES,
        "Antigravity",
    )?;
    Ok((chunks, final_input))
}

fn plan_snapshot_turns(
    context: &crate::LogicalContext,
    delta_entries: &[crate::HistoryEntry],
    session_reused: bool,
) -> Result<(Vec<String>, String)> {
    let delta_text = crate::backends::cli::render_entries_for_wire(delta_entries)?;
    let tail = context.snapshot_incremental_tail(session_reused, delta_text.is_some());
    let inline = match delta_text {
        Some(mut delta) => {
            delta.push_str("\n\n");
            delta.push_str(&tail);
            delta
        }
        None => tail.clone(),
    };
    if inline.len() <= MAX_INLINE_HISTORY_BYTES {
        return Ok((Vec::new(), inline));
    }
    let final_tail = if context.authority.is_some() {
        context.snapshot_incremental_tail(true, false)
    } else {
        context.input.text().into_owned()
    };
    if final_tail.len() > MAX_INLINE_HISTORY_BYTES {
        return Err(Error::InvalidModelOutput(
            "Antigravity current input exceeds the safe inline limit".into(),
        ));
    }
    let chunks = crate::backends::cli::build_snapshot_bootstrap_chunks(
        delta_entries,
        BOOTSTRAP_CHUNK_TARGET_BYTES,
    )?;
    Ok((chunks, final_tail))
}

impl crate::SingleSessionTransport for AntigravityTransport {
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

impl crate::Backend for AntigravityTransport {
    fn cache_strategy(&self) -> crate::CacheStrategy<'_> {
        crate::CacheStrategy::SingleSessionOnly(self)
    }
    fn cache_idle_ttl(&self) -> Option<Duration> {
        crate::backend_cache_idle_ttl(self.name())
    }
    fn missing_session(&self, error: &Error) -> bool {
        matches!(error, Error::AntigravityConversationMissing(_))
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
            "{}；{}；启动超时 {}s / 生成超时 {}s",
            self.binary.summary(),
            super::version::configuration_version_summary(
                self.binary.version.cached_status().as_ref()
            ),
            self.init_timeout.as_secs(),
            self.turn_timeout.as_secs()
        ))
    }
    fn identity(&self) -> String {
        crate::types::configuration_fingerprint(
            &json!({"binary":self.binary.identity(),"cwd":self.root,"model":self.model,"effort":self.effort}),
        )
    }
    fn policy(&self) -> crate::SessionPolicy {
        crate::SessionPolicy::new(self.context_limit)
    }
}

impl AntigravityTransport {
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
                    backend: BACKEND,
                    display_name: "Antigravity",
                    default_effort: &self.effort,
                    history_protocol: HISTORY_CONTINUATION_PROTOCOL,
                    fixed_reference: crate::backends::cli::FixedReference::System,
                },
            )?;
            let result = self
                .generate::<Value>(GenerationRequest {
                    instructions: &instructions,
                    schema,
                    conversation: handle,
                    hooks: events,
                    effort,
                    is_history,
                    sync,
                    context,
                    append_turn_to_history,
                })
                .await?;
            let response = ModelContent::model_text(serde_json::to_string(&result.output.value)?);
            Ok(crate::BackendResponse {
                physical_input_tokens: result.physical_input_tokens,
                output: result.output,
                response: Some(response),
                handle: Some(result.conversation_id),
            })
        })
    }
}

fn missing_conversation(message: &str, handle: &str) -> bool {
    let expected = format!("warning: conversation \"{handle}\" not found");
    message.lines().any(|line| {
        line.trim().eq_ignore_ascii_case(&expected)
            || line.trim().eq_ignore_ascii_case("conversation not found")
            || line
                .trim()
                .eq_ignore_ascii_case("conversation does not exist")
    })
}

async fn send_input(stdin: &mut ChildStdin, input: &str) -> Result<()> {
    let message = json!({"event":"user","message":{"content":input}});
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
    signature: String,
}
impl AntigravityTransport {
    async fn spawn_worker(&self, preparation: WorkerPreparation<'_>) -> Result<Worker> {
        let WorkerPreparation {
            cleanup,
            instructions,
            schema,
            conversation,
            effort,
            signature,
        } = preparation;
        let instructions = instructions.to_owned();

        let environment = self.binary.clone();
        let (directory, ()) = crate::backends::cli::prepare_files(
            {
                let env = environment.clone();
                move || env.create_worker_directory()
            },
            &cleanup,
            move |cwd| Self::prepare_agent(&environment, cwd, &instructions),
        )
        .await?;
        let encoded_schema = serde_json::to_string(&schema)?;
        let (child, cli_version) = self
            .binary
            .spawn_versioned(|command| {
                command
                    .current_dir(directory.path())
                    .args([
                        "--input-format",
                        "stream-json",
                        "--output-format",
                        "stream-json",
                        "--agent",
                        AGENT,
                        "--disable-slash-commands",
                        "--model",
                        &self.model,
                        "--effort",
                        effort,
                        "--print-timeout",
                        "0",
                        "--json-schema",
                    ])
                    .arg(&encoded_schema)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                if let Some(id) = conversation {
                    command.arg("--conversation").arg(id);
                }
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
            .ok_or_else(|| Error::Antigravity("stdin unavailable".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error::Antigravity("stdout unavailable".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| Error::Antigravity("stderr unavailable".into()))?;
        let diagnostics = crate::backends::cli::StderrDiagnostics::spawn(stderr, BACKEND);
        Ok(Worker {
            cli_version,
            child,
            stdin,
            lines: BufReader::new(stdout).lines(),
            conversation_id: String::new(),
            signature,
            diagnostics,
            reference_history: None,
        })
    }
}

struct CollectionState {
    initialized: bool,
    conversation_id: String,
    reference_response: Option<ModelContent>,
    step_usage: HashMap<u64, (Usage, Option<u64>)>,
    finished: bool,
}
impl CollectionState {
    fn validate_init(
        &mut self,
        event: &Value,
        model: &str,
        conversation: Option<&str>,
    ) -> Result<()> {
        if self.initialized {
            return Err(Error::Antigravity("duplicate init event".into()));
        }
        event
            .get("conversation_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Antigravity("init has no conversation id".into()))?
            .clone_into(&mut self.conversation_id);
        if event.pointer("/init/agent").and_then(Value::as_str) != Some(AGENT) {
            return Err(Error::Antigravity(
                "CLI did not select the NEKOS inference agent".into(),
            ));
        }
        if event.pointer("/init/model").and_then(Value::as_str) != Some(model) {
            return Err(Error::Antigravity(
                "CLI did not use the requested model slug".into(),
            ));
        }
        // Advertised tools do not reflect Markdown agent capabilities (1.2.16).
        if conversation.is_some_and(|id| id != self.conversation_id) {
            return Err(Error::Antigravity(
                "resumed a different conversation".into(),
            ));
        }
        Ok(())
    }

    fn update_step(&mut self, event: &Value, model: &str, started: Instant) -> Result<()> {
        if !self.initialized {
            return Err(Error::Antigravity("step before init".into()));
        }
        let step = &event["step_update"];
        if let Some(id) = step.get("conversation_id").and_then(Value::as_str)
            && id != self.conversation_id
        {
            return Err(Error::Antigravity(
                "step belongs to another conversation".into(),
            ));
        }
        let kind = step.get("step_type").and_then(Value::as_str).unwrap_or("");
        if kind == "finish" && step.get("state").and_then(Value::as_str) == Some("DONE") {
            self.finished = true;
        }
        if step.get("tool_info").is_some() || step.get("subagent_info").is_some() || kind == "tool"
        {
            let name = step
                .get("tool_name")
                .and_then(Value::as_str)
                .or_else(|| step.pointer("/tool_info/name").and_then(Value::as_str))
                .unwrap_or("unknown");
            if name != "finish" || step.get("subagent_info").is_some() {
                return Err(Error::Antigravity(format!("unexpected tool call: {name}")));
            }
        }
        if step.get("state").and_then(Value::as_str) == Some("DONE")
            && let (Some(index), Some(usage)) = (
                step.get("step_index").and_then(Value::as_u64),
                step.get("usage"),
            )
        {
            let measured = usage["input_tokens"].is_u64();
            let usage = parse_usage(usage);
            if !self.step_usage.contains_key(&index) {
                tracing::debug!(
                    model = %model,
                    conversation_id = %self.conversation_id,
                    step_index = index,
                    step_type = kind,
                    elapsed_ms = started.elapsed().as_millis(),
                    input_tokens = usage.input_tokens,
                    cached_input_tokens = usage.cached_input_tokens,
                    visible_output_tokens = usage.visible_output_tokens,
                    reasoning_tokens = usage.reasoning_tokens,
                    "Antigravity generation step completed"
                );
            }
            let input = measured.then_some(usage.input_tokens);
            self.step_usage.insert(index, (usage, input));
        }
        Ok(())
    }

    fn accept_result<T: DeserializeOwned>(
        &mut self,
        result: &Value,
        schema: &Value,
        retain_reference_response: bool,
    ) -> Result<T> {
        if result.get("status").and_then(Value::as_str) != Some("SUCCESS") {
            return Err(Error::Antigravity(format!(
                "{}",
                result.get("error").unwrap_or(&result["status"])
            )));
        }
        if !self.initialized
            || result.get("conversation_id").and_then(Value::as_str)
                != Some(self.conversation_id.as_str())
        {
            return Err(Error::Antigravity("result conversation mismatch".into()));
        }
        if !self.finished {
            return Err(Error::InvalidModelOutput(format!(
                "Antigravity turn ended without calling finish; stale structured_output ignored. response: {}",
                result
                    .get("response")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
            )));
        }
        // response includes finish protocol metadata: never parse that as the payload.
        let value = result
            .get("structured_output")
            .filter(|v| !v.is_null())
            .ok_or_else(|| {
                Error::InvalidModelOutput("Antigravity returned no structured_output".into())
            })?;
        let value = structured_payload(value.clone(), schema);
        crate::backends::cli::validate_schema(&value, schema, "Antigravity")?;
        if retain_reference_response {
            self.reference_response =
                Some(ModelContent::model_text(serde_json::to_string(&value)?));
        }
        let value = T::deserialize(&value)?;
        Ok(value)
    }

    fn result_usage(&self, result: &Value, resumed: bool) -> Usage {
        if self.step_usage.is_empty() {
            if resumed {
                tracing::warn!(
                    "agy omitted per-step usage on resume; cumulative counters are not charged again"
                );
                Usage::ZERO
            } else {
                result.get("usage").map_or(Usage::ZERO, parse_usage)
            }
        } else {
            self.step_usage.values().map(|(usage, _)| usage).sum()
        }
    }

    fn physical_input_tokens(&self, result: &Value, resumed: bool) -> Option<u64> {
        if self.step_usage.is_empty() {
            if resumed {
                None
            } else {
                result
                    .get("usage")
                    .filter(|u| u["input_tokens"].is_u64())
                    .map(|u| parse_usage(u).input_tokens)
            }
        } else {
            self.step_usage
                .values()
                .filter_map(|(_, input)| *input)
                .max()
        }
    }
}

struct EventCollection<'a> {
    worker: &'a mut Worker,
    state: &'a mut CollectionState,
    sent_input: &'a str,
    schema: &'a Value,
    conversation: Option<&'a str>,
    hooks: &'a mut dyn crate::SessionEvents,
    started: Instant,
    retain_reference_response: bool,
    notify_initialized: bool,
    turn_resumed: bool,
}
impl AntigravityTransport {
    async fn collect_events<T: DeserializeOwned>(
        &self,
        collection: EventCollection<'_>,
    ) -> Result<(T, Usage, Option<u64>)> {
        let EventCollection {
            worker,
            state,
            sent_input,
            schema,
            conversation,
            hooks,
            started,
            retain_reference_response,
            notify_initialized,
            turn_resumed,
        } = collection;
        let resumed = turn_resumed;

        if state.initialized {
            if notify_initialized {
                hooks.initialized(&state.conversation_id).await?;
            }
            send_input(&mut worker.stdin, sent_input).await?;
        } else {
            let init_deadline = tokio::time::Instant::now() + self.init_timeout;
            loop {
                let line = tokio::time::timeout_at(init_deadline, worker.lines.next_line())
                    .await
                    .map_err(|_| {
                        Error::RequestTimeout(format!(
                            "Antigravity init after {} seconds",
                            self.init_timeout.as_secs()
                        ))
                    })??;
                let Some(line) = line else {
                    return Err(Error::Antigravity(
                        "CLI stdout closed before init event".into(),
                    ));
                };
                let event: Value = serde_json::from_str(&line)
                    .map_err(|e| Error::Antigravity(format!("malformed NDJSON: {e}")))?;
                match event.get("event").and_then(Value::as_str) {
                    Some("init") => {
                        state.validate_init(&event, &self.model, conversation)?;
                        hooks.initialized(&state.conversation_id).await?;
                        // Only a completed persistence hook permits sending the input.
                        state.initialized = true;
                        worker.conversation_id.clone_from(&state.conversation_id);
                        send_input(&mut worker.stdin, sent_input).await?;
                        break;
                    }
                    Some("step_update") => {
                        state.update_step(&event, &self.model, started)?;
                    }
                    Some("result") => {
                        let result = event
                            .get("result")
                            .ok_or_else(|| Error::Antigravity("missing result payload".into()))?;
                        let value =
                            state.accept_result(result, schema, retain_reference_response)?;
                        let usage = state.result_usage(result, resumed);
                        let physical_input_tokens = state.physical_input_tokens(result, resumed);
                        return Ok((value, usage, physical_input_tokens));
                    }
                    _ => {
                        tracing::debug!(%event, "ignored unknown agy event");
                    }
                }
            }
        }
        let turn_deadline = tokio::time::Instant::now() + self.turn_timeout;
        loop {
            let line = tokio::time::timeout_at(turn_deadline, worker.lines.next_line())
                .await
                .map_err(|_| {
                    Error::RequestTimeout(format!(
                        "Antigravity turn after {} seconds",
                        self.turn_timeout.as_secs()
                    ))
                })??;
            let Some(line) = line else {
                break;
            };
            let event: Value = serde_json::from_str(&line)
                .map_err(|e| Error::Antigravity(format!("malformed NDJSON: {e}")))?;
            match event.get("event").and_then(Value::as_str) {
                Some("init") => {
                    state.validate_init(&event, &self.model, conversation)?;
                }
                Some("step_update") => {
                    state.update_step(&event, &self.model, started)?;
                }
                Some("result") => {
                    let result = event
                        .get("result")
                        .ok_or_else(|| Error::Antigravity("missing result payload".into()))?;
                    let value = state.accept_result(result, schema, retain_reference_response)?;
                    tracing::debug!(model = %self.model, conversation_id = %state.conversation_id,
                            process_id = worker.child.id(),
                            conversation_reused = resumed,
                            sent_input_bytes = sent_input.len(),
                            measured_steps = state.step_usage.len(),
                            elapsed_ms = started.elapsed().as_millis(),
                            "Antigravity structured result received");
                    let usage = state.result_usage(result, resumed);
                    let physical_input_tokens = state.physical_input_tokens(result, resumed);
                    return Ok((value, usage, physical_input_tokens));
                }
                _ => {
                    tracing::debug!(%event, "ignored unknown agy event");
                }
            }
        }
        Err(Error::Antigravity(
            "CLI stdout closed without a terminal result".into(),
        ))
    }
}

#[cfg(test)]
mod structured_payload_tests {
    use super::structured_payload;
    use crate::backends::cli::validate_schema;
    use serde_json::json;

    #[test]
    fn preserves_declared_and_nested_fields() {
        let schema = json!({"type":"object", "properties":{
            "toolAction":{"type":"boolean"},
            "nested":{"type":"object"}
        }, "required":["toolAction"], "additionalProperties":false});
        let value = structured_payload(
            json!({
                "toolAction":true, "toolSummary":"Display only",
                "nested":{"toolAction":"Business data", "toolSummary":"Keep"}
            }),
            &schema,
        );
        assert_eq!(
            value,
            json!({"toolAction":true,
            "nested":{"toolAction":"Business data", "toolSummary":"Keep"}})
        );
        validate_schema(&value, &schema, "Antigravity").unwrap();
        for invalid in [
            json!({"toolAction":"wrong type"}),
            json!({"toolSummary":"missing business field"}),
        ] {
            assert!(
                validate_schema(
                    &structured_payload(invalid, &schema),
                    &schema,
                    "Antigravity"
                )
                .is_err()
            );
        }
    }
}

#[cfg(test)]
mod missing_session_tests {
    use super::missing_conversation;
    #[test]
    fn only_specific_missing_session_diagnostics_allow_recovery() {
        assert!(missing_conversation(
            "warning: conversation \"wanted\" not found",
            "wanted"
        ));
        assert!(missing_conversation("conversation not found", "wanted"));
        assert!(!missing_conversation(
            "warning: conversation \"other\" not found",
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

#[cfg(test)]
mod collection_tests {
    use super::*;

    fn state() -> CollectionState {
        CollectionState {
            initialized: false,
            conversation_id: String::new(),
            reference_response: None,
            step_usage: HashMap::new(),
            finished: false,
        }
    }

    #[test]
    fn init_validation_leaves_input_acceptance_to_the_async_hook() {
        let event = json!({"conversation_id":"session", "init":{"agent":AGENT,"model":"model"}});
        let mut state = state();
        state
            .validate_init(&event, "model", Some("session"))
            .unwrap();
        assert_eq!(state.conversation_id, "session");
        assert!(!state.initialized);
        assert!(state.validate_init(&event, "other-model", None).is_err());
        assert!(
            state
                .validate_init(&event, "model", Some("other-session"))
                .is_err()
        );
        state.initialized = true;
        assert!(
            state
                .validate_init(&event, "model", None)
                .unwrap_err()
                .to_string()
                .contains("duplicate init")
        );
    }

    #[test]
    fn steps_check_order_and_identity_and_replace_duplicate_usage() {
        let mut state = state();
        let mut event = json!({"step_update": {
            "conversation_id":"session", "step_type":"agent_response", "state":"DONE",
            "step_index":7, "usage":{"input_tokens":10,"output_tokens":2,"total_tokens":12}
        }});
        assert!(
            state
                .update_step(&event, "model", Instant::now())
                .unwrap_err()
                .to_string()
                .contains("before init")
        );
        state.initialized = true;
        state.conversation_id = "other-session".into();
        assert!(
            state
                .update_step(&event, "model", Instant::now())
                .unwrap_err()
                .to_string()
                .contains("another conversation")
        );
        state.conversation_id = "session".into();
        state.update_step(&event, "model", Instant::now()).unwrap();
        event["step_update"]["usage"]["input_tokens"] = json!(20);
        state.update_step(&event, "model", Instant::now()).unwrap();
        assert_eq!(state.step_usage.len(), 1);
        assert_eq!(
            state
                .result_usage(&json!({"usage":{"input_tokens":999}}), true)
                .input_tokens,
            20
        );
        for step in [
            json!({"step_type":"tool", "tool_name":"run_command"}),
            json!({"step_type":"tool", "tool_name":"finish", "subagent_info":{}}),
        ] {
            assert!(
                state
                    .update_step(&json!({"step_update":step}), "model", Instant::now())
                    .unwrap_err()
                    .to_string()
                    .contains("unexpected tool call")
            );
        }
    }

    #[test]
    fn results_require_finish_and_resume_does_not_charge_cumulative_usage() {
        let mut state = state();
        state.initialized = true;
        state.conversation_id = "session".into();
        let schema = json!({"type":"object","properties":{"answer":{"type":"string"}},"required":["answer"],"additionalProperties":false});
        let result = json!({"conversation_id":"session","status":"SUCCESS",
            "structured_output":{"answer":"ok","toolSummary":"display metadata"},
            "usage":{"input_tokens":99,"output_tokens":1,"total_tokens":100}});
        assert!(
            state
                .accept_result::<Value>(&result, &schema, true)
                .unwrap_err()
                .to_string()
                .contains("without calling finish")
        );
        assert!(state.reference_response.is_none());
        state
            .update_step(
                &json!({"step_update":{"step_type":"finish","state":"DONE"}}),
                "model",
                Instant::now(),
            )
            .unwrap();
        assert_eq!(
            state
                .accept_result::<Value>(&result, &schema, true)
                .unwrap(),
            json!({"answer":"ok"})
        );
        assert_eq!(
            state.reference_response,
            Some(ModelContent::model_text(r#"{"answer":"ok"}"#))
        );
        assert_eq!(state.result_usage(&result, false).input_tokens, 99);
        assert_eq!(state.result_usage(&result, true), Usage::ZERO);
        assert_eq!(state.physical_input_tokens(&result, false), Some(99));
        assert_eq!(state.physical_input_tokens(&result, true), None);
    }

    #[test]
    fn multi_step_physical_input_tokens_tracks_peak_single_step_instead_of_sum() {
        let mut state = state();
        state.initialized = true;
        state.conversation_id = "session".into();
        state
            .update_step(
                &json!({"step_update":{
                    "conversation_id":"session","step_type":"agent_response","state":"DONE",
                    "step_index":1,"usage":{"input_tokens":100_000,"cache_read_tokens":50_000,"output_tokens":500,"total_tokens":100_500}
                }}),
                "model",
                Instant::now(),
            )
            .unwrap();
        state
            .update_step(
                &json!({"step_update":{
                    "conversation_id":"session","step_type":"finish","state":"DONE",
                    "step_index":2,"usage":{"input_tokens":101_000,"cache_read_tokens":50_000,"output_tokens":200,"total_tokens":101_200}
                }}),
                "model",
                Instant::now(),
            )
            .unwrap();
        assert_eq!(state.result_usage(&json!({}), true).input_tokens, 301_000);
        assert_eq!(state.physical_input_tokens(&json!({}), true), Some(151_000));
    }

    #[test]
    fn chunked_bootstrap_splits_large_cold_seed_without_touching_instructions() {
        let mut ctx = crate::LogicalContext::snapshot("current request".into(), None);
        ctx.history = vec![
            crate::HistoryEntry::user_text("t1", "中文历史记录一。".repeat(8_000)),
            crate::HistoryEntry::user_text("t2", "中文历史记录二。".repeat(8_000)),
        ];
        let (chunks, final_input) = super::plan_snapshot_turns(&ctx, &ctx.history, false).unwrap();
        assert!(chunks.len() >= 3);
        assert!(chunks.iter().all(|c| c.len() <= super::MAX_INLINE_HISTORY_BYTES));
        assert_eq!(final_input, "current request");

        // Small warm delta stays inline with zero bootstrap chunks.
        let warm_delta = vec![crate::HistoryEntry::user_text("t3", "small turn 3")];
        let (warm_chunks, warm_input) = super::plan_snapshot_turns(&ctx, &warm_delta, true).unwrap();
        assert!(warm_chunks.is_empty());
        assert!(warm_input.contains("small turn 3"));
        assert!(warm_input.contains("current request"));

        // Large History cold seed also chunks cleanly.
        let big_msg = ModelContent::model_text("长对话内容。".repeat(12_000));
        let msgs = vec![&big_msg];
        let (hist_chunks, hist_final) =
            super::plan_history_turns(&msgs, None, false, 0, "user turn").unwrap();
        assert!(hist_chunks.len() >= 2);
        assert!(hist_chunks.iter().all(|c| c.len() <= super::MAX_INLINE_HISTORY_BYTES));
        assert!(hist_final.contains("[NEKOS_WRITER_HISTORY_SYNC retain_messages=1 discard_messages=0]"));
        assert!(hist_final.contains("[NEKOS_WRITER_HISTORY_SYNC_END append_messages=0]"));
        assert!(hist_final.contains("user turn"));
    }
}
