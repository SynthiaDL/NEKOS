//! CLI arguments select a complete file; loading and assembly are reusable library operations.
mod args;
mod assembly;
mod repl;
use clap::Parser;
use nekos::{Result, config::RuntimeFile};
use tracing_subscriber::EnvFilter;
pub(crate) async fn run() -> Result<()> {
    let args = args::Args::parse();
    let config = RuntimeFile::load(&args.config)?;
    let filter = EnvFilter::try_new(&config.infrastructure.log_filter)
        .map_err(|e| nekos::Error::InvalidPromptConfig(format!("invalid log_filter: {e}")))?;
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();
    assembly::run(config).await
}
