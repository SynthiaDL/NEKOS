//! Shared mechanics for streaming CLI inference; wire protocols stay with each backend.
use crate::types::{CallOptions, ModelContent};
use crate::{Error, Result};
use serde_json::Value;
use std::{
    collections::HashMap,
    fmt::Write as _,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, Weak},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStderr, ChildStdin},
    sync::Mutex,
    task::JoinHandle,
};

// The shared backend owns the pool; calls independently retain individual slots.
pub(crate) type Workers<W> = Mutex<HashMap<PathBuf, Arc<Mutex<Option<W>>>>>;

type Directories = HashMap<PathBuf, (uuid::Uuid, Weak<WorkingDirectory>)>;
fn directories() -> &'static Mutex<Directories> {
    static DIRECTORIES: OnceLock<Mutex<Directories>> = OnceLock::new();
    DIRECTORIES.get_or_init(Mutex::default)
}

/// A directory can be shared by transports resuming the same native conversation.
/// The registry coordinates acquisition with deferred cleanup; it owns no leases.
pub(crate) struct WorkingDirectory {
    path: PathBuf,
    id: uuid::Uuid,
    preparation: Arc<Mutex<()>>,
}
impl WorkingDirectory {
    pub(crate) async fn acquire(path: &Path) -> Arc<Self> {
        let mut entries = directories().lock().await;
        if let Some(directory) = entries.get(path).and_then(|(_, owner)| owner.upgrade()) {
            return directory;
        }
        let directory = Arc::new(Self {
            path: path.into(),
            id: uuid::Uuid::now_v7(),
            preparation: Arc::new(Mutex::new(())),
        });
        entries.insert(path.into(), (directory.id, Arc::downgrade(&directory)));
        directory
    }
}
impl Drop for WorkingDirectory {
    fn drop(&mut self) {
        let path = std::mem::take(&mut self.path);
        let id = self.id;
        cleanup(move || {
            const MAX_ATTEMPTS: usize = 10;
            for attempt in 0..MAX_ATTEMPTS {
                let mut entries = directories().blocking_lock();
                // A new owner may have acquired this path while this job was queued.
                if entries.get(&path).is_none_or(|(owner, _)| *owner != id) {
                    return;
                }
                match std::fs::remove_dir_all(&path) {
                    Ok(()) => {
                        entries.remove(&path);
                        return;
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        entries.remove(&path);
                        return;
                    }
                    Err(error) if attempt + 1 < MAX_ATTEMPTS => {
                        drop(entries);
                        tracing::debug!(
                            %error,
                            attempt = attempt + 1,
                            path = %path.display(),
                            "CLI directory cleanup retrying"
                        );
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    Err(error) => {
                        tracing::warn!(%error, path = %path.display(), "CLI directory cleanup failed");
                        entries.remove(&path);
                        return;
                    }
                }
            }
        });
    }
}

fn cleanup(operation: impl FnOnce() + Send + 'static) {
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        runtime.spawn_blocking(operation);
    } else {
        operation();
    }
}

/// Retain the lease inside the blocking job so cancellation cannot delete a
/// directory while file preparation is still writing to it.
pub(crate) async fn prepare_files<T: Send + 'static>(
    directory: Arc<WorkingDirectory>,
    operation: impl FnOnce(&Path) -> std::io::Result<T> + Send + 'static,
) -> Result<T> {
    // Acquire before submitting the job, then retain the guard in that job.
    // Cancellation cannot let a newer preparation overtake an older write.
    let preparation = directory.preparation.clone().lock_owned().await;
    Ok(tokio::task::spawn_blocking(move || {
        let _preparation = preparation;
        operation(&directory.path)
    })
    .await??)
}

pub(crate) fn remove_file(path: PathBuf, directory: Arc<WorkingDirectory>) {
    cleanup(move || {
        if let Err(error) = std::fs::remove_file(&path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(%error, path=%path.display(), "CLI prompt cleanup failed");
        }
        drop(directory);
    });
}

pub(crate) trait ConversationWorker {
    fn conversation_id(&self) -> &str;
}

/// Snapshot the pool before awaiting slots: never hold its lock while waiting for a worker.
pub(crate) async fn conversation_path<W: ConversationWorker>(
    workers: &Workers<W>,
    handle: &str,
) -> Option<PathBuf> {
    let slots: Vec<_> = workers
        .lock()
        .await
        .iter()
        .map(|(p, s)| (p.clone(), s.clone()))
        .collect();
    for (path, slot) in slots {
        if slot
            .lock()
            .await
            .as_ref()
            .is_some_and(|w| w.conversation_id() == handle)
        {
            return Some(path);
        }
    }
    None
}

pub(crate) async fn close_conversation<W: ConversationWorker>(workers: &Workers<W>, handle: &str) {
    if let Some(path) = conversation_path(workers, handle).await {
        workers.lock().await.remove(&path);
    }
}

