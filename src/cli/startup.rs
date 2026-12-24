//! Validate startup settings, open storage, build clients, and enter the REPL.
use nekos::{Result, config::StartupConfig, orchestrator::Orchestrator};
use nekos_storage::Storage;
pub(super) fn run(
    config: StartupConfig,
    service: Option<super::repl::web::Service>,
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

        Box::pin(super::repl::run(
            runtime,
            &player_character,
            scenes_dir,
            service,
        ))
        .await
    })
}

#[cfg(test)]
#[path = "startup_tests.rs"]
mod tests;
