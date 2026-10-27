//! Validate startup settings, open storage, build clients, and enter the REPL.
use nekos::{Result, config::StartupConfig, orchestrator::Orchestrator, storage::Storage};
pub(super) fn run(config: StartupConfig) -> impl std::future::Future<Output = Result<()>> {
    // Keep the startup future, which owns the complete runtime, off its caller's stack.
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
        let runtime = Orchestrator::from_startup(storage, prepared)?;
        super::repl::run(&runtime, &player_character).await
    })
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn transport_preparation_failure_does_not_create_database_directory() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("not-created/game.sqlite3");
        let mut file: toml::Value = toml::from_str(include_str!("../../runtime.toml")).unwrap();
        file["database"] = database.to_str().unwrap().into();
        // Binding validation succeeds, but the transport rejects this ratio.
        file["llm_backends"]["codex_app_server"]["cache_read_ratio"] = 1.0.into();
        let config = nekos::config::RuntimeConfigFile::parse(&toml::to_string(&file).unwrap())
            .unwrap()
            .resolve(std::path::Path::new("runtime.toml"), |_| None)
            .unwrap();
        let error = super::run(config).await.unwrap_err();
        assert!(format!("{error:#}").contains("cache read ratio"));
        assert!(!database.parent().unwrap().exists());
    }
}
