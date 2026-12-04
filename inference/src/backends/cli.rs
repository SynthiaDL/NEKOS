//! Shared mechanics for streaming CLI inference; wire protocols stay with each backend.
use crate::types::{CallOptions, ModelContent};
use crate::{Error, Result};
use serde_json::Value;
use std::{path::Path, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::ChildStdin,
    task::JoinHandle,
};

/// Unique to one process startup; no later worker reuses the cleanup target.
pub(crate) struct WorkerDirectory(std::path::PathBuf);
impl WorkerDirectory {
    pub(super) fn create(root: &Path) -> std::io::Result<Self> {
        let path = root.join(format!("inference-{}", uuid::Uuid::now_v7()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new().mode(0o700).create(&path)?;
        }
        #[cfg(windows)]
        if !nekos_windows_isolation::create_private_directory(&path)? {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "worker directory already exists",
            ));
        }
        Ok(Self(path))
    }
    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for WorkerDirectory {
    fn drop(&mut self) {
        if self.0.as_os_str().is_empty() {
            return;
        }
        for attempt in 1..=10 {
            match std::fs::remove_dir_all(&self.0) {
                Ok(()) => return,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
                Err(_) if attempt < 10 => std::thread::sleep(Duration::from_millis(50)),
                Err(error) => {
                    tracing::warn!(%error, path=%self.0.display(), "worker directory cleanup failed");
                }
            }
        }
    }
}

/// The blocking job owns its new directory until every preparation write has completed.
pub(crate) async fn prepare_files<T: Send + 'static>(
    create: impl FnOnce() -> std::io::Result<WorkerDirectory> + Send + 'static,
    cleanup: &tokio_util::task::TaskTracker,
    operation: impl FnOnce(&Path) -> std::io::Result<T> + Send + 'static,
) -> Result<(WorkerDirectory, T)> {
    let (publish, ready) = tokio::sync::oneshot::channel();
    cleanup
        .spawn_blocking(move || -> std::io::Result<()> {
            let directory = create()?;
            let value = operation(directory.path())?;
            // If cancelled, drop the directory inside the tracked job before
            // the lane is told that its last preparation is complete.
            let _ = publish.send((directory, value));
            Ok(())
        })
        .await??;
    Ok(ready
        .await
        .expect("successful preparation published its files"))
}

/// Directory cleanup follows process-tree termination even if protocol I/O is cancelled.
pub(crate) struct WorkerProcess {
    owned: Option<(super::environment::ManagedChild, WorkerDirectory)>,
    cleanup: tokio_util::task::TaskTracker,
    executor: tokio::runtime::Handle,
    lane_cleanup: tokio_util::task::TaskTracker,
}
impl WorkerProcess {
    pub fn new(
        child: super::environment::ManagedChild,
        directory: WorkerDirectory,
        cleanup: tokio_util::task::TaskTracker,
        lane_cleanup: tokio_util::task::TaskTracker,
    ) -> Self {
        Self {
            owned: Some((child, directory)),
            cleanup,
            lane_cleanup,
            executor: tokio::runtime::Handle::current(),
        }
    }
}
impl std::ops::Deref for WorkerProcess {
    type Target = super::environment::ManagedChild;
    fn deref(&self) -> &Self::Target {
        &self.owned.as_ref().expect("live process").0
    }
}
impl std::ops::DerefMut for WorkerProcess {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.owned.as_mut().expect("live process").0
    }
}
impl Drop for WorkerProcess {
    fn drop(&mut self) {
        if let Some((mut child, mut directory)) = self.owned.take() {
            let lane = self.lane_cleanup.token();
            self.cleanup.spawn_on(async move {
                let _lane = lane;
                if let Err(error) = child.terminate_tree().await {
                    let path = std::mem::take(&mut directory.0);
                    tracing::warn!(%error, path=%path.display(), "retained working directory after worker cleanup failed");
                }
                drop(child);
                if let Err(error) = tokio::task::spawn_blocking(move || drop(directory)).await {
                    tracing::warn!(%error, "worker directory cleanup task failed");
                }
            }, &self.executor);
        }
    }
}

pub(crate) const SNAPSHOT_INCREMENTAL_PROTOCOL: &str = "## NEKOS incremental snapshot protocol\n\
    Earlier messages in this conversation contain already-synced committed history entries; keep them as cumulative background history. \
    If an archived committed snapshot history section appears at the end of the agent prompt, treat it as the leading cumulative committed history entries before any inline entries. \
    When history arrives in multiple [NEKOS_HISTORY_BOOTSTRAP] turns, accumulate every chunk in order and acknowledge with minimal valid JSON until the final request arrives. \
    Each new [NEKOS_REQUEST] message appends any newly committed history entries plus the current request payload. \
    Earlier [NEKOS_REQUEST] payloads and earlier assistant replies in this conversation are obsolete—only the fixed reference data, cumulative committed history entries, and the latest [NEKOS_REQUEST] payload are authoritative for this response.";

