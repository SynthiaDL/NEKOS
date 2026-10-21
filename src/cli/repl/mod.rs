//! Wire input, command execution and presentation together.
use nekos::Result;
use nekos::components::review::client::CorrectorClient;
use nekos::components::writing::client::WriterClient;
use nekos::orchestrator::Orchestrator;
mod command;
mod drama_debug;
mod execute;
mod files;
mod output;
mod result;
mod terminal;

pub async fn run<
    W: WriterClient,
    C: CorrectorClient,
    P: nekos::inference::types::StructuredClient,
>(
    runtime: &Orchestrator<W, C, P>,
    initial_canon: &str,
    player_character: &str,
) -> Result<()> {
    let mut executor = execute::Executor::new(runtime, initial_canon, player_character).await?;
    let mut terminal = terminal::Terminal::new()?;
    terminal::Terminal::banner(executor.current())?;
    while let Some(line) = terminal.read_line(executor.current())? {
        let input = line.trim();
        if input.is_empty() {
            continue;
        }
        terminal.remember(input)?;
        let execution = executor.execute(command::Command::parse(input)).await;
        terminal::Terminal::render(&execution)?;
        if execution.quit {
            break;
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests;
