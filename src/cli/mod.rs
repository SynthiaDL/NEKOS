//! Select runtime configuration, initialize logging, and start the CLI application.
mod args;
mod repl;
mod startup;
use anyhow::Context as _;
use clap::Parser;
use nekos::{Result, config::RuntimeConfigFile};
pub(crate) async fn run() -> Result<()> {
    let args = args::Args::parse();
    let config = RuntimeConfigFile::load(&args.config)
        .with_context(|| format!("loading runtime configuration {}", args.config.display()))?;
    tracing_subscriber::fmt()
        .with_env_filter(config.logging().filter.clone())
        .with_target(false)
        .init();
    startup::run(config).await
}

mod error;
