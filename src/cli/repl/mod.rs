//! Wire input, command execution and presentation together.
use nekos::Result;
use nekos::inference::types::StructuredClient;
use nekos::orchestrator::Orchestrator;
use std::io::IsTerminal;
mod command;
mod drama_debug;
mod execute;
mod files;
mod result;
pub(super) mod selector;
mod terminal;

pub async fn run<
    W: StructuredClient,
    C: StructuredClient,
    P: nekos::inference::types::StructuredClient,
>(
    runtime: &Orchestrator<W, C, P>,
    player_character: &str,
    scenes_dir: std::path::PathBuf,
) -> Result<std::process::ExitCode> {
    let mut terminal = terminal::Terminal::new()?;
    let mut executor = execute::Executor::new(runtime, player_character, scenes_dir)
        .await?
        .with_interactive(terminal.is_interactive());
    let initial_echo = executor.initial_echo().await;
    terminal::Terminal::banner(initial_echo.as_ref())?;
    loop {
        terminal.update_completions(
            executor.available_scene_ids().await,
            executor.available_session_ids().await,
        );
        let Some(line) = terminal.read_line(executor.current_session_id())? else {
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
        let execution = if is_turn_generating {
            let show_progress = std::io::stderr().is_terminal();
            let progress = move |p: nekos::orchestrator::TurnProgress| {
                if show_progress {
                    eprintln!("{}", p.description());
                }
            };
            let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
            let ctrl_c_task = tokio::spawn(async move {
                if tokio::signal::ctrl_c().await.is_ok() {
                    eprintln!("正在取消当前回合并清理后端会话...");
                    let _ = cancel_tx.send(());
                    if tokio::signal::ctrl_c().await.is_ok() {
                        std::process::exit(130);
                    }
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
#[cfg(test)]
mod tests;
