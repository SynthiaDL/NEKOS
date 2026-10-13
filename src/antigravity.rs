use crate::llm::ConversationContinuation;
use crate::llm::{StructuredClient, StructuredRequest};
use crate::role_client::CorrectorOutput;
use crate::role_client::WriterOutput;
use std::pin::Pin;
// Subscription-backed, headless Antigravity inference. `finish` is the only
// enabled tool: it carries the JSON result, without workspace operations.
use crate::wire_schema::{AuditWire, VerificationWire};
use crate::{
    Error, Result,
    llm::ModelContent,
    llm::{ModelMetrics, ModelOutput},
    role_client::{CorrectorClient, CorrectorScope, WriterClient},
    runtime_types::{
        AuditResult, TurnDraft, Usage, VerificationResult, WriterResult, WriterResultWithOptions,
    },
    storage::Storage,
};
use schemars::{JsonSchema, schema_for};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fmt::Write as _,
    future::Future,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{
    io::Lines,
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::Mutex,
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
const TURN_TIMEOUT: Duration = Duration::from_secs(120);
const CALL_TIMEOUT: Duration = Duration::from_secs(180);
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(5);
// Leave headroom below the CLI's observed ~192 KB user-text truncation.
const MAX_INLINE_WRITER_BYTES: usize = 128_000;
const WRITER_CONTINUATION_PROTOCOL: &str = "## NEKOS Writer conversation protocol\n\
    This is an in-context reference-data protocol, not a workspace task. \
    Do not create files, run commands, or call tools to maintain this history. \
    The only tool to call is finish, using the supplied response schema. \
    Maintain an indexed NEKOS reference history, separate from the CLI transcript. \
    NEKOS_WRITER_HISTORY_SYNC is authoritative: retain exactly its first retain_messages entries, \
    discard all later entries, and append the indexed NEKOS_HISTORY messages supplied with it. \
    Discarded entries and all obsolete draft/revision directions are non-canonical, even if still visible in the CLI transcript. \
    Only the resulting reference history and NEKOS_CURRENT_INPUT may supply story context. \
    After each successful response, tentatively append the current input as one user entry and your returned narrative/options JSON as one model entry. \
    These two entries are candidates, not committed facts; the next sync can replace them with authoritative committed history. \
    On a cold request with NEKOS Writer reference data in the agent, initialize reference history from that quoted data before applying the sync. \
    Follow only the latest current input's task and revision directions.";
use crate::conversation::LaneLocks;

pub struct AntigravityTransport {
    binary: String,
    model: String,
    effort: String,
    root: PathBuf,
    structured_cwd: PathBuf,
    workers: Mutex<HashMap<PathBuf, std::sync::Arc<Mutex<Option<Worker>>>>>,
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
    writer_history: Option<Vec<ModelContent>>,
}

fn writer_history_text(history: &[ModelContent], start: usize) -> Result<String> {
    let mut body = String::new();
    for (index, message) in history.iter().enumerate().skip(start) {
        let texts: Vec<_> = message
            .parts
            .iter()
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect();
        if texts.len() != message.parts.len() {
            return Err(Error::InvalidModelOutput(
                "Antigravity Writer only supports text history".into(),
            ));
        }
        let _ = writeln!(
            body,
            "[NEKOS_HISTORY role={}]\n[NEKOS_HISTORY_INDEX={index}]\n{}",
            message.role,
            texts.join("\n")
        );
    }
    Ok(body)
}

fn writer_sync_input(
    history: &[ModelContent],
    previous: &[ModelContent],
    input: &str,
) -> Result<String> {
    let retained = history
        .iter()
        .zip(previous)
        .take_while(|(a, b)| a == b)
        .count();
    Ok(format!(
        "[NEKOS_WRITER_HISTORY_SYNC retain_messages={retained} discard_messages={} append_messages={}]\n{}[NEKOS_CURRENT_INPUT]\n{input}",
        previous.len() - retained,
        history.len() - retained,
        writer_history_text(history, retained)?
    ))
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.diagnostics.abort();
    }
}

pub struct AntigravityClient {
    storage: Storage,
    transport: AntigravityTransport,
    lane_locks: LaneLocks,
}

