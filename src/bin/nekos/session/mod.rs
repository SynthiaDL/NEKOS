//! Shared session interaction, command execution, prewarm, and stream rendering layer.
pub(crate) mod command;
pub(crate) mod drama_debug;
pub(crate) mod execute;
pub(crate) mod files;
pub(crate) mod render;
pub(crate) mod result;
pub(crate) mod selector;

use futures::stream::FuturesUnordered;
use nekos::orchestrator::Orchestrator;
use nekos_inference::types::StructuredClient;
use std::io::Write as _;

pub(crate) fn print_cancelling() {
    let _ = writeln!(std::io::stderr().lock(), "正在取消当前回合并清理后端会话...");
}

pub(crate) fn report_worker(result: std::result::Result<(), std::sync::Arc<nekos::Error>>) {
    if let Err(error) = result {
        tracing::warn!(%error, "prewarm worker failed");
    }
}

pub(crate) async fn prewarm<
    W: StructuredClient + 'static,
    C: StructuredClient + 'static,
    P: StructuredClient + 'static,
>(
    runtime: &std::sync::Arc<Orchestrator<W, C, P>>,
    executor: &mut execute::Executor<'_, W, C, P>,
    workers: &mut FuturesUnordered<nekos::orchestrator::PrewarmWorker>,
) {
    let session = executor.foreground.as_mut().expect("selected session");
    match runtime.prewarm_world_recognition(session).await {
        Ok(Some(worker)) => workers.push(worker),
        Ok(None) => {}
        Err(error) => tracing::warn!(%error, "recognition prewarm unavailable"),
    }
    match runtime
        .prewarm_wish_generation(session, |attempt_id| {
            tracing::info!(%attempt_id, "wish prewarm ready for adoption");
        })
        .await
    {
        Ok(Some(worker)) => workers.push(worker),
        Ok(None) => {}
        Err(error) => tracing::warn!(%error, "wish generation prewarm unavailable"),
    }
    match runtime.prewarm_review_bases(session).await {
        Ok(Some(worker)) => workers.push(worker),
        Ok(None) => {}
        Err(error) => tracing::warn!(%error, "review base prewarm unavailable"),
    }
    match runtime.prewarm_writer_draft(session).await {
        Ok(Some(worker)) => workers.push(worker),
        Ok(None) => {}
        Err(error) => tracing::warn!(%error, "writer draft prewarm unavailable"),
    }
}

pub(crate) enum TurnInterrupt {
    Ready(tokio::sync::oneshot::Sender<()>),
    Cancelling { host_ctrl_c: bool },
    Unavailable,
}

impl TurnInterrupt {
    pub(crate) fn request_cancel(&mut self) -> bool {
        if !matches!(self, Self::Ready(_)) {
            return false;
        }
        if let Self::Ready(tx) = std::mem::replace(self, Self::Unavailable)
            && tx.send(()).is_ok()
        {
            *self = Self::Cancelling { host_ctrl_c: false };
            return true;
        }
        false
    }

    pub(crate) fn ctrl_c(&mut self, on_cancelling: impl FnOnce()) -> bool {
        match self {
            Self::Cancelling { host_ctrl_c: true } => return true,
            Self::Cancelling { host_ctrl_c } => {
                *host_ctrl_c = true;
                on_cancelling();
            }
            Self::Ready(_) => {
                if self.request_cancel() {
                    *self = Self::Cancelling { host_ctrl_c: true };
                    on_cancelling();
                }
            }
            Self::Unavailable => {}
        }
        false
    }
}

pub(crate) async fn handle_turn_ctrl_c<F, Fut>(
    mut wait_ctrl_c: F,
    cancel_tx: tokio::sync::oneshot::Sender<()>,
    mut on_cancelling: impl FnMut(),
) -> bool
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = std::io::Result<()>>,
{
    let mut interrupt = TurnInterrupt::Ready(cancel_tx);
    while !matches!(interrupt, TurnInterrupt::Unavailable) && wait_ctrl_c().await.is_ok() {
        if interrupt.ctrl_c(&mut on_cancelling) {
            return true;
        }
    }
    false
}
