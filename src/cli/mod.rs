//! Select runtime configuration, initialize logging, and start the CLI application.
mod args;
mod backend;
mod backend_terminal;
mod repl;
mod startup;
use anyhow::Context as _;
use clap::Parser;
use nekos::{Result, config::RuntimeConfigFile};

pub(crate) async fn run() -> Result<std::process::ExitCode> {
    let args = args::Args::parse();
    if let Some(command) = args.command {
        return backend::run(&args.config, command).await;
    }
    let config = RuntimeConfigFile::load(&args.config)
        .with_context(|| format!("加载运行时配置 {} 失败", args.config.display()))?;
    tracing_subscriber::fmt()
        .with_env_filter(config.logging().filter.clone())
        .with_writer(std::io::stderr)
        .with_target(false)
        .init();
    startup::run(config, &args.config).await
}

mod error;