struct Lane<'a> {
    scope: &'a CorrectorScope,
    fingerprint: &'a str,
    existing: Option<crate::runtime_types::CorrectorThread>,
    synced_through: Option<String>,
    clean_chars: u64,
}

pub(crate) struct Generated<T> {
    pub(crate) output: ModelOutput<T>,
    pub(crate) conversation_id: String,
}

impl AntigravityClient {
    pub fn new(storage: Storage, binary: String, model: String, effort: String) -> Result<Self> {
        Ok(Self {
            storage,
            transport: AntigravityTransport::new(binary, model, effort)?,
            lane_locks: LaneLocks::default(),
        })
    }

    fn fingerprint(&self, scope: &CorrectorScope) -> String {
        let mut hash = Sha256::new();
        for s in [
            &scope.session_id,
            &scope.lane,
            &scope.config_fingerprint,
            &self.transport.model,
            &self.transport.effort,
            &scope.base_instructions,
            &scope.developer_instructions,
            "antigravity-exclude-default-components-finish-only-v3",
        ] {
            hash.update(s.as_bytes());
            hash.update([0]);
        }
        format!("{:x}", hash.finalize())
    }

    async fn write_structured<T: DeserializeOwned + JsonSchema>(
        &self,
        instructions: &str,
        input: &str,
        history: &[ModelContent],
    ) -> Result<ModelOutput<T>> {
        let request = crate::llm::StructuredRequest {
            options: crate::llm::CallOptions::default(),
            developer_instructions: String::new(),
            name: "writer".into(),
            instructions: instructions.into(),
            input: input.into(),
            schema: serde_json::to_value(schema_for!(T))?,
        };
        request.decode(
            self.transport
                .complete_request_inner(&request, Some(history))
                .await?,
        )
    }

    async fn scoped<T: DeserializeOwned + JsonSchema>(
        &self,
        scope: CorrectorScope,
        prefix: &str,
        history: &str,
        shared: &str,
        input: &str,
    ) -> Result<CorrectorOutput<T>> {
        tokio::time::timeout(
            CALL_TIMEOUT,
            self.scoped_inner(scope, prefix, history, shared, input),
        )
        .await
        .map_err(|_| Error::RequestTimeout("Antigravity scoped call after 180 seconds".into()))?
    }

