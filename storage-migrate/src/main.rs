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
            match state {
                nekos_storage_migrate::DatabaseState::Current => {
                    println!(
                        "Database layout is current (v{}).",
                        nekos_storage_schema::VERSION
                    );
                }
                nekos_storage_migrate::DatabaseState::Legacy => {
                    println!("Database layout is legacy and can be migrated with 'apply'.");
                }
                nekos_storage_migrate::DatabaseState::Empty => {
                    println!("Database is empty.");
                }
                nekos_storage_migrate::DatabaseState::RemovedDirector => {
                    println!(
                        "Database uses the removed Director schema and cannot be migrated automatically."
                    );
                }
                nekos_storage_migrate::DatabaseState::UnsupportedVersion(version) => {
                    println!(
                        "Database layout version {version} is unsupported (current is v{}).",
                        nekos_storage_schema::VERSION
                    );
                }
                nekos_storage_migrate::DatabaseState::Unrecognized => {
                    println!("Database layout is unrecognized.");
                }
            }
        }
        Command::Apply { database } => {
            nekos_storage_migrate::apply(database)?;
            println!("Database layout is current.");
        }
    }
    Ok(())
}
