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
        /// Rename persisted ADV expression IDs (repeatable OLD=NEW pair).
        #[arg(long = "rename-expression", value_name = "OLD=NEW")]
        rename_expressions: Vec<String>,
    },
    /// Back up and migrate an existing database. Stop the runtime first.
    Apply {
        #[arg(long)]
        database: PathBuf,
        /// Explicitly discard unverified historical activity/scene records, preserving watermarks.
        #[arg(long)]
        reset_unverified_activities: bool,
        /// Rename persisted ADV expression IDs (repeatable OLD=NEW pair).
        #[arg(long = "rename-expression", value_name = "OLD=NEW")]
        rename_expressions: Vec<String>,
    },
}

fn main() -> Result<()> {
    match Args::parse().command {
        Command::Check {
            database,
            rename_expressions,
        } => {
            let expression_renames =
                nekos_storage_migrate::ExpressionRenames::parse_pairs(rename_expressions)?;
            let inspection = nekos_storage_migrate::audit_with_options(
                database,
                &nekos_storage_migrate::MigrationOptions {
                    reset_unverified_activities: false,
                    expression_renames,
                },
            )?;
            let state = inspection.layout;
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
            if !inspection.data_checked {
                println!(
                    "Persistent data inspection deferred until legacy layout import; data is not declared current."
                );
            }
            println!(
                "Persistent format check: {} historical records, {} unverified activity boundaries, {} unsupported/damaged records; {} opaque extension documents (not validated).",
                inspection.legacy_records,
                inspection.reset_required.len(),
                inspection.issues.len(),
                inspection.opaque_documents.len()
            );
            for location in inspection.legacy_locations {
                println!("Historical record: {location}");
            }
            for location in inspection.reset_required {
                println!("Unverified activities: {location}");
            }
            for issue in inspection.issues {
                println!("Unsupported/damaged: {issue}");
            }
            for location in inspection.opaque_documents {
                println!("Opaque extension document: {location}");
            }
        }
        Command::Apply {
            database,
            reset_unverified_activities,
            rename_expressions,
        } => {
            let expression_renames =
                nekos_storage_migrate::ExpressionRenames::parse_pairs(rename_expressions)?;
            let report = nekos_storage_migrate::apply_with_options(
                database,
                &nekos_storage_migrate::MigrationOptions {
                    reset_unverified_activities,
                    expression_renames,
                },
            )?;
            println!(
                "Database layout and checked persistent formats are current; {} records migrated.",
                report.changed_records
            );
            println!(
                "Planning documents materialized: {}",
                report.materialized_documents
            );
            for (category, count) in report.invalidated_caches {
                println!("Invalidated {category}: {count}");
            }
            for location in report.reset_locations {
                println!("Reset unverified activities: {location}");
            }
        }
    }
    Ok(())
}
