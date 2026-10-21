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
        .iter()
        .map(|(task, c)| Ok((*task, c.build_structured(Some(&storage))?)))
        .collect::<Result<_>>()?;
    let writer = |c: &nekos::config::ClientConfig<nekos::config::ClientReady>| {
        c.build_writer(&storage).map(Arc::new)
    };
    let review = |c: &nekos::config::ClientConfig<nekos::config::ClientReady>| {
        c.build_review(&storage).map(Arc::new)
    };
    let clients = Clients {
        draft: writer(&bindings.draft)?,
        revision: writer(&bindings.revision)?,
        audits: bindings
            .audits
            .iter()
            .map(|(id, c)| Ok((id.clone(), review(c)?)))
            .collect::<Result<_>>()?,
        verification: review(&bindings.verification)?,
        revision_continuity: review(&bindings.revision_continuity)?,
        balance: bindings
            .balance
            .as_ref()
            .map(|c| {
                c.build_balance(&storage).map(|v| {
                    Arc::new(v) as Arc<dyn nekos::components::balance::client::BalanceClient>
                })
            })
            .transpose()?,
        voice: bindings
            .voice
            .as_ref()
            .map(|c| {
                c.build_voice(&storage)
                    .map(|v| Arc::new(v) as Arc<dyn nekos::components::voice::client::VoiceClient>)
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