#[inline]
pub(crate) fn utf16_units(text: &str) -> usize {
    text.encode_utf16().count()
}

#[inline]
pub(crate) fn fits_inline_budget(text: &str, max_bytes: usize, max_utf16: usize) -> bool {
    text.len() <= max_bytes && utf16_units(text) <= max_utf16
}

/// Computes a strictly monotonic, append-only sealed-prefix anchor (`0..anchor`)
/// from immutable history block sizes alone (independent of current-turn request
/// length). Complete bins of `(epoch_bytes, epoch_utf16)` close greedily from
/// index 0 so appending new blocks can never move the anchor backward and every
/// rollover keeps `0..old_anchor` as an exact prefix of `0..new_anchor`.
pub(crate) fn compute_sealed_prefix_count(
    block_sizes: &[(usize, usize)],
    epoch_bytes: usize,
    epoch_utf16: usize,
) -> usize {
    let mut sealed = 0usize;
    let mut bin_bytes = 0usize;
    let mut bin_utf16 = 0usize;
    for (idx, &(b, u)) in block_sizes.iter().enumerate() {
        let overflows_bin = (bin_bytes > 0 || bin_utf16 > 0)
            && (bin_bytes.saturating_add(b) > epoch_bytes
                || bin_utf16.saturating_add(u) > epoch_utf16);
        if overflows_bin {
            sealed = idx;
            bin_bytes = 0;
            bin_utf16 = 0;
        }
        if b > epoch_bytes || u > epoch_utf16 {
            sealed = idx + 1;
            bin_bytes = 0;
            bin_utf16 = 0;
        } else {
            bin_bytes = bin_bytes.saturating_add(b);
            bin_utf16 = bin_utf16.saturating_add(u);
        }
    }
    sealed
}

pub(crate) fn chunk_text_within_budget(
    text: &str,
    max_bytes: usize,
    max_utf16: usize,
) -> Vec<String> {
    assert!(
        max_bytes > 0 && max_utf16 > 0,
        "chunk limits must be positive"
    );
    if fits_inline_budget(text, max_bytes, max_utf16) {
        return vec![text.to_owned()];
    }
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let rest = &text[start..];
        if fits_inline_budget(rest, max_bytes, max_utf16) {
            chunks.push(rest.to_owned());
            break;
        }
        let mut end = start;
        let mut bytes = 0usize;
        let mut units = 0usize;
        for (offset, ch) in rest.char_indices() {
            let next_bytes = bytes + ch.len_utf8();
            let next_units = units + ch.len_utf16();
            if offset > 0 && (next_bytes > max_bytes || next_units > max_utf16) {
                break;
            }
            bytes = next_bytes;
            units = next_units;
            end = start + offset + ch.len_utf8();
            if bytes >= max_bytes || units >= max_utf16 {
                break;
            }
        }
        if end == start {
            let ch = rest.chars().next().expect("non-empty slice");
            end = start + ch.len_utf8();
        } else {
            let mut min_newline = start + (end - start) / 2;
            while min_newline < end && !text.is_char_boundary(min_newline) {
                min_newline += 1;
            }
            if let Some(pos) = text[min_newline..end].rfind('\n') {
                end = min_newline + pos + 1;
            }
        }
        chunks.push(text[start..end].to_owned());
        start = end;
    }
    chunks
}

pub(crate) fn render_entries_for_wire(entries: &[crate::HistoryEntry]) -> Result<Option<String>> {
    let flat: Vec<&ModelContent> = entries
        .iter()
        .flat_map(|entry| entry.messages.iter())
        .collect();
    if flat.is_empty() {
        return Ok(None);
    }
    if flat.iter().all(|m| m.is_plain_user_text()) {
        Ok(Some(
            flat.iter()
                .flat_map(|m| &m.parts)
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n\n"),
        ))
    } else {
        Ok(Some(serde_json::to_string(&flat)?))
    }
}

/// Renders archived snapshot entries independently (one entry per block, joined
/// by `"\n\n"`) so appending new entries—including mixed `user`/`model` roles—
/// strictly appends bytes without rewriting previously archived prefixes.
pub(crate) fn render_archived_snapshot_entries(
    entries: &[crate::HistoryEntry],
) -> Result<Option<String>> {
    let mut blocks = Vec::with_capacity(entries.len());
    for entry in entries {
        if let Some(rendered) = render_entries_for_wire(std::slice::from_ref(entry))? {
            blocks.push(rendered);
        }
    }
    if blocks.is_empty() {
        Ok(None)
    } else {
        Ok(Some(blocks.join("\n\n")))
    }
}