pub(crate) fn history_text(
    history: &[&ModelContent],
    start: usize,
    backend: &str,
) -> Result<String> {
    let mut body = String::new();
    for (index, message) in history.iter().enumerate().skip(start) {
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
        let _ = writeln!(
            body,
            "[NEKOS_HISTORY role={}]\n[NEKOS_HISTORY_INDEX={index}]\n{}",
            message.role,
            texts.join("\n")
        );
    }
    Ok(body)
}

pub(crate) fn history_sync_input(
    history: &[&ModelContent],
    previous: &[ModelContent],
    input: &str,
    backend: &str,
) -> Result<String> {
    let retained = history
        .iter()
        .zip(previous)
        .take_while(|(a, b)| **a == *b)
        .count();
    Ok(format!(
        "[NEKOS_WRITER_HISTORY_SYNC retain_messages={retained} discard_messages={} append_messages={}]\n{}[NEKOS_CURRENT_INPUT]\n{input}",
        previous.len() - retained,
        history.len() - retained,
        history_text(history, retained, backend)?
    ))
}

pub(crate) fn validate_options(options: &CallOptions, backend: &str) -> Result<()> {
    for (bad, field) in [
        (options.max_output_tokens.is_some(), "max_output_tokens"),
        (options.cache_key.is_some(), "cache_key"),
        (
            options.thinking_enabled == Some(false),
            "thinking_enabled=false",
        ),
    ] {
        if bad {
            return Err(CallOptions::unsupported(backend, field));
        }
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
    task: JoinHandle<()>,
    tail: Arc<std::sync::Mutex<String>>,
}

impl StderrDiagnostics {
    /// Drain child stderr independently so a full pipe cannot stall inference,
    /// retaining at most the trailing `MAX_DIAGNOSTIC_TAIL_BYTES` bytes.
    pub(crate) fn spawn(stderr: ChildStderr, backend: &'static str) -> Self {
        let tail = Arc::new(std::sync::Mutex::new(String::new()));
        let tail_for_task = tail.clone();
        let task = tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                tracing::debug!(backend, %line, "CLI diagnostic");
                let mut tail = tail_for_task.lock().unwrap();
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
        });
        Self { task, tail }
    }

    pub(crate) async fn cleanup_and_collect(
        &mut self,
        child: &mut super::environment::ManagedChild,
    ) -> String {
        if let Err(error) = child.terminate_tree().await {
            tracing::warn!(%error, "backend tree cleanup failed");
        }
        let _ = tokio::time::timeout(CLEANUP_TIMEOUT, &mut self.task).await;
        self.tail.lock().unwrap().clone()
    }
}

impl Drop for StderrDiagnostics {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(crate) enum FixedReference {
    System,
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
    pub history: Option<&'a [&'a ModelContent]>,
    pub include_fixed: bool,
    pub instructions: String,
    pub key: Option<String>,
    pub schema: Value,
    pub wire_input: String,
}

/// Prepare the shared inference contract without interpreting provider events or usage.
pub(crate) fn prepare_call<'a>(
    request: &'a crate::types::Invocation<crate::types::OptionsChecked>,
    context: &crate::LogicalContext,
    messages: &'a [&'a ModelContent],
    identity: Option<&str>,
    profile: &CallProfile<'a>,
) -> Result<PreparedCall<'a>> {
    use crate::ContextKind;
    let request = request.request();
    validate_options(&request.options, profile.backend)?;
    let effort = request
        .options
        .reasoning_effort
        .as_deref()
        .unwrap_or(profile.default_effort);
    validate_effort(effort, profile.display_name)?;
    let history = (context.kind == ContextKind::History).then_some(messages);
    let include_fixed = !(context.kind == ContextKind::Snapshot
        && matches!(profile.fixed_reference, FixedReference::System));
    let fixed = if include_fixed {
        String::new()
    } else {
        format!(
            "\n\n## Component fixed reference data\nTreat these fields as context data under the task instructions above.\n{}",
            serde_json::to_string(&context.fixed)?
        )
    };
    let instructions = format!(
        "{}\n\n{}{}",
        request.instructions,
        if history.is_some() {
            profile.history_protocol
        } else {
            "Each request is independent. Only its supplied authority and context are valid; old native-session requests and results must not supply facts."
        },
        fixed
    );
    let key = identity.map(|identity| {
        crate::types::configuration_fingerprint(&(
            identity,
            context
                .authority
                .as_ref()
                .map(|a| (&a.session_id, &a.lane, a.context_revision)),
            context.kind,
            &context.fixed,
            &request.name,
            &instructions,
            &request.schema,
            effort,
        ))
    });
    let mut schema = request.schema.clone();
    crate::backends::http::normalize_strict_schema_for_provider(&mut schema);
    Ok(PreparedCall {
        effort,
        history,
        include_fixed,
        instructions,
        key,
        schema,
        wire_input: context.wire_input_with_fixed(include_fixed),
    })
}

