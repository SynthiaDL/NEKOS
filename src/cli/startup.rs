//! Validate startup settings, open storage, build clients, and enter the REPL.
use nekos::{
    Result,
    config::StartupConfig,
    orchestrator::{Clients, Orchestrator},
    storage::Storage,
};
use std::sync::Arc;
pub(super) async fn run(config: StartupConfig) -> Result<()> {
    let (
        database,
        workflow,
        planner,
        drama_designer,
        writer_config,
        revision_writer,
        review_config,
        character_canon,
        player_character,
        bindings,
    ) = config.prepare()?.into_parts();
    if let Some(p) = database.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(p)?;
    }
    let storage = Storage::open(&database).await?;
    let planning = bindings
        .planning
        .into_iter()
        .map(|(task, c)| Ok((task, c.build_structured(Some(&storage))?)))
        .collect::<Result<_>>()?;
    let clients = Clients {
        draft: bindings.draft.build_structured(Some(&storage))?,
        revision: bindings.revision.build_structured(Some(&storage))?,
        audits: bindings
            .audits
            .into_iter()
            .map(|(id, c)| Ok((id, c.build_structured(Some(&storage))?)))
            .collect::<Result<_>>()?,
        verification: bindings.verification.build_structured(Some(&storage))?,
        revision_continuity: bindings
            .revision_continuity
            .build_structured(Some(&storage))?,
        balance: bindings
            .balance
            .map(|c| {
                c.build_structured(Some(&storage))
                    .map(|v| Arc::new(v) as Arc<dyn nekos::inference::types::StructuredClient>)
            })
            .transpose()?,
        voice: bindings
            .voice
            .map(|c| {
                c.build_structured(Some(&storage))
                    .map(|v| Arc::new(v) as Arc<dyn nekos::inference::types::StructuredClient>)
            })
            .transpose()?,
        planning,
    };
    let runtime = Orchestrator::new(
        storage,
        clients,
        workflow,
        planner,
        drama_designer,
        writer_config,
        revision_writer,
        review_config,
    )?;
    super::repl::run(&runtime, &character_canon, &player_character).await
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
