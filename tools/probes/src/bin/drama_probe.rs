//! Export the Writer's running-gag input without starting a model.
use clap::Parser;
use nekos::config::Error as ConfigError;
use std::path::PathBuf;

#[derive(Parser)]
#[command(about = "Export the Writer continuation for a committed joke (offline)")]
struct Args {
    #[arg(long)]
    input: PathBuf,
    #[arg(long)]
    output: PathBuf,
    #[arg(long)]
    config: PathBuf,
}

fn main() -> nekos::Result<()> {
    let args = Args::parse();
    let config = nekos::components::planning::config::file::load_drama_config(&args.config)?
        .ok_or_else(|| ConfigError::InvalidConfiguration("drama configuration required".into()))?;
    let input: nekos_tools::designer::EscalationInput =
        serde_json::from_str(&std::fs::read_to_string(args.input)?)?;
    let checked = input.check(&config.event_designer().comedy_escalation)?;
    std::fs::write(
        args.output,
        serde_json::to_string_pretty(&checked.export())?,
    )?;
    Ok(())
}