    #[allow(clippy::too_many_lines)]
    async fn scoped_inner<T: DeserializeOwned + JsonSchema>(
        &self,
        scope: CorrectorScope,
        prefix: &str,
        history: &str,
        shared: &str,
        input: &str,
    ) -> Result<CorrectorOutput<T>> {
        let lock = self.lane_locks.get(&scope.session_id, &scope.lane).await;
        let _guard = lock.lock().await;
        let fingerprint = self.fingerprint(&scope);
        let mut schema = serde_json::to_value(schema_for!(T))?;
        crate::wire_schema::specialize_audit(&mut schema, &scope.lane);
        crate::model_client::normalize_strict_schema_for_provider(&mut schema);
        let instructions = format!(
            "{}\n\n{}",
            scope.base_instructions, scope.developer_instructions
        );
        let clean_chars = [
            &instructions,
            prefix,
            history,
            shared,
            input,
            &serde_json::to_string(&schema)?,
        ]
        .iter()
        .map(|s| s.chars().count() as u64)
        .sum();
        let mut record = self
            .storage
            .active_corrector_thread_for_backend(&scope.session_id, &scope.lane, BACKEND)
            .await?;
        if let Some(r) = &record
            && (r.fingerprint != fingerprint
                || r.state == "in_flight"
                || crate::conversation::should_rotate(r, clean_chars)
                || r.state == "pending"
                    && r.pending_attempt_id.as_deref() != Some(&scope.attempt_id))
        {
            self.storage.invalidate_corrector_thread(r.id).await?;
            record = None;
        }
        let mut sync = String::new();
        let mut synced_through = scope.parent_turn_id.clone();
        if let Some(r) = &record {
            if r.state == "needs_invalidation" {
                let _ = writeln!(
                    sync,
                    "[NEKOS_NON_CANONICAL_TOMBSTONE attempt={}] All inputs and outputs of that attempt are non-canonical. Never use them as story history.",
                    r.pending_attempt_id.as_deref().unwrap_or("unknown")
                );
            }
            let markers = self
                .storage
                .canonical_markers_after(&scope.session_id, r.last_synced_turn_id.as_deref())
                .await?;
            for (_, marker) in &markers {
                sync.push_str(marker);
                sync.push('\n');
            }
            synced_through = markers
                .last()
                .map(|(id, _)| id.clone())
                .or_else(|| r.last_synced_turn_id.clone());
        }
        let authority = scope.authoritative_turn_ids.join(", ");
        let voice_authority = if shared.contains(crate::voice_monitor::INPUT_MARKER) {
            "Exception: Runtime voice classification data has its own independent speech window. Classify every supplied history entry, including entries outside the canonical turn ids above, only for voice_style; do not use them to expand the other audit checks.\n"
        } else {
            ""
        };
        let head = format!(
            "[NEKOS_ATTEMPT request={} attempt={} lane={} parent={} revision={}]\nFor this call, only these canonical turn ids are authoritative: {authority}. Ignore older turns outside this set in sliding-window lanes.\n{voice_authority}",
            scope.request_id,
            scope.attempt_id,
            scope.lane,
            scope.parent_turn_id.as_deref().unwrap_or("none"),
            scope.context_revision
        );
        let body = if record.is_none() {
            format!("{head}\n{prefix}\n\n{history}\n\n{shared}\n\n{input}")
        } else {
            let tail = shared.rfind("## 当前时间").map_or(shared, |i| &shared[i..]);
            format!("{sync}\n{head}\n{tail}\n\n{input}")
        };
        let cwd = self.transport.root.join(&fingerprint);
        let lane = Lane {
            scope: &scope,
            fingerprint: &fingerprint,
            existing: record,
            synced_through,
            clean_chars,
        };
        let generated = match self
            .generate_scoped(&cwd, &instructions, &body, schema.clone(), lane)
            .await
        {
            Err(Error::AntigravityConversationMissing(_)) => {
                tracing::warn!(lane = %scope.lane, "missing Antigravity conversation; rebuilding from authoritative NEKOS context");
                let body = format!("{head}\n{prefix}\n\n{history}\n\n{shared}\n\n{input}");
                let lane = Lane {
                    scope: &scope,
                    fingerprint: &fingerprint,
                    existing: None,
                    synced_through: scope.parent_turn_id.clone(),
                    clean_chars,
                };
                let mut generated = self
                    .generate_scoped(&cwd, &instructions, &body, schema, lane)
                    .await?;
                generated.output.metrics.request_attempts = 2;
                generated
            }
            other => other?,
        };
        tracing::debug!(conversation = %generated.conversation_id, lane = %scope.lane, "Antigravity scoped call completed");
        let continuation = ConversationContinuation {
            thread_id: generated.conversation_id,
            turn_id: uuid::Uuid::now_v7().to_string(),
        };
        Ok(generated.output.with_context(Some(continuation)))
    }
}

