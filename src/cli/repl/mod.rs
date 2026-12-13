//! Wire input, command execution and presentation together.
use futures::{FutureExt, StreamExt, stream::FuturesUnordered};
use nekos::Result;
use nekos::orchestrator::Orchestrator;
use nekos_inference::types::StructuredClient;
mod command;
mod drama_debug;
mod execute;
mod files;
pub(in crate::cli) mod mobile;
mod result;
pub(super) mod selector;
mod terminal;

pub(super) async fn run<
    W: StructuredClient + 'static,
    C: StructuredClient + 'static,
    P: nekos_inference::types::StructuredClient + 'static,
>(
    runtime: std::sync::Arc<Orchestrator<W, C, P>>,
    player_character: &str,
    scenes_dir: std::path::PathBuf,
    service: Option<mobile::Service>,
) -> Result<std::process::ExitCode> {
    let mut workers = FuturesUnordered::new();
    let terminal = if service.is_none() {
        Some(terminal::Terminal::new()?)
    } else {
        None
    };
    let mut executor = execute::Executor::new(&runtime, player_character, scenes_dir)
        .await?
        .with_interactive(
            terminal
                .as_ref()
                .is_none_or(terminal::Terminal::is_interactive),
        );
    let outcome = match service {
        Some(server) => Box::pin(server.run(&runtime, &mut executor, &mut workers)).await,
        None => {
            run_loop(
                &runtime,
                &mut executor,
                terminal.expect("terminal mode"),
                &mut workers,
            )
            .await
        }
    };
    if let Some(session) = executor.foreground.take() {
        session.close().await;
    }
    while let Some(result) = workers.next().await {
        report_worker(result);
    }
    runtime.shutdown().await;
    outcome
}

fn report_worker(result: Result<(), std::sync::Arc<nekos::Error>>) {
    if let Err(error) = result {
        tracing::warn!(%error, "prewarm worker failed");
    }
}

async fn prewarm<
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
    match runtime
        .prewarm_setups(session, |attempt_id| {
            tracing::info!(%attempt_id, "setup prewarm ready for adoption");
        })
        .await
    {
        Ok(Some(worker)) => workers.push(worker),
        Ok(None) => {}
        Err(error) => tracing::warn!(%error, "setup prewarm unavailable"),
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

async fn run_loop<
    W: StructuredClient + 'static,
    C: StructuredClient + 'static,
    P: StructuredClient + 'static,
>(
    runtime: &std::sync::Arc<Orchestrator<W, C, P>>,
    executor: &mut execute::Executor<'_, W, C, P>,
    mut terminal: terminal::Terminal,
    workers: &mut FuturesUnordered<nekos::orchestrator::PrewarmWorker>,
) -> Result<std::process::ExitCode> {
    let initial_echo = executor.initial_echo().await;
    terminal::Terminal::banner(
        initial_echo.as_ref(),
        executor.initial_warning.take().as_deref(),
    )?;
    loop {
        while let Some(Some(result)) = workers.next().now_or_never() {
            report_worker(result);
        }
        terminal.update_completions(
            executor.available_scene_ids().await,
            executor.available_session_ids().await,
        );
        let (returned_terminal, line_result) = if terminal.is_interactive()
            && let Some(session_id) = executor.current_session_id().map(str::to_owned)
        {
            prewarm(runtime, executor, workers).await;
            tokio::task::spawn_blocking(move || {
                let res = terminal.read_line(Some(&session_id));
                (terminal, res)
            })
            .await?
        } else {
            let res = terminal.read_line(executor.current_session_id());
            (terminal, res)
        };
        terminal = returned_terminal;
        let Some(line) = line_result? else {
            break;
        };
        let input = line.trim();
        if input.is_empty() {
            continue;
        }
        terminal.record_input(input)?;
        let command = match command::Command::parse(input) {
            Ok(command) => command,
            Err(feedback) => {
                terminal::Terminal::render_parse_feedback(&feedback)?;
                continue;
            }
        };
        let is_turn_generating = command.generates();
        let prior_owner = executor.foreground().cloned();
        let execution = if is_turn_generating {
            let progress = terminal::Terminal::progress_reporter();
            let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
            let ctrl_c_task = tokio::spawn(async move {
                if handle_turn_ctrl_c(
                    tokio::signal::ctrl_c,
                    cancel_tx,
                    terminal::Terminal::print_cancelling,
                )
                .await
                {
                    std::process::exit(130);
                }
            });
            let execution = executor
                .execute_with(command, &progress, Some(cancel_rx))
                .await;
            ctrl_c_task.abort();
            execution
        } else {
            executor.execute(command).await
        };
        if executor.current_session_id() != prior_owner.as_ref().map(|owner| owner.session_id()) {
            while let Some(result) = workers.next().await {
                report_worker(result);
            }
            runtime.wait_for_cleanup().await;
        }
        terminal::Terminal::render(&execution)?;
        for event in &execution.events {
            if let result::Event::OptionPrefill { input, .. } = event {
                terminal.set_prefill(input.clone());
            }
        }
        if !terminal.is_interactive()
            && execution
                .events
                .iter()
                .any(|e| matches!(e, result::Event::TurnCancelled))
        {
            return Ok(std::process::ExitCode::from(130));
        }
        if execution.quit {
            break;
        }
    }
    Ok(std::process::ExitCode::SUCCESS)
}

enum TurnInterrupt {
    Ready(tokio::sync::oneshot::Sender<()>),
    Cancelling { host_ctrl_c: bool },
    Unavailable,
}

impl TurnInterrupt {
    fn request_cancel(&mut self) -> bool {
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

    fn ctrl_c(&mut self, on_cancelling: impl FnOnce()) -> bool {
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

async fn handle_turn_ctrl_c<F, Fut>(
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

#[cfg(test)]
mod tests;
