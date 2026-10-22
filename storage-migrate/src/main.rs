use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(about = "Inspect or migrate a NEKOS SQLite database offline")]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Inspect an existing database without modifying it.
    Check {
        #[arg(long)]
        database: PathBuf,
    },
    /// Back up and migrate an existing database. Stop the runtime first.
    Apply {
        #[arg(long)]
        database: PathBuf,
    },
}

fn main() -> Result<()> {
    match Args::parse().command {
        Command::Check { database } => {
            let state = nekos_storage_migrate::check(database)?;
            println!("{state:?}");
        }
        Command::Apply { database } => {
            nekos_storage_migrate::apply(database)?;
            println!("Database layout is current.");
        }
    }
    Ok(())
}