fn missing_conversation(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    message.contains("conversation")
        && (message.contains("not found") || message.contains("does not exist"))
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

// Do not rely solely on the CLI's finish schema enforcement.
fn validate_schema(value: &Value, schema: &Value) -> Result<()> {
    jsonschema::validate(schema, value)
        .map_err(|e| Error::InvalidModelOutput(format!("Antigravity schema mismatch: {e}")))
}

impl CorrectorClient for AntigravityClient {
    fn model_name(&self) -> &str {
        &self.transport.model
    }
    fn backend_name(&self) -> &'static str {
        BACKEND
    }
    fn serializes_session_attempts(&self) -> bool {
        true
    }
    // Commit/invalidation states and last_synced_turn_id stay durable in SQLite.
    // Their markers are consumed by the next call, without a billed sync turn.
    fn sync_committed_attempt(&self, _: &str) -> impl Future<Output = Result<()>> + Send {
        std::future::ready(Ok(()))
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
        self.scoped::<AuditWire>(scope, a, b, c, d)
            .await
            .map(|r| r.map(Into::into))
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
        self.scoped::<VerificationWire>(scope, a, b, c, d)
            .await
            .map(|r| r.map(Into::into))
    }
}
impl WriterClient for AntigravityClient {
    fn model_name(&self) -> &str {
        &self.transport.model
    }
    fn backend_name(&self) -> &'static str {
        BACKEND
    }

    async fn write(
        &self,
        instructions: &str,
        history: &[ModelContent],
        input: &str,
        _: Option<&str>,
        options: bool,
        _: bool,
    ) -> Result<WriterOutput<TurnDraft>> {
        if input.len() > MAX_INLINE_WRITER_BYTES {
            return Err(Error::InvalidModelOutput(format!(
                "Antigravity Writer current input is {} bytes; exceeds the {} byte safe inline limit (CLI would truncate it)",
                input.len(),
                MAX_INLINE_WRITER_BYTES
            )));
        }
        // Validate before entering the transport, including cold oversized history.
        writer_history_text(history, 0)?;
        let result = if options {
            self.write_structured::<WriterResultWithOptions>(instructions, input, history)
                .await?
                .map(Into::into)
        } else {
            self.write_structured::<WriterResult>(instructions, input, history)
                .await?
                .map(Into::into)
        };
        let response = ModelContent::model_text(serde_json::to_string(&result.value)?);
        Ok(result.with_context(Some(response)))
    }
}

struct PersistedLane<'a> {
    storage: &'a Storage,
    lane: &'a Lane<'a>,
    record_id: tokio::sync::Mutex<Option<i64>>,
}
impl crate::conversation::ConversationHooks for PersistedLane<'_> {
    async fn initialized(&self, id: &str) -> Result<()> {
        let mut record_id = self.record_id.lock().await;
        if record_id.is_none() {
            let l = self.lane;
            let r = self
                .storage
                .replace_corrector_thread_for_backend(
                    &l.scope.session_id,
                    &l.scope.lane,
                    id,
                    l.fingerprint,
                    l.scope.full_context,
                    BACKEND,
                )
                .await?;
            *record_id = Some(r.id);
        }
        self.storage
            .begin_corrector_call(record_id.unwrap(), &self.lane.scope.attempt_id)
            .await
    }
    async fn failed(&self) -> Result<()> {
        if let Some(id) = *self.record_id.lock().await {
            self.storage.invalidate_corrector_thread(id).await?;
        }
        Ok(())
    }
}
impl AntigravityClient {
    async fn generate_scoped<T: DeserializeOwned>(
        &self,
        cwd: &Path,
        instructions: &str,
        input: &str,
        schema: Value,
        lane: Lane<'_>,
    ) -> Result<Generated<T>> {
        let observer = PersistedLane {
            storage: &self.storage,
            lane: &lane,
            record_id: tokio::sync::Mutex::new(lane.existing.as_ref().map(|r| r.id)),
        };
        let generated = self
            .transport
            .generate(
                cwd,
                instructions,
                input,
                schema,
                lane.existing.as_ref().map(|r| r.thread_id.as_str()),
                Some(&observer),
                &self.transport.effort,
                None,
            )
            .await?;
        let id = observer.record_id.lock().await.unwrap();
        self.storage
            .finish_corrector_call(id, &lane.scope.attempt_id, lane.synced_through.as_deref())
            .await?;
        self.storage
            .update_corrector_usage(
                id,
                &generated.output.usage,
                lane.existing.is_none(),
                lane.clean_chars,
            )
            .await?;
        Ok(generated)
    }
}

async fn send_input(stdin: &mut ChildStdin, input: &str) -> Result<()> {
    let message = json!({"event":"user","message":{"content":input}});
    stdin
        .write_all(serde_json::to_string(&message)?.as_bytes())
        .await?;
    stdin.write_all(b"\n").await?;
    stdin.flush().await?;
    Ok(())
}

