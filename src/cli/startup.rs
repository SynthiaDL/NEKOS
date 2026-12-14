//! Validate startup settings, open storage, build clients, and enter the REPL.
use nekos::{Result, config::StartupConfig, orchestrator::Orchestrator};
use nekos_storage::Storage;
use std::path::Path;
pub(super) fn run(
    config: StartupConfig,
    config_path: &Path,
    service: Option<super::repl::mobile::Service>,
) -> impl std::future::Future<Output = Result<std::process::ExitCode>> {
    // Keep the startup future, which owns the complete runtime, off its caller's stack.
    let config_dir = config_path.parent().unwrap_or(Path::new("")).to_path_buf();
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
        let scenes_dir = config_dir.join("scenes");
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
#[path = "../../tests/support/runtime.rs"]
mod runtime_fixture;

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn transport_preparation_failure_does_not_create_database_directory() {
        let directory = tempfile::tempdir().unwrap();
        let runtime_fixture = super::runtime_fixture::RuntimeFixture::new();
        let runtime_path = std::path::Path::new("tests/fixtures/config/runtime.toml");
        let database = directory.path().join("not-created/game.sqlite3");
        let mut file: toml::Value =
            toml::from_str(include_str!("../../tests/fixtures/config/runtime.toml")).unwrap();
        file["database"] = database.to_str().unwrap().into();
        // Binding validation succeeds, but transport preparation rejects a missing binary.
        file["llm_backends"]["codex_app_server"]["bin"] = directory
            .path()
            .join(format!("missing-codex{}", std::env::consts::EXE_SUFFIX))
            .to_str()
            .unwrap()
            .into();
        let config = runtime_fixture
            .parse(&toml::to_string(&file).unwrap())
            .unwrap()
            .resolve(runtime_path)
            .unwrap();
        let error = super::run(config, runtime_path, None).await.unwrap_err();
        assert!(
            format!("{error:#}").contains("CLI binary is not a file"),
            "{error:#}"
        );
        assert!(!database.parent().unwrap().exists());
    }
}
