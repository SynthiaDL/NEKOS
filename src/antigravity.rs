//! Subscription-backed, headless Antigravity inference. `finish` is the only
//! enabled tool: it carries the JSON result, without workspace operations.
use crate::{
    Error, Result,
    model_client::{
        CacheOutput, CorrectorClient, CorrectorContinuation, CorrectorScope, ModelMetrics,
        ModelOutput, WriterCacheMode, WriterClient,
    },
    runtime_types::{
        AuditResult, TurnDraft, Usage, VerificationResult, WriterContent, WriterResult,
        WriterResultWithOptions,
    },
    storage::Storage,
};
use schemars::{JsonSchema, schema_for};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fmt::Write as _,
    future::Future,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::Mutex,
};

const BACKEND: &str = "antigravity";
const AGENT: &str = "nekos-inference";
const TURN_TIMEOUT: Duration = Duration::from_secs(120);
const CALL_TIMEOUT: Duration = Duration::from_secs(180);
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(5);
type LaneLocks = Mutex<HashMap<(String, String), Arc<Mutex<()>>>>;

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AuditWire {
    requires_revision: bool,
    review: String,
    #[serde(default)]
    elapsed_minutes: Option<u32>,
}
#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct VerificationWire {
    passed: bool,
    review: String,
}

pub struct AntigravityClient {
    storage: Storage,
    binary: String,
    model: String,
    effort: String,
    root: PathBuf,
    lane_locks: LaneLocks,
}

struct Lane<'a> {
    scope: &'a CorrectorScope,
    fingerprint: &'a str,
    existing: Option<crate::runtime_types::CorrectorThread>,
    synced_through: Option<String>,
    clean_chars: u64,
}

struct Generated<T> {
    output: ModelOutput<T>,
    conversation_id: String,
}

