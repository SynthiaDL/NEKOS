//! Wire input, command execution and presentation together.
use futures::{FutureExt, StreamExt, stream::FuturesUnordered};
use nekos::Result;
use nekos::orchestrator::Orchestrator;
use nekos_inference::types::StructuredClient;
mod command;
mod drama_debug;
mod execute;
mod files;
mod result;
pub(super) mod selector;
mod terminal;

pub async fn run<
    W: StructuredClient + 'static,
    C: StructuredClient + 'static,
    P: nekos_inference::types::StructuredClient + 'static,
>(
    runtime: std::sync::Arc<Orchestrator<W, C, P>>,
    player_character: &str,
    scenes_dir: std::path::PathBuf,
) -> Result<std::process::ExitCode> {
    let mut workers = FuturesUnordered::new();
    let terminal = terminal::Terminal::new()?;
    let mut executor = execute::Executor::new(&runtime, player_character, scenes_dir)
        .await?
        .with_interactive(terminal.is_interactive());
    let outcome = run_loop(&runtime, &mut executor, terminal, &mut workers).await;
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
        let is_turn_generating = matches!(
            command,
            command::Command::Turn(_)
                | command::Command::Continue
                | command::Command::Retry
                | command::Command::Options(_)
                | command::Command::Choose { edit: false, .. }
        );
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

async fn handle_turn_ctrl_c<F, Fut>(
    mut wait_ctrl_c: F,
    cancel_tx: tokio::sync::oneshot::Sender<()>,
    on_cancelling: impl FnOnce(),
) -> bool
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = std::io::Result<()>>,
{
    if wait_ctrl_c().await.is_ok() && cancel_tx.send(()).is_ok() {
        on_cancelling();
        if wait_ctrl_c().await.is_ok() {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests;
