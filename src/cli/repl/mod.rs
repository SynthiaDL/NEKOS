//! Wire input, command execution and presentation together.
use nekos::Result;
use nekos::inference::types::StructuredClient;
use nekos::orchestrator::Orchestrator;
mod command;
mod drama_debug;
mod execute;
mod files;
mod output;
mod result;
mod terminal;

pub async fn run<
    W: StructuredClient,
    C: StructuredClient,
    P: nekos::inference::types::StructuredClient,
>(
    runtime: &Orchestrator<W, C, P>,
    player_character: &str,
) -> Result<()> {
    let mut executor = execute::Executor::new(runtime, player_character).await?;
    let mut terminal = terminal::Terminal::new()?;
    terminal::Terminal::banner(executor.current_session_id())?;
    while let Some(line) = terminal.read_line(executor.current_session_id())? {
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
        let execution = executor.execute(command).await;
        terminal::Terminal::render(&execution)?;
        if execution.quit {
            break;
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests;