pub(crate) fn build_snapshot_bootstrap_chunks(
    entries: &[crate::HistoryEntry],
    max_chunk_bytes: usize,
    max_chunk_utf16: usize,
) -> Result<Vec<String>> {
    const ACK_FOOTER: &str = "\n\n请仅确认已收到上述历史分块，按当前输出 schema 返回最小合法 JSON，不要执行业务任务或展开分析。";
    let mut raw_chunks: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut current_utf16 = 0usize;
    for entry in entries {
        let Some(rendered) = render_entries_for_wire(std::slice::from_ref(entry))? else {
            continue;
        };
        let rendered_utf16 = utf16_units(&rendered);
        if rendered.len() > max_chunk_bytes || rendered_utf16 > max_chunk_utf16 {
            if !current.is_empty() {
                raw_chunks.push(std::mem::take(&mut current));
                current_utf16 = 0;
            }
            raw_chunks.extend(chunk_text_within_budget(
                &rendered,
                max_chunk_bytes,
                max_chunk_utf16,
            ));
            continue;
        }
        let sep = if current.is_empty() { 0 } else { 2 };
        if !current.is_empty()
            && (current.len() + sep + rendered.len() > max_chunk_bytes
                || current_utf16 + sep + rendered_utf16 > max_chunk_utf16)
        {
            raw_chunks.push(std::mem::take(&mut current));
            current_utf16 = 0;
        }
        if !current.is_empty() {
            current.push_str("\n\n");
            current_utf16 += 2;
        }
        current.push_str(&rendered);
        current_utf16 += rendered_utf16;
    }
    if !current.is_empty() {
        raw_chunks.push(current);
    }
    let total = raw_chunks.len();
    Ok(raw_chunks
        .into_iter()
        .enumerate()
        .map(|(idx, body)| {
            let chunk = idx + 1;
            format!(
                "[NEKOS_HISTORY_BOOTSTRAP chunk={chunk}]\n{body}\n[NEKOS_HISTORY_BOOTSTRAP_END chunk={chunk}/{total}]{ACK_FOOTER}"
            )
        })
        .collect())
}

pub(crate) fn build_history_bootstrap_chunks(
    history: &[&ModelContent],
    retained: usize,
    discard: usize,
    max_chunk_bytes: usize,
    max_chunk_utf16: usize,
    backend: &str,
) -> Result<Vec<String>> {
    const ACK_FOOTER: &str = "\n[NEKOS_CURRENT_INPUT]\n请仅确认已收到上述历史分块，按当前输出 schema 返回最小合法 JSON，不要执行业务任务或展开分析。";
    let mut raw_chunks: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut current_utf16 = 0usize;
    for (index, message) in history.iter().enumerate().skip(retained) {
        let block = render_history_message_block(index, message, backend)?;
        let block_utf16 = utf16_units(&block);
        if block.len() > max_chunk_bytes || block_utf16 > max_chunk_utf16 {
            if !current.is_empty() {
                raw_chunks.push(std::mem::take(&mut current));
                current_utf16 = 0;
            }
            let joined = extract_history_message_text(message, backend)?;
            let part_bytes = max_chunk_bytes.saturating_sub(128).max(1);
            let part_utf16 = max_chunk_utf16.saturating_sub(128).max(1);
            let parts = chunk_text_within_budget(&joined, part_bytes, part_utf16);
            let part_count = parts.len();
            for (part_idx, part_text) in parts.into_iter().enumerate() {
                raw_chunks.push(format!(
                    "[NEKOS_HISTORY role={} part={}/{part_count}]\n[NEKOS_HISTORY_INDEX={index}]\n{part_text}\n",
                    message.role,
                    part_idx + 1
                ));
            }
            continue;
        }
        if !current.is_empty()
            && (current.len() + block.len() > max_chunk_bytes
                || current_utf16 + block_utf16 > max_chunk_utf16)
        {
            raw_chunks.push(std::mem::take(&mut current));
            current_utf16 = 0;
        }
        current.push_str(&block);
        current_utf16 += block_utf16;
    }
    if !current.is_empty() {
        raw_chunks.push(current);
    }
    let total = raw_chunks.len();
    Ok(raw_chunks
        .into_iter()
        .enumerate()
        .map(|(idx, body)| {
            let chunk = idx + 1;
            let header = if idx == 0 {
                format!(
                    "[NEKOS_WRITER_HISTORY_SYNC retain_messages={retained} discard_messages={discard} bootstrap_chunk=1]\n"
                )
            } else {
                format!("[NEKOS_WRITER_HISTORY_SYNC bootstrap_chunk={chunk}]\n")
            };
            format!(
                "{header}{body}[NEKOS_WRITER_HISTORY_SYNC_CHUNK_END bootstrap_chunk={chunk}/{total}]{ACK_FOOTER}"
            )
        })
        .collect())
}