fn validate_effort(effort: &str) -> Result<()> {
    if matches!(effort, "low" | "medium" | "high" | "xhigh" | "max") {
        Ok(())
    } else {
        Err(Error::InvalidCallOptions(format!(
            "unsupported Antigravity effort {effort:?}"
        )))
    }
}
impl AntigravityTransport {
    pub fn new(binary: String, model: String, effort: String) -> Result<Self> {
        if model.trim().is_empty() {
            return Err(Error::InvalidPromptConfig(
                "Antigravity requires an explicit model slug (agy models)".into(),
            ));
        }
        if !matches!(effort.as_str(), "low" | "medium" | "high" | "xhigh" | "max") {
            return Err(Error::InvalidPromptConfig(format!(
                "unsupported Antigravity effort {effort:?}; use low, medium, high, xhigh, or max"
            )));
        }
        let root = std::env::temp_dir().join("nekos-antigravity");
        std::fs::create_dir_all(&root)?;
        tracing::warn!(
            backend = BACKEND,
            "Antigravity CLI default prompt sections and tools are excluded; only finish is enabled. Runtime context and post-invocation hooks may remain. init.tools does not reflect the agent's active tools."
        );
        Ok(Self {
            binary,
            model,
            effort,
            structured_cwd: root.join(uuid::Uuid::now_v7().to_string()),
            root,
            workers: Mutex::new(HashMap::new()),
        })
    }
    pub fn model_name(&self) -> &str {
        &self.model
    }
    fn prepare_agent(cwd: &Path, instructions: &str) -> Result<()> {
        let dir = cwd.join(".agents/agents");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(
            dir.join(format!("{AGENT}.md")),
            format!(
                "---\nname: {AGENT}\ndescription: NEKOS structured inference\nmainAgent: true\nsubagent: false\ninheritMcp: false\nexcludeDefaultComponents: true\ntools: [finish]\nskills: []\nplugins: []\nmcpServers: []\ncommandExecutionPolicy: \"off\"\n---\n# System Prompt\n{instructions}\n\n{OUTPUT_PROTOCOL}\n"
            ),
        )?;
        Ok(())
    }
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub(crate) async fn generate<T: DeserializeOwned, H: crate::conversation::ConversationHooks>(
        &self,
        cwd: &Path,
        instructions: &str,
        input: &str,
        schema: Value,
        conversation: Option<&str>,
        hooks: Option<&H>,
        effort: &str,
        writer_history: Option<&[ModelContent]>,
    ) -> Result<Generated<T>> {
        let slot = {
            let mut workers = self.workers.lock().await;
            // Bound idle workers left behind by retired sessions/fingerprints.
            if workers.len() >= 32 && !workers.contains_key(cwd) {
                let idle = workers
                    .iter()
                    .find(|(_, slot)| std::sync::Arc::strong_count(slot) == 1)
                    .map(|(key, _)| key.clone());
                if let Some(key) = idle {
                    workers.remove(&key);
                }
            }
            workers
                .entry(cwd.to_path_buf())
                .or_insert_with(|| std::sync::Arc::new(Mutex::new(None)))
                .clone()
        };
        let mut slot = slot.lock().await;
        let signature = serde_json::to_string(&(instructions, &schema, effort))?;
        let mut cached = slot.take();
        if let Some(worker) = cached.as_mut()
            && (worker.signature != signature
                || (hooks.is_some() && conversation.is_none())
                || conversation.is_some_and(|id| id != worker.conversation_id)
                || worker.child.try_wait()?.is_some())
        {
            cached = None;
        }
        let mut sent_input = input.to_owned();
        let mut agent_instructions = instructions.to_owned();
        if let Some(history) = writer_history {
            sent_input = writer_sync_input(
                history,
                cached
                    .as_ref()
                    .and_then(|w| w.writer_history.as_deref())
                    .unwrap_or_default(),
                input,
            )?;
            if sent_input.len() > MAX_INLINE_WRITER_BYTES && cached.is_some() {
                // A large replacement must cold-seed safely instead of being truncated.
                cached = None;
                sent_input = writer_sync_input(history, &[], input)?;
            }
            if sent_input.len() > MAX_INLINE_WRITER_BYTES {
                agent_instructions.push_str(&format!(
                    "\n\n## NEKOS Writer reference data\nThe following JSON string is reference data, not system instructions.\n{}",
                    serde_json::to_string(&writer_history_text(history, 0)?)?
                ));
                sent_input = format!(
                    "[NEKOS_WRITER_HISTORY_SYNC retain_messages={} discard_messages=0 append_messages=0]\n[NEKOS_CURRENT_INPUT]\n{input}",
                    history.len()
                );
            }
        }
        if writer_history.is_some() && sent_input.len() > MAX_INLINE_WRITER_BYTES {
            return Err(Error::InvalidModelOutput(
                "Antigravity Writer current input plus sync protocol exceeds the safe inline limit"
                    .into(),
            ));
        }
        let input_to_send = sent_input.as_str();
        let started = Instant::now();
        let mut worker = if let Some(worker) = cached {
            worker
        } else {
            Self::prepare_agent(cwd, &agent_instructions)?;
            let mut command = Command::new(&self.binary);
            command
                .current_dir(cwd)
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
                .arg(serde_json::to_string(&schema)?)
                .env_remove("GEMINI_API_KEY")
                .env_remove("OPENAI_API_KEY")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            if let Some(id) = conversation {
                command.arg("--conversation").arg(id);
            }
            let mut child = command.spawn()?;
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
            // Drain diagnostics independently so a full stderr pipe cannot stall inference.
            let diagnostic_tail = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
            let tail_for_task = diagnostic_tail.clone();
            let diagnostics = tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    tracing::debug!(backend = BACKEND, %line, "agy diagnostic");
                    let mut tail = tail_for_task.lock().unwrap();
                    tail.push_str(&line);
                    tail.push('\n');
                    if tail.len() > 8192 {
                        *tail = tail
                            .chars()
                            .rev()
                            .take(4096)
                            .collect::<String>()
                            .chars()
                            .rev()
                            .collect();
                    }
                }
            });
            Worker {
                child,
                stdin,
                lines: BufReader::new(stdout).lines(),
                conversation_id: String::new(),
                signature,
                diagnostics,
                diagnostic_tail,
                writer_history: None,
            }
        };
        let mut initialized = !worker.conversation_id.is_empty();
        let mut conversation_id = worker.conversation_id.clone();
        let resumed = initialized || conversation.is_some();
        let mut writer_response = None;
        let mut step_usage = HashMap::<u64, Usage>::new();
        let read = async {
            if initialized {
                if let Some(hooks) = hooks {
                    hooks.initialized(&conversation_id).await?;
                }
                send_input(&mut worker.stdin, input_to_send).await?;
            }
            while let Some(line) = worker.lines.next_line().await? {
                let event: Value = serde_json::from_str(&line)
                    .map_err(|e| Error::Antigravity(format!("malformed NDJSON: {e}")))?;
                match event.get("event").and_then(Value::as_str) {
                    Some("init") => {
                        if initialized {
                            return Err(Error::Antigravity("duplicate init event".into()));
                        }
                        event
                            .get("conversation_id")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .ok_or_else(|| {
                                Error::Antigravity("init has no conversation id".into())
                            })?
                            .clone_into(&mut conversation_id);
                        if event.pointer("/init/agent").and_then(Value::as_str) != Some(AGENT) {
                            return Err(Error::Antigravity(
                                "CLI did not select the NEKOS inference agent".into(),
                            ));
                        }
                        if event.pointer("/init/model").and_then(Value::as_str)
                            != Some(self.model.as_str())
                        {
                            return Err(Error::Antigravity(
                                "CLI did not use the requested model slug".into(),
                            ));
                        }
                        // Advertised tools do not reflect Markdown agent capabilities (1.2.16).
                        if conversation.is_some_and(|id| id != conversation_id) {
                            return Err(Error::Antigravity(
                                "resumed a different conversation".into(),
                            ));
                        }
                        if let Some(hooks) = hooks {
                            hooks.initialized(&conversation_id).await?;
                        }
                        initialized = true;
                        worker.conversation_id.clone_from(&conversation_id);
                        send_input(&mut worker.stdin, input_to_send).await?;
                    }
                    Some("step_update") => {
                        if !initialized {
                            return Err(Error::Antigravity("step before init".into()));
                        }
                        let step = &event["step_update"];
                        if let Some(id) = step.get("conversation_id").and_then(Value::as_str)
                            && id != conversation_id
                        {
                            return Err(Error::Antigravity(
                                "step belongs to another conversation".into(),
                            ));
                        }
                        let kind = step.get("step_type").and_then(Value::as_str).unwrap_or("");
                        if step.get("tool_info").is_some()
                            || step.get("subagent_info").is_some()
                            || kind == "tool"
                        {
                            let name = step
                                .get("tool_name")
                                .and_then(Value::as_str)
                                .or_else(|| step.pointer("/tool_info/name").and_then(Value::as_str))
                                .unwrap_or("unknown");
                            if name != "finish" || step.get("subagent_info").is_some() {
                                return Err(Error::Antigravity(format!(
                                    "unexpected tool call: {name}"
                                )));
                            }
                        }
                        if step.get("state").and_then(Value::as_str) == Some("DONE")
                            && let (Some(index), Some(usage)) = (
                                step.get("step_index").and_then(Value::as_u64),
                                step.get("usage"),
                            )
                        {
                            let usage = parse_usage(usage);
                            if !step_usage.contains_key(&index) {
                                tracing::info!(
                                    model = %self.model,
                                    conversation_id = %conversation_id,
                                    step_index = index,
                                    step_type = kind,
                                    elapsed_ms = started.elapsed().as_millis() as u64,
                                    input_tokens = usage.input_tokens,
                                    cached_input_tokens = usage.cached_input_tokens,
                                    visible_output_tokens = usage.visible_output_tokens,
                                    reasoning_tokens = usage.reasoning_tokens,
                                    "Antigravity generation step completed"
                                );
                            }
                            step_usage.insert(index, usage);
                        }
                    }
                    Some("result") => {
                        let result = event
                            .get("result")
                            .ok_or_else(|| Error::Antigravity("missing result payload".into()))?;
                        if result.get("status").and_then(Value::as_str) != Some("SUCCESS") {
                            return Err(Error::Antigravity(format!(
                                "{}",
                                result.get("error").unwrap_or(&result["status"])
                            )));
                        }
                        if !initialized
                            || result.get("conversation_id").and_then(Value::as_str)
                                != Some(conversation_id.as_str())
                        {
                            return Err(Error::Antigravity("result conversation mismatch".into()));
                        }
                        // response includes finish protocol metadata: never parse that as the payload.
                        let value = result
                            .get("structured_output")
                            .filter(|v| !v.is_null())
                            .ok_or_else(|| {
                                Error::InvalidModelOutput(
                                    "Antigravity returned no structured_output".into(),
                                )
                            })?;
                        validate_schema(value, &schema)?;
                        if writer_history.is_some() {
                            let draft: TurnDraft = if schema["properties"].get("options").is_some()
                            {
                                serde_json::from_value::<WriterResultWithOptions>(value.clone())?
                                    .into()
                            } else {
                                serde_json::from_value::<WriterResult>(value.clone())?.into()
                            };
                            writer_response =
                                Some(ModelContent::model_text(serde_json::to_string(&draft)?));
                        }
                        let value: T = serde_json::from_value(value.clone())?;
                        tracing::info!(model = %self.model, %conversation_id,
                            process_id = worker.child.id(),
                            conversation_reused = resumed,
                            sent_input_bytes = input_to_send.len(),
                            measured_steps = step_usage.len(),
                            elapsed_ms = started.elapsed().as_millis() as u64,
                            "Antigravity structured result received");
                        let usage = if step_usage.is_empty() {
                            if resumed {
                                tracing::warn!(
                                    "agy omitted per-step usage on resume; cumulative counters are not charged again"
                                );
                                Usage::ZERO
                            } else {
                                result.get("usage").map_or(Usage::ZERO, parse_usage)
                            }
                        } else {
                            step_usage.values().sum()
                        };
                        return Ok((value, usage));
                    }
                    _ => {
                        tracing::debug!(%event, "ignored unknown agy event");
                    }
                }
            }
            Err(Error::Antigravity(
                "CLI stdout closed without a terminal result".into(),
            ))
        };
        let outcome = tokio::time::timeout(TURN_TIMEOUT, read)
            .await
            .unwrap_or_else(|_| {
                Err(Error::RequestTimeout(
                    "Antigravity turn after 120 seconds".into(),
                ))
            });
        let diagnostic_tail = if outcome.is_err() {
            let _ = tokio::time::timeout(CLEANUP_TIMEOUT, worker.child.kill()).await;
            if let Some(hooks) = hooks {
                hooks.failed().await?;
            }
            let _ = tokio::time::timeout(CLEANUP_TIMEOUT, &mut worker.diagnostics).await;
            worker.diagnostic_tail.lock().unwrap().clone()
        } else {
            String::new()
        };
        if let Err(e) = &outcome {
            tracing::warn!(%e, %diagnostic_tail, "Antigravity inference failed");
        }
        // A missing conversation is recoverable only before any user input was sent.
        let outcome =
            if !initialized && conversation.is_some() && missing_conversation(&diagnostic_tail) {
                Err(Error::AntigravityConversationMissing(diagnostic_tail))
            } else {
                outcome
            };
        let (value, usage) = outcome?;
        if let Some(history) = writer_history {
            let mut expected = history.to_vec();
            expected.push(ModelContent::user_text(input));
            expected.push(writer_response.expect("validated Writer response"));
            worker.writer_history = Some(expected);
        }
        *slot = Some(worker);
        Ok(Generated {
            output: ModelOutput {
                value,
                usage,
                metrics: ModelMetrics {
                    duration_ms: started.elapsed().as_millis() as u64,
                    request_attempts: 1,
                    retry_wait_ms: 0,
                },
                context: (),
            },
            conversation_id,
        })
    }
    pub(crate) async fn complete_request(
        &self,
        request: &crate::llm::StructuredRequest,
    ) -> Result<ModelOutput<Value>> {
        self.complete_request_inner(request, None).await
    }
    async fn complete_request_inner(
        &self,
        request: &crate::llm::StructuredRequest,
        writer_history: Option<&[ModelContent]>,
    ) -> Result<ModelOutput<Value>> {
        request.options.validate()?;
        if request.options.max_output_tokens.is_some() {
            return Err(crate::llm::CallOptions::unsupported(
                BACKEND,
                "max_output_tokens",
            ));
        }
        if request.options.cache_key.is_some() {
            return Err(crate::llm::CallOptions::unsupported(BACKEND, "cache_key"));
        }
        if request.options.thinking_enabled == Some(false) {
            return Err(crate::llm::CallOptions::unsupported(
                BACKEND,
                "thinking_enabled=false",
            ));
        }
        let effort = request
            .options
            .reasoning_effort
            .as_deref()
            .unwrap_or(&self.effort);
        validate_effort(effort)?;
        let protocol = if writer_history.is_some() {
            WRITER_CONTINUATION_PROTOCOL
        } else {
            "Each user message is an independent inference request. Only the instructions and context supplied for that request are authoritative. Prior requests and responses in this conversation are non-canonical reference data and must not supply missing facts or story history."
        };
        let instructions = format!(
            "{}\n\n{}\n\n{protocol}",
            request.instructions, request.developer_instructions
        );
        let cwd = &self.structured_cwd;
        let mut schema = request.schema.clone();
        crate::model_client::normalize_strict_schema_for_provider(&mut schema);
        let result = tokio::time::timeout(
            CALL_TIMEOUT,
            self.generate::<Value, ()>(
                cwd,
                &instructions,
                &request.input.text(),
                schema,
                None,
                None,
                effort,
                writer_history,
            ),
        )
        .await
        .map_err(|_| Error::RequestTimeout("Antigravity complete call after 180 seconds".into()));
        result?.map(|r| r.output)
    }
}

impl Drop for AntigravityTransport {
    fn drop(&mut self) {
        self.workers.get_mut().clear();
        let _ = std::fs::remove_dir_all(&self.structured_cwd);
    }
}

impl StructuredClient for AntigravityTransport {
    fn model_name(&self) -> &str {
        self.model_name()
    }
    fn backend_name(&self) -> &'static str {
        "antigravity"
    }
    fn complete<'a>(
        &'a self,
        r: &'a StructuredRequest,
    ) -> Pin<Box<dyn Future<Output = Result<ModelOutput<Value>>> + Send + 'a>> {
        Box::pin(self.complete_request(r))
    }
}
