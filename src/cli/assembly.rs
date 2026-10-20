//! Assemble independent function clients from resolved settings.
use nekos::{
    Result,
    config::{ClientPurpose, StartupConfig},
    orchestrator::{Clients, Orchestrator},
    storage::Storage,
};
use std::sync::Arc;
pub(super) async fn run(config: StartupConfig) -> Result<()> {
    let prompts = &config.prompts;
    config.validate_prompts(prompts)?;
    let i = &config.infrastructure;
    for (task, c) in &config.planning {
        if config.planning_active(*task, prompts) {
            c.build_structured(i, None)?;
        }
    }
    // Validate all transports before creating or migrating storage.
    for c in config.audits.values().chain([
        &config.draft,
        &config.revision,
        &config.verification,
        &config.revision_continuity,
    ]) {
        c.build_structured(i, None)?;
    }
    if prompts.corrector.voice_monitor.is_some() {
        config.voice.build_structured(i, None)?;
    }
    if prompts.corrector.balance.is_some() {
        config.balance.build_structured(i, None)?;
    }
    if let Some(p) = config
        .database
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
    {
        std::fs::create_dir_all(p)?;
    }
    let storage = Storage::open(&config.database).await?;
    let planning = config
        .planning
        .iter()
        .filter(|(task, _)| config.planning_active(**task, prompts))
        .map(|(task, c)| Ok((*task, c.build_structured(i, Some(&storage))?)))
        .collect::<Result<_>>()?;
    let role =
        |c: &nekos::config::ClientConfig, purpose| c.build_role(i, &storage, purpose).map(Arc::new);
    let clients = Clients {
        draft: role(&config.draft, ClientPurpose::Writer)?,
        revision: role(&config.revision, ClientPurpose::Writer)?,
        audits: config
            .audits
            .iter()
            .map(|(n, c)| Ok((n.clone(), role(c, ClientPurpose::Corrector)?)))
            .collect::<Result<_>>()?,
        verification: role(&config.verification, ClientPurpose::Corrector)?,
        revision_continuity: role(&config.revision_continuity, ClientPurpose::Corrector)?,
        balance: if prompts.corrector.balance.is_some() {
            Some(role(&config.balance, ClientPurpose::Corrector)?)
        } else {
            None
        },
        voice: if prompts.corrector.voice_monitor.is_some() {
            Some(role(&config.voice, ClientPurpose::Corrector)?)
        } else {
            None
        },
        planning,
    };
    let runtime = Orchestrator::new(storage, clients, config.prompts)?;
    super::repl::run(&runtime, &config.character_canon, &config.player_character).await
}