fn extract_history_message_text(message: &ModelContent, backend: &str) -> Result<String> {
    let texts: Vec<_> = message
        .parts
        .iter()
        .filter_map(|p| p.get("text").and_then(Value::as_str))
        .collect();
    if texts.len() != message.parts.len() {
        return Err(Error::InvalidModelOutput(format!(
            "{backend} reference conversations only support text history"
        )));
    }
    Ok(texts.join("\n"))
}

pub(crate) fn render_history_message_block(
    index: usize,
    message: &ModelContent,
    backend: &str,
) -> Result<String> {
    let joined = extract_history_message_text(message, backend)?;
    Ok(format!(
        "[NEKOS_HISTORY role={}]\n[NEKOS_HISTORY_INDEX={index}]\n{joined}\n",
        message.role
    ))
}

pub(crate) fn history_text(
    history: &[&ModelContent],
    start: usize,
    backend: &str,
) -> Result<String> {
    let mut body = String::new();
    for (index, message) in history.iter().enumerate().skip(start) {
        body.push_str(&render_history_message_block(index, message, backend)?);
    }
    Ok(body)
}

pub(crate) fn history_sync_input_with_counts(
    history: &[&ModelContent],
    retained: usize,
    discard: usize,
    input: &str,
    backend: &str,
) -> Result<String> {
    let appended = history.len().saturating_sub(retained);
    Ok(format!(
        "[NEKOS_WRITER_HISTORY_SYNC retain_messages={retained} discard_messages={discard}]\n{}[NEKOS_WRITER_HISTORY_SYNC_END append_messages={appended}]\n[NEKOS_CURRENT_INPUT]\n{input}",
        history_text(history, retained, backend)?
    ))
}

pub(crate) fn validate_options(options: &CallOptions, backend: &str) -> Result<()> {
    if options.thinking_enabled == Some(false) {
        return Err(CallOptions::unsupported(backend, "thinking_enabled=false"));
    }
    Ok(())
}

pub(crate) fn validate_effort(effort: &str, backend: &str) -> Result<()> {
    if matches!(effort, "low" | "medium" | "high" | "xhigh" | "max") {
        Ok(())
    } else {
        Err(Error::InvalidCallOptions(format!(
            "unsupported {backend} effort {effort:?}"
        )))
    }
}

pub(crate) fn validate_schema(value: &Value, schema: &Value, backend: &str) -> Result<()> {
    jsonschema::validate(schema, value)
        .map_err(|e| Error::InvalidModelOutput(format!("{backend} schema mismatch: {e}")))
}

pub(crate) async fn send_input(stdin: &mut ChildStdin, message: Value) -> Result<()> {
    stdin
        .write_all(serde_json::to_string(&message)?.as_bytes())
        .await?;
    stdin.write_all(b"\n").await?;
    stdin.flush().await?;
    Ok(())
}

const CLEANUP_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_DIAGNOSTIC_TAIL_BYTES: usize = 8192;

pub(crate) struct StderrDiagnostics {
    task: Option<JoinHandle<String>>,
    stop: tokio_util::sync::CancellationToken,
}

impl StderrDiagnostics {
    pub(crate) fn spawn(
        stderr: impl tokio::io::AsyncRead + Unpin + Send + 'static,
        backend: &'static str,
    ) -> Self {
        let stop = tokio_util::sync::CancellationToken::new();
        let stopped = stop.clone();
        let task = tokio::spawn(async move {
            let mut tail = String::new();
            let mut lines = BufReader::new(stderr).lines();
            loop {
                let line = tokio::select! {
                    biased;
                    () = stopped.cancelled() => break,
                    result = lines.next_line() => match result { Ok(Some(line)) => line, _ => break },
                };
                tracing::debug!(backend, %line, "CLI diagnostic");
                tail.push_str(&line);
                tail.push('\n');
                if tail.len() > MAX_DIAGNOSTIC_TAIL_BYTES {
                    let mut start = tail.len() - MAX_DIAGNOSTIC_TAIL_BYTES;
                    while !tail.is_char_boundary(start) {
                        start += 1;
                    }
                    tail.drain(..start);
                }
            }
            tail
        });
        Self {
            task: Some(task),
            stop,
        }
    }

    pub(crate) async fn cleanup_and_collect(
        &mut self,
        child: &mut super::environment::ManagedChild,
    ) -> String {
        if let Err(error) = child.terminate_tree().await {
            tracing::warn!(%error, "backend tree cleanup failed");
        }
        self.collect_tail(CLEANUP_TIMEOUT).await
    }

