use super::{BACKEND, PreparedEnvironment, STDERR_GRACE};
use crate::backends::cli::StderrDiagnostics;
use std::{
    collections::{BTreeSet, HashMap},
    process::Stdio,
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot},
    time::Instant,
};

const BATCH_DELAY: Duration = Duration::from_millis(250);
const BATCH_MAX: usize = 16;
const CLI_TIMEOUT: Duration = Duration::from_secs(30);
const RETRY_DELAYS: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(4)];

pub(super) enum CleanupCommand {
    Enqueue(String),
    Drain(oneshot::Sender<()>),
    Shutdown(oneshot::Sender<()>),
}

#[derive(Default)]
struct CleanupQueue {
    batch: BTreeSet<String>,
    batch_deadline: Option<Instant>,
    // Includes IDs whose timed retries are exhausted, until pool shutdown.
    attempts: HashMap<String, usize>,
    deadlines: BTreeSet<(Instant, String)>,
}

impl CleanupQueue {
    async fn flush(&mut self, binary: &PreparedEnvironment) {
        self.batch_deadline = None;
        if self.batch.is_empty() {
            return;
        }
        let ids: Vec<_> = std::mem::take(&mut self.batch).into_iter().collect();
        if let Err(error) = clean(binary, &ids).await {
            tracing::debug!(%error, count = ids.len(), "retrying retired Antigravity conversations individually");
            let deadline = Instant::now() + RETRY_DELAYS[0];
            for id in ids {
                self.attempts.insert(id.clone(), 1);
                self.deadlines.insert((deadline, id));
            }
        }
    }

    async fn retry_next(&mut self, binary: &PreparedEnvironment) {
        let (_, id) = self.deadlines.pop_first().expect("scheduled cleanup retry");
        let attempts = self.attempts.get_mut(&id).expect("pending cleanup ID");
        *attempts += 1;
        if let Err(error) = clean(binary, std::slice::from_ref(&id)).await {
            tracing::debug!(%id, %attempts, %error, "retired Antigravity conversation still pending");
            if let Some(delay) = RETRY_DELAYS.get(*attempts - 1) {
                self.deadlines.insert((Instant::now() + *delay, id));
            }
        } else {
            self.attempts.remove(&id);
        }
    }

    async fn finish(mut self, binary: &PreparedEnvironment) {
        self.flush(binary).await;
        for (id, previous) in self.attempts {
            if let Err(error) = clean(binary, std::slice::from_ref(&id)).await {
                tracing::warn!(%id, attempts = previous + 1, %error, "retired Antigravity conversation cleanup failed");
            }
        }
    }
}

pub(super) async fn run_cleanup_actor(
    binary: PreparedEnvironment,
    mut rx: mpsc::UnboundedReceiver<CleanupCommand>,
) {
    let mut queue = CleanupQueue::default();
    loop {
        let retry = queue.deadlines.first().map(|(deadline, _)| *deadline);
        let next = queue.batch_deadline.into_iter().chain(retry).min();
        let command = if let Some(deadline) = next {
            tokio::select! {
                cmd = rx.recv() => cmd,
                () = tokio::time::sleep_until(deadline) => {
                    if queue.batch_deadline == Some(deadline) {
                        queue.flush(&binary).await;
                    } else {
                        queue.retry_next(&binary).await;
                    }
                    continue;
                }
            }
        } else {
            rx.recv().await
        };
        match command {
            Some(CleanupCommand::Enqueue(id)) => {
                if !queue.attempts.contains_key(&id) {
                    queue.batch.insert(id);
                    queue
                        .batch_deadline
                        .get_or_insert_with(|| Instant::now() + BATCH_DELAY);
                    if queue.batch.len() >= BATCH_MAX {
                        queue.flush(&binary).await;
                    }
                }
            }
            Some(CleanupCommand::Drain(reply)) => {
                queue.flush(&binary).await;
                let _ = reply.send(());
            }
            Some(CleanupCommand::Shutdown(reply)) => {
                queue.finish(&binary).await;
                let _ = reply.send(());
                return;
            }
            None => {
                queue.finish(&binary).await;
                return;
            }
        }
    }
}

async fn clean(binary: &PreparedEnvironment, ids: &[String]) -> Result<(), String> {
    let mut child = binary
        .spawn(|command| {
            command
                .args(["conversations", "clean", "--yes"])
                .args(ids)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            Ok(())
        })
        .map_err(|error| error.to_string())?;
    // stdout also contains normal table rows with private conversation titles.
    let mut stdout = StderrDiagnostics::spawn_filtered(
        child.stdout.take().expect("piped cleanup stdout"),
        BACKEND,
        |line| line.starts_with("Warning: delete "),
    );
    let mut stderr =
        StderrDiagnostics::spawn(child.stderr.take().expect("piped cleanup stderr"), BACKEND);
    let status = match tokio::time::timeout(CLI_TIMEOUT, child.wait()).await {
        Ok(Ok(status)) => status,
        failure => {
            let _ = child.terminate_tree().await;
            return Err(match failure {
                Ok(Err(error)) => error.to_string(),
                _ => "conversation cleanup timed out".into(),
            });
        }
    };
    if status.success() {
        tracing::debug!(
            count = ids.len(),
            "cleaned retired Antigravity conversations"
        );
        return Ok(());
    }
    let (details, summary) = tokio::join!(
        stdout.collect_tail(STDERR_GRACE),
        stderr.collect_tail(STDERR_GRACE)
    );
    // agy reports missing IDs on stderr before deleting anything in the batch.
    if let [id] = ids
        && details.is_empty()
        && summary.trim() == format!("Error: conversation \"{id}\" not found")
    {
        return Ok(());
    }
    Err(format!("{status}: {} {}", summary.trim(), details.trim())
        .trim_end()
        .to_owned())
}
