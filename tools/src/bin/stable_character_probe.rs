//! Compare explicit prompt variants on frozen drafts using the production audit request builder.
//! Voice handling and full/sliding history follow the selected audit configuration.
use futures::{StreamExt, stream::FuturesUnordered};
use nekos::{
    components::review::client::{CodexAppServerClient, CorrectorClient},
    contracts::persistence::{ArchivedTurn, Session},
    domain::{
        narrative::TurnDraft,
        turns::{ContextDraft, TranscriptTurn},
    },
    prompt_config::PromptConfig,
};
use serde::Deserialize;
use std::path::PathBuf;
#[derive(Deserialize)]
struct Turn {
    turn: ArchivedTurn,
    narrative: String,
}
#[derive(Deserialize)]
struct Fixture {
    session: Session,
    transcript: Vec<Turn>,
    current_time: String,
    scene_context: String,
    character_canon: String,
    current_input: String,
    state: serde_json::Value,
    draft: TurnDraft,
}
#[tokio::main]
async fn main() -> nekos::Result<()> {
    dotenvy::dotenv().ok();
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect("artifact directory"));
    let repeat: usize = args.next().map_or(1, |r| r.parse().unwrap());
    let names: Vec<String> = args.collect();
    let prompts = PromptConfig::load(std::path::Path::new("prompts.toml"))?;
    let store = nekos::storage::Storage::open(dir.join("probe.sqlite3")).await?;
    let client = CodexAppServerClient::new(
        store,
        std::env::var("NEKOS_CODEX_BIN").unwrap_or_else(|_| "codex".into()),
        std::env::var("NEKOS_CORRECTOR_MODEL").unwrap_or_else(|_| "gpt-6.1-sol".into()),
        std::env::var("NEKOS_CORRECTOR_REASONING_EFFORT").unwrap_or_else(|_| "medium".into()),
    )?;
    // Select an audit explicitly; instruction and question variants are independent controls.
    let audit_name = std::env::var("PROBE_AUDIT").unwrap_or_else(|_| "stable_character".into());
    let base_instructions = variant_instructions(&prompts.corrector.instructions)?;
    let audit = prompts
        .corrector
        .audits
        .iter()
        .find(|a| a.name == audit_name)
        .expect("production audit");
    // Variant B: PROBE_APPEND names a file appended to the production question.
    let variant = std::env::var("PROBE_VARIANT").unwrap_or_else(|_| "A".into());
    let append = std::env::var("PROBE_APPEND")
        .map_or_else(|_| Ok(String::new()), std::fs::read_to_string)?;
    let mut pending = FuturesUnordered::new();
    for name in &names {
        let fixture: Fixture = serde_json::from_str(&std::fs::read_to_string(
            dir.join(format!("fixture-{name}.json")),
        )?)?;
        let context = ContextDraft {
            session: fixture.session,
            transcript: fixture
                .transcript
                .into_iter()
                .map(|t| TranscriptTurn {
                    turn: t.turn,
                    narrative: t.narrative,
                })
                .collect(),
            current_time: fixture.current_time,
            scene_context: fixture.scene_context,
            character_canon: fixture.character_canon,
        };
        let state: nekos::domain::world::WorldState =
            nekos::domain::world::WorldState::decode(&fixture.state.to_string())?;
        let (_, world) = nekos_tools::world_inputs(&context, &state, None)?;
        let mut variant_prompts = prompts.clone();
        variant_prompts
            .corrector
            .instructions
            .clone_from(&base_instructions);
        let mut variant_audit = audit.clone();
        variant_audit.question.push_str(&append);
        for run in 1..=repeat {
            let out = dir.join(format!("run-{variant}-{name}-{run}.json"));
            if out.exists() {
                continue;
            }
            let attempt = format!("stable-{variant}-{name}-{run}");
            let request = nekos::components::review::requests::audit_request(
                &variant_prompts,
                &variant_audit,
                nekos::components::review::requests::AuditInput {
                    context: &context,
                    user_input: &fixture.current_input,
                    draft: &fixture.draft,
                    authority: &world,
                    attempt_id: &attempt,
                    request_id: &attempt,
                },
            )?;
            let client = &client;
            pending.push(async move {
                let result = tokio::time::timeout(
                    std::time::Duration::from_secs(300),
                    client.audit_task(
                        request.task,
                        &request.instructions,
                        &request.question,
                        &request.context,
                    ),
                )
                .await;
                let record = match result {
                    Ok(Ok(o)) => serde_json::json!({"ok":true,"value":o.value}),
                    Ok(Err(e)) => serde_json::json!({"ok":false,"error":e.to_string()}),
                    Err(e) => serde_json::json!({"ok":false,"error":e.to_string()}),
                };
                (out, record)
            });
        }
    }
    while let Some((out, record)) = pending.next().await {
        println!("{} ok={}", out.display(), record["ok"]);
        std::fs::write(&out, serde_json::to_string_pretty(&record)?)?;
    }
    Ok(())
}

fn variant_instructions(base: &str) -> nekos::Result<String> {
    let mut base_instructions = base.to_owned();
    if let Ok(path) = std::env::var("PROBE_INSTRUCTIONS") {
        base_instructions = std::fs::read_to_string(path)?;
    }
    if let Ok(path) = std::env::var("PROBE_REPAIR_RULE") {
        base_instructions.push_str("\n\n");
        base_instructions.push_str(&std::fs::read_to_string(path)?);
    }
    Ok(base_instructions)
}