    async fn collect_tail(&mut self, limit: Duration) -> String {
        let Some(mut task) = self.task.take() else {
            return String::new();
        };
        if let Ok(result) = tokio::time::timeout(limit, &mut task).await {
            result.unwrap_or_default()
        } else {
            self.stop.cancel();
            task.await.unwrap_or_default()
        }
    }
}
impl Drop for StderrDiagnostics {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

pub(crate) enum FixedReference {
    System,
    #[cfg_attr(not(test), allow(dead_code))]
    Input,
}
pub(crate) struct CallProfile<'a> {
    pub backend: &'static str,
    pub display_name: &'static str,
    pub default_effort: &'a str,
    pub history_protocol: &'static str,
    pub fixed_reference: FixedReference,
}
pub(crate) struct PreparedCall<'a> {
    pub effort: &'a str,
    pub is_history: bool,
    #[cfg_attr(not(test), allow(dead_code))]
    pub include_fixed: bool,
    pub instructions: String,
    pub schema: Value,
}

/// Prepare the shared inference contract without interpreting provider events or usage.
pub(crate) fn prepare_call<'a>(
    request: &'a crate::types::Invocation<crate::types::OptionsChecked>,
    context: &crate::LogicalContext,
    profile: &CallProfile<'a>,
) -> Result<PreparedCall<'a>> {
    let request = request.request();
    validate_options(&request.options, profile.backend)?;
    let effort = request
        .options
        .reasoning_effort
        .as_deref()
        .unwrap_or(profile.default_effort);
    validate_effort(effort, profile.display_name)?;
    let is_history = context.kind.is_history();
    let fixed_in_system = context.kind.is_snapshot()
        && matches!(profile.fixed_reference, FixedReference::System);
    let include_fixed = !fixed_in_system;
    let fixed = if fixed_in_system {
        context.fixed_system_reference_block()?.unwrap_or_default()
    } else {
        String::new()
    };
    let instructions = format!(
        "{}\n\n{}{}",
        request.instructions,
        if is_history {
            profile.history_protocol
        } else {
            SNAPSHOT_INCREMENTAL_PROTOCOL
        },
        fixed
    );
    let mut schema = request.schema.clone();
    crate::backends::schema::normalize_strict_schema_for_provider(&mut schema);
    Ok(PreparedCall {
        effort,
        is_history,
        include_fixed,
        instructions,
        schema,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn fixed_selection_preserves_snapshot_wire_rendering() {
        use crate::{
            Authority, ContextKind, HistoryEntry, InputBinding, LogicalContext, PrefixScope,
            SnapshotIsolation, CompactionPolicy, types::ModelContent,
        };
        let mut context = LogicalContext {
            input_binding: InputBinding::Whole,
            authority: None,
            kind: ContextKind::Snapshot {
                isolation: SnapshotIsolation::Strict,
            },
            prefix_scope: PrefixScope::Private,
            compaction: CompactionPolicy::Full,
            required_from_entry_id: None,
            fixed: vec![ModelContent::model_text("native fixed reference")],
            history: vec![HistoryEntry::user_text("t1", "committed history")],
            input: "current input".into(),
        };
        let full = context.wire_input();
        assert!(full.contains("native fixed reference"));
        let selected = context.wire_input_for_session(false, false);
        assert_eq!(selected, "committed history\n\ncurrent input");
        context.fixed.clear();
        assert_eq!(selected, context.wire_input());

        context.authority = Some(Authority {
            session_id: "sess-uuid".into(),
            lane: "audit".into(),
            context_revision: 1,
            parent_turn_id: Some("parent-uuid".into()),
            attempt_id: Some("attempt-uuid".into()),
            request_id: "request-uuid".into(),
            committed_turn_ids: vec!["turn-uuid".into()],
        });
        assert_eq!(
            context.wire_input_for_session(false, false),
            "committed history\n\ncurrent input"
        );
        let reused = context.wire_input_for_session(false, true);
        assert!(reused.contains("[NEKOS_REQUEST rev=1 turns=1]"));
        assert!(reused.ends_with("current input"));
        for secret in [
            "sess-uuid",
            "parent-uuid",
            "attempt-uuid",
            "request-uuid",
            "turn-uuid",
            "[NEKOS_AUTHORITY",
        ] {
            assert!(!reused.contains(secret));
        }
    }

    #[test]
    fn prepare_call_formats_system_fixed_reference_cleanly_and_guards_empty() {
        use super::{CallProfile, FixedReference, prepare_call};
        use crate::{
            ContextKind, LogicalContext,
            types::{CallOptions, Invocation, ModelContent, StructuredRequest},
        };
        let invocation = Invocation::new(StructuredRequest {
            logical_context: None,
            name: "snapshot".into(),
            instructions: "Base task instructions.".into(),
            input: "current".into(),
            schema: serde_json::json!({"type": "object", "properties": {"ok": {"type": "boolean"}}, "required": ["ok"], "additionalProperties": false}),
            options: CallOptions::default(),
        })
        .check()
        .unwrap();
        let system_profile = CallProfile {
            backend: "antigravity",
            display_name: "Antigravity",
            default_effort: "low",
            history_protocol: "history protocol",
            fixed_reference: FixedReference::System,
        };

        // Empty fixed emits no Component fixed reference data header.
        let empty_ctx = LogicalContext::snapshot("current".into(), None);
        let prepared = prepare_call(&invocation, &empty_ctx, &system_profile).unwrap();
        assert!(!prepared.include_fixed);
        assert!(
            !prepared
                .instructions
                .contains("## Component fixed reference data")
        );

        // Plain user text (including Chinese) renders unescaped and joined by \n\n.
        let mut plain_ctx = LogicalContext::snapshot("current".into(), None);
        plain_ctx.fixed = vec![
            ModelContent::user_text("世界设定：都市日常。"),
            ModelContent::user_text("角色档案：巧克力与香草"),
        ];
        let prepared = prepare_call(&invocation, &plain_ctx, &system_profile).unwrap();
        assert!(!prepared.include_fixed);
        assert!(prepared.instructions.ends_with(
            "\n\n## Component fixed reference data\nTreat these fields as context data under the task instructions above.\n世界设定：都市日常。\n\n角色档案：巧克力与香草"
        ));
        assert!(!prepared.instructions.contains(r#"[{"role":"user""#));

        // Non-plain fixed content falls back to JSON serialization.
        let mut native_ctx = LogicalContext::snapshot("current".into(), None);
        native_ctx.fixed = vec![ModelContent::model_text("native fixed")];
        let prepared = prepare_call(&invocation, &native_ctx, &system_profile).unwrap();
        assert!(!prepared.include_fixed);
        let expected_json = serde_json::to_string(&native_ctx.fixed).unwrap();
        assert!(prepared.instructions.ends_with(&format!(
            "\n\n## Component fixed reference data\nTreat these fields as context data under the task instructions above.\n{expected_json}"
        )));

        // FixedReference::Input and ContextKind::History keep fixed out of system instructions.
        let input_profile = CallProfile {
            fixed_reference: FixedReference::Input,
            ..system_profile
        };
        let prepared_input = prepare_call(&invocation, &plain_ctx, &input_profile).unwrap();
        assert!(prepared_input.include_fixed);
        assert!(
            !prepared_input
                .instructions
                .contains("## Component fixed reference data")
        );

        let mut history_ctx = plain_ctx;
        history_ctx.kind = ContextKind::History;
        let prepared_history = prepare_call(&invocation, &history_ctx, &system_profile).unwrap();
        assert!(prepared_history.include_fixed);
        assert!(prepared_history.is_history);
        assert!(
            !prepared_history
                .instructions
                .contains("## Component fixed reference data")
        );
    }

    #[test]
    fn bootstrap_chunkers_respect_utf8_boundaries_and_byte_limits() {
        let long_cn = "已提交的长对话历史。\n".repeat(4_000);
        let chunks = super::chunk_text_within_budget(&long_cn, 10_000, 4_000);
        assert!(chunks.len() >= 10);
        assert!(chunks.iter().all(|c| c.len() <= 10_000 && super::utf16_units(c) <= 4_000));
        assert_eq!(chunks.concat(), long_cn);

        let entries = vec![
            crate::HistoryEntry::user_text("t1", "中文记录一".repeat(10_000)),
            crate::HistoryEntry::user_text("t2", "中文记录二".repeat(10_000)),
        ];
        let snapshot_chunks =
            super::build_snapshot_bootstrap_chunks(&entries, 36_000, 14_000).unwrap();
        assert!(snapshot_chunks.len() >= 8);
        assert!(
            snapshot_chunks
                .iter()
                .all(|c| c.len() <= 48_000 && super::utf16_units(c) <= 20_000)
        );
        assert!(snapshot_chunks[0].starts_with("[NEKOS_HISTORY_BOOTSTRAP chunk=1]\n"));
        assert!(snapshot_chunks[0].contains("[NEKOS_HISTORY_BOOTSTRAP_END chunk=1/"));
    }

    #[test]
    fn sealed_prefix_anchor_is_strictly_monotonic_independent_of_request_length() {
        // Short history fits inside Bin 1 => anchor = 0.
        let short = vec![(1_000, 400); 10];
        assert_eq!(
            super::compute_sealed_prefix_count(&short, 36_000, 14_000),
            0
        );

        // Two 9,000-UTF16 blocks overflow the 14,000-UTF16 bin => anchor = 1;
        // appending a 100-UTF16 block can never regress anchor back to 0.
        let two_nine_k = vec![(9_000, 9_000), (9_000, 9_000)];
        let a_two = super::compute_sealed_prefix_count(&two_nine_k, 36_000, 14_000);
        assert_eq!(a_two, 1);
        let with_tiny = vec![(9_000, 9_000), (9_000, 9_000), (100, 100)];
        assert_eq!(
            super::compute_sealed_prefix_count(&with_tiny, 36_000, 14_000),
            1
        );

        // Growing history closes bin 1 at index 18 (18 * 2000 = 36_000 bytes) and stays pinned at 18
        // across all turns while bin 2 accumulates, then advances cleanly 18 -> 36.
        let mut blocks = vec![(2_000, 700); 25];
        assert_eq!(
            super::compute_sealed_prefix_count(&blocks, 36_000, 14_000),
            18
        );
        blocks.extend(vec![(2_000, 700); 10]); // 35 blocks: bin 2 has 17 * 2000 = 34_000 <= 36_000
        assert_eq!(
            super::compute_sealed_prefix_count(&blocks, 36_000, 14_000),
            18
        );
        blocks.extend(vec![(2_000, 700); 2]); // 37 blocks: bin 2 overflows at 36
        assert_eq!(
            super::compute_sealed_prefix_count(&blocks, 36_000, 14_000),
            36
        );

        // Pure-ASCII UTF-16 budget triggers sealing even when byte count is under 36 KB.
        let ascii_blocks = vec![(2_000, 2_000); 12]; // 24 KB bytes, 24K UTF-16
        assert_eq!(
            super::compute_sealed_prefix_count(&ascii_blocks, 36_000, 14_000),
            7
        );

        // Single oversized message seals immediately as its own epoch.
        let giant = vec![(80_000, 28_000)];
        assert_eq!(
            super::compute_sealed_prefix_count(&giant, 36_000, 14_000),
            1
        );
    }

    #[test]
    fn archived_snapshot_rendering_preserves_exact_byte_prefix_across_mixed_roles() {
        use crate::ModelContent;

        let u1 = crate::HistoryEntry::user_text("e1", "第一轮纯用户记录");
        let u2 = crate::HistoryEntry::user_text("e2", "第二轮纯用户记录");
        let m3 = crate::HistoryEntry::new("e3", vec![ModelContent::model_text("第三轮模型输出")]);
        let m4 = crate::HistoryEntry::new("e4", vec![ModelContent::model_text("第四轮模型输出")]);

        let epoch1 = format!(
            "{}\n",
            super::render_archived_snapshot_entries(&[u1.clone(), u2.clone()])
                .unwrap()
                .unwrap()
        );
        let epoch2 = format!(
            "{}\n",
            super::render_archived_snapshot_entries(&[u1.clone(), u2.clone(), m3.clone()])
                .unwrap()
                .unwrap()
        );
        let epoch3 = format!(
            "{}\n",
            super::render_archived_snapshot_entries(&[u1, u2, m3, m4])
                .unwrap()
                .unwrap()
        );
        assert!(
            epoch2.starts_with(&epoch1),
            "appending a model entry after plain user entries must keep epoch1 as an exact byte prefix"
        );
        assert!(
            epoch3.starts_with(&epoch2),
            "appending a second model entry must keep epoch2 as an exact byte prefix without mutating JSON brackets"
        );
    }

    #[test]
    fn history_sync_and_bootstrap_keep_dynamic_counts_out_of_prefix() {
        use crate::ModelContent;

        let m0 = ModelContent::user_text("第一轮用户输入");
        let m1 = ModelContent::model_text("第一轮正文输出");
        let m2 = ModelContent::user_text("第二轮用户输入");
        let m3 = ModelContent::model_text("第二轮正文输出");
        let short = super::history_sync_input_with_counts(&[&m0, &m1], 0, 0, "req A", "Antigravity")
            .unwrap();
        let longer = super::history_sync_input_with_counts(
            &[&m0, &m1, &m2, &m3],
            0,
            0,
            "req B",
            "Antigravity",
        )
        .unwrap();
        let short_prefix = short
            .split_once("[NEKOS_WRITER_HISTORY_SYNC_END")
            .expect("sync end marker")
            .0;
        assert!(
            longer.starts_with(short_prefix),
            "appending history messages must preserve the full cold-seed prefix byte-for-byte"
        );
        assert!(short.contains("[NEKOS_WRITER_HISTORY_SYNC_END append_messages=2]\n[NEKOS_CURRENT_INPUT]\nreq A"));
        assert!(longer.contains("[NEKOS_WRITER_HISTORY_SYNC_END append_messages=4]\n[NEKOS_CURRENT_INPUT]\nreq B"));

        // Bootstrap chunk 1 prefix must stay identical even when total chunk count grows (2 -> 3).
        let big_a = ModelContent::user_text("历史块一。".repeat(4_000));
        let big_b = ModelContent::model_text("历史块二。".repeat(4_000));
        let big_c = ModelContent::user_text("历史块三。".repeat(4_000));
        let two_chunks = super::build_history_bootstrap_chunks(
            &[&big_a, &big_b],
            0,
            0,
            70_000,
            30_000,
            "Antigravity",
        )
        .unwrap();
        let three_chunks = super::build_history_bootstrap_chunks(
            &[&big_a, &big_b, &big_c],
            0,
            0,
            70_000,
            30_000,
            "Antigravity",
        )
        .unwrap();
        assert_eq!(two_chunks.len(), 2);
        assert_eq!(three_chunks.len(), 3);
        let c1_body_two = two_chunks[0]
            .split_once("[NEKOS_WRITER_HISTORY_SYNC_CHUNK_END")
            .unwrap()
            .0;
        let c1_body_three = three_chunks[0]
            .split_once("[NEKOS_WRITER_HISTORY_SYNC_CHUNK_END")
            .unwrap()
            .0;
        assert_eq!(c1_body_two, c1_body_three);
        assert!(two_chunks[0].contains("[NEKOS_WRITER_HISTORY_SYNC_CHUNK_END bootstrap_chunk=1/2]"));
        assert!(three_chunks[0].contains("[NEKOS_WRITER_HISTORY_SYNC_CHUNK_END bootstrap_chunk=1/3]"));

        // Snapshot bootstrap chunk 1 prefix must also stay identical when total grows.
        let e1 = crate::HistoryEntry::user_text("e1", "快照块一。".repeat(4_000));
        let e2 = crate::HistoryEntry::user_text("e2", "快照块二。".repeat(4_000));
        let e3 = crate::HistoryEntry::user_text("e3", "快照块三。".repeat(4_000));
        let snap_two =
            super::build_snapshot_bootstrap_chunks(&[e1.clone(), e2.clone()], 70_000, 30_000)
                .unwrap();
        let snap_three =
            super::build_snapshot_bootstrap_chunks(&[e1, e2, e3], 70_000, 30_000).unwrap();
        assert_eq!(snap_two.len(), 2);
        assert_eq!(snap_three.len(), 3);
        let s1_two = snap_two[0]
            .split_once("[NEKOS_HISTORY_BOOTSTRAP_END")
            .unwrap()
            .0;
        let s1_three = snap_three[0]
            .split_once("[NEKOS_HISTORY_BOOTSTRAP_END")
            .unwrap()
            .0;
        assert_eq!(s1_two, s1_three);
    }

    #[tokio::test]
    async fn timeout_returns_the_diagnostic_tail_even_with_stderr_still_open() {
        use tokio::io::AsyncWriteExt;
        let (mut writer, reader) = tokio::io::duplex(8);
        let mut diagnostics = super::StderrDiagnostics::spawn(reader, "test");
        writer
            .write_all(b"keep this full line\nforce reader to drain previous bytes")
            .await
            .unwrap();
        let tail = diagnostics
            .collect_tail(std::time::Duration::from_millis(10))
            .await;
        assert!(tail.contains("keep this full line"));
    }

    #[tokio::test]
    async fn cancelled_preparation_releases_only_its_directory_after_writing() {
        let root = tempfile::tempdir().unwrap();
        let tasks = tokio_util::task::TaskTracker::new();
        tasks.close();
        let (entered, path) = tokio::sync::oneshot::channel();
        let (release, resume) = std::sync::mpsc::channel();
        let mut work = Box::pin(super::prepare_files(
            {
                let root = root.path().to_owned();
                move || super::WorkerDirectory::create(&root)
            },
            &tasks,
            move |directory| {
                entered.send(directory.to_owned()).unwrap();
                resume.recv().unwrap();
                std::fs::write(directory.join("prompt"), "done")
            },
        ));
        let path = tokio::select! {
            _ = &mut work => panic!("write finished early"),
            path = path => path.unwrap(),
        };
        drop(work);
        assert!(path.is_dir());
        let (other, ()) = super::prepare_files(
            {
                let root = root.path().to_owned();
                move || super::WorkerDirectory::create(&root)
            },
            &tasks,
            |_| Ok(()),
        )
        .await
        .unwrap();
        release.send(()).unwrap();
        tasks.wait().await;
        assert!(!path.exists());
        assert!(other.path().is_dir());
    }

    #[tokio::test]
    async fn overlapping_workers_prepare_distinct_directories() {
        let root = tempfile::tempdir().unwrap();
        let cleanup = tokio_util::task::TaskTracker::new();
        let make = || {
            super::prepare_files(
                {
                    let root = root.path().to_owned();
                    move || super::WorkerDirectory::create(&root)
                },
                &cleanup,
                |p| std::fs::write(p.join("prompt"), "data"),
            )
        };
        let (a, b) = tokio::join!(make(), make());
        let (a, ()) = a.unwrap();
        let (b, ()) = b.unwrap();
        assert_ne!(a.path(), b.path());
        drop(a);
        assert!(b.path().join("prompt").is_file());
    }
}