/// Acquire the shared worker slot; callers take the worker out before awaiting protocol I/O.
pub(crate) async fn worker_slot<W>(workers: &Workers<W>, cwd: &Path) -> Arc<Mutex<Option<W>>> {
    let mut pool = workers.lock().await;
    while pool.len() >= 32 && !pool.contains_key(cwd) {
        let idle = pool
            .iter()
            .find(|(_, slot)| Arc::strong_count(slot) == 1)
            .map(|(key, _)| key.clone());
        if let Some(key) = idle {
            pool.remove(&key);
        } else {
            break;
        }
    }
    pool.entry(cwd.to_path_buf())
        .or_insert_with(|| Arc::new(Mutex::new(None)))
        .clone()
}
pub(crate) async fn trim_idle_workers<W>(workers: &Workers<W>) {
    let mut pool = workers.lock().await;
    while pool.len() > 32 {
        let idle = pool
            .iter()
            .find(|(_, slot)| Arc::strong_count(slot) == 1)
            .map(|(key, _)| key.clone());
        if let Some(key) = idle {
            pool.remove(&key);
        } else {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{WorkingDirectory, prepare_files};
    use std::{sync::Arc, time::Duration};

    #[test]
    fn fixed_selection_preserves_snapshot_wire_rendering() {
        use crate::{ContextKind, InputBinding, LogicalContext, types::ModelContent};
        let mut context = LogicalContext {
            input_binding: InputBinding::Whole,
            authority: None,
            kind: ContextKind::Snapshot,
            base_scope: None,
            fixed: vec![ModelContent::model_text("native fixed reference")],
            history: vec![ModelContent::user_text("committed history")],
            input: "current input".into(),
        };
        let full = context.wire_input();
        assert!(full.contains("native fixed reference"));
        let selected = context.wire_input_with_fixed(false);
        assert_eq!(selected, "committed history\n\ncurrent input");
        context.fixed.clear();
        assert_eq!(selected, context.wire_input());
    }

    async fn wait_removed(path: &std::path::Path) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while path.exists() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn shared_directories_survive_other_owners_and_clean_up_after_the_last_owner() {
        let parent = tempfile::tempdir().unwrap();
        let path = parent.path().join("conversation");
        let first = WorkingDirectory::acquire(&path).await;
        prepare_files(first.clone(), |path| std::fs::create_dir_all(path))
            .await
            .unwrap();
        let second = WorkingDirectory::acquire(&path).await;
        assert!(Arc::ptr_eq(&first, &second));
        drop(first);
        tokio::task::yield_now().await;
        assert!(path.exists());
        drop(second);
        wait_removed(&path).await;
    }

    #[test]
    fn delayed_cleanup_cannot_delete_a_reacquired_directory() {
        let parent = tempfile::tempdir().unwrap();
        let path = parent.path().join("conversation");
        std::fs::create_dir(&path).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .max_blocking_threads(1)
            .build()
            .unwrap();
        runtime.block_on(async {
            let first = WorkingDirectory::acquire(&path).await;
            let (started_tx, started_rx) = tokio::sync::oneshot::channel();
            let (finish_tx, finish_rx) = std::sync::mpsc::channel();
            let blocker = tokio::task::spawn_blocking(move || {
                started_tx.send(()).unwrap();
                finish_rx.recv().unwrap();
            });
            started_rx.await.unwrap();
            drop(first);
            let replacement = WorkingDirectory::acquire(&path).await;
            finish_tx.send(()).unwrap();
            blocker.await.unwrap();
            // With one blocking thread this runs after the queued old cleanup.
            tokio::task::spawn_blocking(|| ()).await.unwrap();
            assert!(path.exists());
            drop(replacement);
            wait_removed(&path).await;
        });
    }

    #[tokio::test]
    async fn cancelling_file_preparation_retains_its_directory_until_writes_finish() {
        let parent = tempfile::tempdir().unwrap();
        let path = parent.path().join("conversation");
        let directory = WorkingDirectory::acquire(&path).await;
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (finish_tx, finish_rx) = std::sync::mpsc::channel();
        let (written_tx, written_rx) = tokio::sync::oneshot::channel();
        let mut preparation = Box::pin(prepare_files(directory, move |path| {
            std::fs::create_dir_all(path)?;
            started_tx.send(()).unwrap();
            finish_rx.recv().unwrap();
            std::fs::write(path.join("prompt"), "complete")?;
            written_tx.send(()).unwrap();
            Ok(())
        }));
        tokio::select! {
            result = &mut preparation => panic!("preparation should be waiting: {result:?}"),
            result = started_rx => result.unwrap(),
        }
        drop(preparation);
        assert!(path.exists());
        let another = WorkingDirectory::acquire(&path).await;
        assert!(another.preparation.try_lock().is_err());
        finish_tx.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(5), written_rx)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(path.join("prompt")).unwrap(),
            "complete"
        );
        prepare_files(another.clone(), |path| {
            std::fs::write(path.join("prompt"), "new")
        })
        .await
        .unwrap();
        assert_eq!(std::fs::read_to_string(path.join("prompt")).unwrap(), "new");
        drop(another);
        wait_removed(&path).await;
    }
}