impl AntigravityClient {
    pub fn new(storage: Storage, binary: String, model: String, effort: String) -> Result<Self> {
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
            storage,
            binary,
            model,
            effort,
            root,
            lane_locks: Mutex::new(HashMap::new()),
        })
    }

    fn fingerprint(&self, scope: &CorrectorScope) -> String {
        let mut hash = Sha256::new();
        for s in [
            &scope.session_id,
            &scope.lane,
            &scope.config_fingerprint,
            &self.model,
            &self.effort,
            &scope.base_instructions,
            &scope.developer_instructions,
            "antigravity-exclude-default-components-finish-only-v2",
        ] {
            hash.update(s.as_bytes());
            hash.update([0]);
        }
        format!("{:x}", hash.finalize())
    }

    fn prepare_agent(cwd: &Path, instructions: &str) -> Result<()> {
        let dir = cwd.join(".agents/agents");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(
            dir.join(format!("{AGENT}.md")),
            format!(
                "---\nname: {AGENT}\ndescription: NEKOS structured inference\nmainAgent: true\nsubagent: false\ninheritMcp: false\nexcludeDefaultComponents: true\ntools: [finish]\nskills: []\nplugins: []\nmcpServers: []\ncommandExecutionPolicy: \"off\"\n---\n# System Prompt\n{instructions}\n"
            ),
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    async fn generate<T: DeserializeOwned>(
        &self,
        cwd: &Path,
        instructions: &str,
        input: &str,
        schema: Value,
        mut lane: Option<Lane<'_>>,
    ) -> Result<Generated<T>> {
        Self::prepare_agent(cwd, instructions)?;
        let started = Instant::now();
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
                &self.effort,
                "--print-timeout",
                "120s",
                "--json-schema",
            ])
            .arg(serde_json::to_string(&schema)?)
            .env_remove("GEMINI_API_KEY")
            .env_remove("OPENAI_API_KEY")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(record) = lane.as_ref().and_then(|l| l.existing.as_ref()) {
            command.arg("--conversation").arg(&record.thread_id);
        }
        let mut child = command.spawn()?;
        let mut stdin = Some(
            child
                .stdin
                .take()
                .ok_or_else(|| Error::Antigravity("stdin unavailable".into()))?,
        );
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error::Antigravity("stdout unavailable".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| Error::Antigravity("stderr unavailable".into()))?;
        // Drain diagnostics independently so a full stderr pipe cannot stall inference.
        let mut diagnostics = tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            let mut tail = String::new();
            while let Ok(Some(line)) = lines.next_line().await {
                tracing::debug!(backend = BACKEND, %line, "agy diagnostic");
                tail.push_str(&line);
                tail.push('\n');
                if tail.len() > 8192 {
                    tail = tail
                        .chars()
                        .rev()
                        .take(4096)
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect();
                }
            }
            tail
        });
        let mut lines = BufReader::new(stdout).lines();
        let mut initialized = false;
        let mut conversation_id = String::new();
        let mut step_usage = HashMap::<u64, Usage>::new();
        let mut record_id = lane
            .as_ref()
            .and_then(|l| l.existing.as_ref())
            .map(|r| r.id);
        let read = async {
            while let Some(line) = lines.next_line().await? {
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
                        if let Some(l) = lane.as_mut() {
                            if let Some(r) = &l.existing {
                                if conversation_id != r.thread_id {
                                    return Err(Error::Antigravity(
                                        "resumed a different conversation".into(),
                                    ));
                                }
                            } else {
                                let r = self
                                    .storage
                                    .replace_corrector_thread_for_backend(
                                        &l.scope.session_id,
                                        &l.scope.lane,
                                        &conversation_id,
                                        l.fingerprint,
                                        l.scope.full_context,
                                        BACKEND,
                                    )
                                    .await?;
                                record_id = Some(r.id);
                            }
                            self.storage
                                .begin_corrector_call(record_id.unwrap(), &l.scope.attempt_id)
                                .await?;
                        }
                        initialized = true;
                        let message = json!({"event":"user","message":{"content":input}});
                        let mut input_stdin = stdin.take().unwrap();
                        input_stdin
                            .write_all(serde_json::to_string(&message)?.as_bytes())
                            .await?;
                        input_stdin.write_all(b"\n").await?;
                        input_stdin.flush().await?;
                        drop(input_stdin);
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
                            step_usage.insert(index, parse_usage(usage));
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
                        validate_schema(value, &schema, &schema)?;
                        let value: T = serde_json::from_value(value.clone())?;
                        let usage = if step_usage.is_empty() {
                            if lane.as_ref().is_some_and(|l| l.existing.is_some()) {
                                tracing::warn!(
                                    "agy omitted per-step usage on resume; cumulative counters are not charged again"
                                );
                                Usage::ZERO
                            } else {
                                result.get("usage").map_or(Usage::ZERO, parse_usage)
                            }
                        } else {
                            sum_usage(step_usage.values())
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
        let outcome = match outcome {
            Ok(value) => match tokio::time::timeout(CLEANUP_TIMEOUT, child.wait()).await {
                Ok(Ok(status)) if status.success() => Ok(value),
                Ok(Ok(status)) => Err(Error::Antigravity(format!("CLI exited with {status}"))),
                Ok(Err(e)) => Err(e.into()),
                Err(_) => Err(Error::RequestTimeout("Antigravity process cleanup".into())),
            },
            Err(e) => Err(e),
        };
        if outcome.is_err() {
            let _ = tokio::time::timeout(CLEANUP_TIMEOUT, child.kill()).await;
            if let Some(id) = record_id {
                self.storage.invalidate_corrector_thread(id).await?;
            }
        }
        let diagnostic_tail =
            if let Ok(Ok(s)) = tokio::time::timeout(CLEANUP_TIMEOUT, &mut diagnostics).await {
                s
            } else {
                diagnostics.abort();
                String::new()
            };
        if let Err(e) = &outcome {
            tracing::warn!(%e, %diagnostic_tail, "Antigravity inference failed");
        }
        // A missing conversation is recoverable only before any user input was sent.
        let outcome = if !initialized
            && lane.as_ref().is_some_and(|l| l.existing.is_some())
            && missing_conversation(&diagnostic_tail)
        {
            Err(Error::AntigravityConversationMissing(diagnostic_tail))
        } else {
            outcome
        };
        let (value, usage) = outcome?;
        let continuation = if let Some(l) = lane {
            let id = record_id.unwrap();
            self.storage
                .finish_corrector_call(id, &l.scope.attempt_id, l.synced_through.as_deref())
                .await?;
            self.storage
                .update_corrector_usage(id, &usage, l.existing.is_none(), l.clean_chars)
                .await?;
            Some(CorrectorContinuation {
                thread_id: conversation_id.clone(),
                turn_id: uuid::Uuid::now_v7().to_string(),
                lane: l.scope.lane.clone(),
            })
        } else {
            None
        };
        Ok(Generated {
            output: ModelOutput {
                value,
                usage,
                metrics: ModelMetrics {
                    duration_ms: started.elapsed().as_millis() as u64,
                    request_attempts: 1,
                    retry_wait_ms: 0,
                },
                response: None,
                continuation,
            },
            conversation_id,
        })
    }

    pub(crate) async fn direct_structured<T: DeserializeOwned + JsonSchema>(
        &self,
        instructions: &str,
        input: &str,
    ) -> Result<ModelOutput<T>> {
        let cwd = self.root.join(uuid::Uuid::now_v7().to_string());
        let mut schema = serde_json::to_value(schema_for!(T))?;
        crate::activity_planner::specialize_schema(&mut schema, input);
        crate::model_client::normalize_strict_schema_for_provider(&mut schema);
        let result = tokio::time::timeout(
            CALL_TIMEOUT,
            self.generate(&cwd, instructions, input, schema, None),
        )
        .await
        .map_err(|_| Error::RequestTimeout("Antigravity complete call after 180 seconds".into()))?;
        let _ = std::fs::remove_dir_all(&cwd);
        result.map(|r| r.output)
    }

    async fn scoped<T: DeserializeOwned + JsonSchema>(
        &self,
        scope: CorrectorScope,
        prefix: &str,
        history: &str,
        shared: &str,
        input: &str,
    ) -> Result<ModelOutput<T>> {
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
    ) -> Result<ModelOutput<T>> {
        let lock = {
            let mut locks = self.lane_locks.lock().await;
            Arc::clone(
                locks
                    .entry((scope.session_id.clone(), scope.lane.clone()))
                    .or_insert_with(|| Arc::new(Mutex::new(()))),
            )
        };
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
                || crate::codex_app_server::should_rotate(r, clean_chars)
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
        let head = format!(
            "[NEKOS_ATTEMPT request={} attempt={} lane={} parent={} revision={}]\nFor this call, only these canonical turn ids are authoritative: {authority}. Ignore older turns outside this set in sliding-window lanes.\n",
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
        let cwd = self.root.join(&fingerprint);
        let lane = Lane {
            scope: &scope,
            fingerprint: &fingerprint,
            existing: record,
            synced_through,
            clean_chars,
        };
        let generated = match self
            .generate(&cwd, &instructions, &body, schema.clone(), Some(lane))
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
                    .generate(&cwd, &instructions, &body, schema, Some(lane))
                    .await?;
                generated.output.metrics.request_attempts = 2;
                generated
            }
            other => other?,
        };
        tracing::debug!(conversation = %generated.conversation_id, lane = %scope.lane, "Antigravity scoped call completed");
        Ok(generated.output)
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
fn sum_usage<'a>(values: impl Iterator<Item = &'a Usage>) -> Usage {
    let mut sum = Usage::ZERO;
    for v in values {
        sum.input_tokens += v.input_tokens;
        sum.cached_input_tokens += v.cached_input_tokens;
        sum.cache_write_input_tokens += v.cache_write_input_tokens;
        sum.output_tokens += v.output_tokens;
        sum.visible_output_tokens += v.visible_output_tokens;
        sum.reasoning_tokens += v.reasoning_tokens;
        sum.total_tokens += v.total_tokens;
    }
    sum
}

// Do not rely solely on the CLI's finish schema enforcement.
fn validate_schema(value: &Value, schema: &Value, _: &Value) -> Result<()> {
    jsonschema::validate(schema, value)
        .map_err(|e| Error::InvalidModelOutput(format!("Antigravity schema mismatch: {e}")))
}

impl CorrectorClient for AntigravityClient {
    fn model_name(&self) -> &str {
        &self.model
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
    fn audit(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &str,
        _: &str,
    ) -> impl Future<Output = Result<ModelOutput<AuditResult>>> + Send {
        std::future::ready(Err(Error::Antigravity("scoped audit required".into())))
    }
    fn verify(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &str,
        _: &str,
    ) -> impl Future<Output = Result<ModelOutput<VerificationResult>>> + Send {
        std::future::ready(Err(Error::Antigravity(
            "scoped verification required".into(),
        )))
    }
    async fn audit_scoped(
        &self,
        scope: CorrectorScope,
        a: &str,
        b: &str,
        c: &str,
        d: &str,
        _: &str,
    ) -> Result<ModelOutput<AuditResult>> {
        self.scoped::<AuditWire>(scope, a, b, c, d).await.map(|r| {
            r.map(|v| AuditResult {
                requires_revision: v.requires_revision,
                review: v.review,
                elapsed_minutes: v.elapsed_minutes,
            })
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
    ) -> Result<ModelOutput<VerificationResult>> {
        self.scoped::<VerificationWire>(scope, a, b, c, d)
            .await
            .map(|r| {
                r.map(|v| VerificationResult {
                    passed: v.passed,
                    review: v.review,
                })
            })
    }
}
impl WriterClient for AntigravityClient {
    fn model_name(&self) -> &str {
        &self.model
    }
    fn backend_name(&self) -> &'static str {
        BACKEND
    }
    fn cache_mode(&self) -> WriterCacheMode {
        WriterCacheMode::Inline
    }
    fn create_cache(
        &self,
        _: &str,
        _: &[WriterContent],
        _: &str,
        _: u64,
    ) -> impl Future<Output = Result<CacheOutput>> + Send {
        std::future::ready(Err(Error::InvalidPromptConfig(
            "Antigravity uses inline history".into(),
        )))
    }
    fn renew_cache(&self, _: &str, _: u64) -> impl Future<Output = Result<CacheOutput>> + Send {
        std::future::ready(Err(Error::InvalidPromptConfig(
            "Antigravity uses inline history".into(),
        )))
    }
    fn count_tokens(&self, _: &[WriterContent]) -> impl Future<Output = Result<u64>> + Send {
        std::future::ready(Err(Error::InvalidPromptConfig(
            "Antigravity has no token-count endpoint".into(),
        )))
    }
    async fn write(
        &self,
        instructions: &str,
        history: &[WriterContent],
        input: &str,
        _: Option<&str>,
        options: bool,
        _: bool,
    ) -> Result<ModelOutput<TurnDraft>> {
        let mut body = String::new();
        for message in history {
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
                "[NEKOS_HISTORY role={}]\n{}",
                message.role,
                texts.join("\n")
            );
        }
        body.push_str("[NEKOS_CURRENT_INPUT]\n");
        body.push_str(input);
        let mut result = if options {
            self.direct_structured::<WriterResultWithOptions>(instructions, &body)
                .await?
                .map(Into::into)
        } else {
            self.direct_structured::<WriterResult>(instructions, &body)
                .await?
                .map(Into::into)
        };
        result.response = Some(WriterContent::model_text(serde_json::to_string(
            &result.value,
        )?));
        Ok(result)
    }
}
impl crate::activity_planner::ActivityPlannerClient for AntigravityClient {
    fn model_name(&self) -> &str {
        &self.model
    }
    fn backend_name(&self) -> &'static str {
        BACKEND
    }
    fn plan<'a>(
        &'a self,
        instructions: &'a str,
        input: &'a str,
    ) -> std::pin::Pin<
        Box<
            dyn Future<Output = Result<ModelOutput<crate::activity_planner::PlannerOutput>>>
                + Send
                + 'a,
        >,
    > {
        Box::pin(self.direct_structured(instructions, input))
    }
}
impl crate::sequence::SequenceDirectorClient for AntigravityClient {
    fn model_name(&self) -> &str {
        &self.model
    }
    fn backend_name(&self) -> &'static str {
        BACKEND
    }
    fn direct<'a>(
        &'a self,
        instructions: &'a str,
        input: &'a str,
    ) -> std::pin::Pin<
        Box<dyn Future<Output = Result<ModelOutput<crate::sequence::DirectorResult>>> + Send + 'a>,
    > {
        Box::pin(self.direct_structured(instructions, input))
    }
}
