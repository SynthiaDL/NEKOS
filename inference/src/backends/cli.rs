//! Shared mechanics for streaming CLI inference; wire protocols stay with each backend.
use crate::types::ModelContent;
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
    Each new [NEKOS_REQUEST] message appends any newly committed history entries plus the current request payload. \
    Earlier [NEKOS_REQUEST] payloads and earlier assistant replies in this conversation are obsolete—only the fixed reference data, cumulative committed history entries, and the latest [NEKOS_REQUEST] payload are authoritative for this response.";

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
        "[NEKOS_HISTORY_SYNC retain_messages={retained} discard_messages={discard}]\n{}[NEKOS_HISTORY_SYNC_END append_messages={appended}]\n[NEKOS_CURRENT_INPUT]\n{input}",
        history_text(history, retained, backend)?
    ))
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
        Self::spawn_filtered(stderr, backend, |_| true)
    }

    pub(crate) fn spawn_filtered(
        stream: impl tokio::io::AsyncRead + Unpin + Send + 'static,
        backend: &'static str,
        keep: fn(&str) -> bool,
    ) -> Self {
        let stop = tokio_util::sync::CancellationToken::new();
        let stopped = stop.clone();
        let task = tokio::spawn(async move {
            let mut tail = String::new();
            let mut lines = BufReader::new(stream).lines();
            loop {
                let line = tokio::select! {
                    biased;
                    () = stopped.cancelled() => break,
                    result = lines.next_line() => match result { Ok(Some(line)) => line, _ => break },
                };
                if !keep(&line) {
                    continue;
                }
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

    pub(crate) async fn collect_tail(&mut self, limit: Duration) -> String {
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
#[path = "cli_tests.rs"]
mod tests;
