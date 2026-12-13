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
    let serve = match args.command {
        Some(args::Entry::Backend { action }) => return backend::run(&args.config, action).await,
        Some(args::Entry::Serve { bind, tls_dir }) => Some((bind, tls_dir)),
        None => None,
    };
    let config = RuntimeConfigFile::load(&args.config)
        .with_context(|| format!("加载运行时配置 {} 失败", args.config.display()))?;
    tracing_subscriber::fmt()
        .with_env_filter(config.logging().filter.clone())
        .with_writer(std::io::stderr)
        .with_target(false)
        .init();
    let service = match serve {
        Some((bind, tls_dir)) => Some(repl::mobile::Service::bind(bind, &tls_dir).await?),
        None => None,
    };
    startup::run(config, &args.config, service).await
}

mod error;
