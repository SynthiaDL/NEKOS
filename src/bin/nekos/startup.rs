//! Validate startup settings, open storage, build clients, and enter the session loop.
use crate::session::{execute::Executor, report_worker};
use futures::{StreamExt, stream::FuturesUnordered};
use nekos::{Result, config::StartupConfig, orchestrator::Orchestrator};
use nekos_inference::types::StructuredClient;
use nekos_storage::Storage;

pub(crate) fn run(
    config: StartupConfig,
    service: Option<crate::web::Service>,
) -> impl std::future::Future<Output = Result<std::process::ExitCode>> {
    // Keep the startup future, which owns the complete runtime, off its caller's stack.
    let scenes_dir = config.scenes().clone();
    Box::pin(async move {
        let prepared = config.prepare()?;
        let database = prepared.database();
        if let Some(parent) = database
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent)?;
        }
        let storage = Storage::open(database).await?;
        let player_character = prepared.player_character().clone();
        let runtime = std::sync::Arc::new(Orchestrator::from_startup(storage, prepared)?);
        let probe_runtime = runtime.clone();
        let _version_probe = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(async move {
            probe_runtime.probe_cli_versions().await;
        }));

        Box::pin(run_session(runtime, &player_character, scenes_dir, service)).await
    })
}

pub(crate) async fn run_session<
    W: StructuredClient + 'static,
    C: StructuredClient + 'static,
    P: StructuredClient + 'static,
>(
    runtime: std::sync::Arc<Orchestrator<W, C, P>>,
    player_character: &str,
    scenes_dir: std::path::PathBuf,
    service: Option<crate::web::Service>,
) -> Result<std::process::ExitCode> {
    let mut workers = FuturesUnordered::new();
    let terminal = if service.is_none() {
        Some(crate::cli::terminal::Terminal::new()?)
    } else {
        None
    };
    let mut executor = Executor::new(&runtime, player_character, scenes_dir)
        .await?
        .with_interactive(
            terminal
                .as_ref()
                .is_none_or(crate::cli::terminal::Terminal::is_interactive),
        );
    let outcome = match service {
        Some(server) => Box::pin(server.run(&runtime, &mut executor, &mut workers)).await,
        None => {
            crate::cli::terminal::run_loop(
                &runtime,
                &mut executor,
                terminal.expect("terminal mode"),
                &mut workers,
            )
            .await
        }
    };
    if let Some(session) = executor.foreground.take() {
        runtime.release_images(session.session_id()).await;
        session.close().await;
    }
    while let Some(result) = workers.next().await {
        report_worker(result);
    }
    runtime.shutdown().await;
    outcome
}

#[cfg(test)]
#[path = "startup_tests.rs"]
mod tests;
