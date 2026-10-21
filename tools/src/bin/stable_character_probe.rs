//! Compare explicit prompt variants on frozen drafts using the production audit request builder.
//! Full/sliding history and request rendering follow the selected audit configuration.
use futures::{StreamExt, stream::FuturesUnordered};
use nekos::components::context::CommittedContext;
use nekos::components::context::TranscriptTurn;
use nekos::components::review::AuditId;
use nekos::components::review::client::CorrectorClient;
use nekos::components::writing::TurnDraft;
use nekos::config::Error as ConfigError;
use nekos::contracts::persistence::ArchivedTurn;
use nekos::contracts::persistence::Session;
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

fn selected_audit_id() -> nekos::Result<AuditId> {
    std::env::var("PROBE_AUDIT")
        .map_err(|error| {
            nekos::Error::new(error).context("PROBE_AUDIT must select the audited function")
        })?
        .parse::<AuditId>()
        .map_err(|error| nekos::Error::new(error).context("PROBE_AUDIT"))
}

#[tokio::main]
async fn main() -> nekos::Result<()> {
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect("artifact directory"));
    let repeat: usize = args
        .next()
        .expect("explicit repeat count")
        .parse()
        .expect("repeat count");
    let names: Vec<String> = args.collect();
    let runtime = nekos_tools::runtime_configuration()?;
    nekos_tools::init_logging(&runtime)?;
    let prompts = runtime.review();
    let store = nekos::storage::Storage::open(dir.join("probe.sqlite3")).await?;
    // Select an audit explicitly; instruction and question variants are independent controls.
    let audit_id = selected_audit_id()?;
    let audit = prompts
        .audits
        .iter()
        .find(|a| a.id == audit_id)
        .ok_or_else(|| {
            ConfigError::InvalidConfiguration(format!(
                "PROBE_AUDIT selects unknown audit id {audit_id}"
            ))
        })?;
    let base_instructions = variant_instructions(&audit.instructions)?;
    let client_config = runtime
        .audits()
        .get(&audit_id)
        .ok_or_else(|| ConfigError::InvalidConfiguration("missing selected audit client".into()))?;
    let client = nekos::config::prepare_client(client_config.clone(), runtime.llm_backends())?
        .build_review(&store)?;
    // Variant B: PROBE_APPEND names a file appended to the production question.
    let variant = std::env::var("PROBE_VARIANT").expect("PROBE_VARIANT must label the experiment");
    let append = std::env::var("PROBE_APPEND")
        .map_or_else(|_| Ok(String::new()), std::fs::read_to_string)?;
    let mut pending = FuturesUnordered::new();
    for name in &names {
        let fixture: Fixture = serde_json::from_str(&std::fs::read_to_string(
            dir.join(format!("fixture-{name}.json")),
        )?)?;
        let context = CommittedContext {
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
        let state: nekos::components::planning::world::WorldState =
            nekos::components::planning::world::WorldState::decode(&fixture.state.to_string())?;
        let (_, world) = nekos_tools::world_inputs(&context, &state, None)?;

        let mut variant_audit = audit.clone();
        variant_audit.instructions.clone_from(&base_instructions);
        variant_audit.question.push_str(&append);
        for run in 1..=repeat {
            let out = dir.join(format!("run-{variant}-{name}-{run}.json"));
            if out.exists() {
                continue;
            }
            let attempt = format!("stable-{variant}-{name}-{run}");
            let request = nekos::components::review::requests::audit_request(
                &variant_audit,
                nekos::components::review::requests::AuditInput {
                    context: &context,
                    user_input: &fixture.current_input,
                    draft: &fixture.draft,
                    world_context_text: &world,
                    attempt_id: &attempt,
                    request_id: &attempt,
                },
            );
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
