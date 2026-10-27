//! Compare explicit prompt variants on frozen drafts using the production audit request builder.
//! Full/sliding history and request rendering follow the selected audit configuration.
use futures::{StreamExt, stream::FuturesUnordered};
use nekos::components::context::StoryContext;
use nekos::components::context::TranscriptTurn;
use nekos::components::review::AuditId;
use nekos::components::review::client::audit_task;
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
    current_input: String,
    state: serde_json::Value,
    draft: TurnDraft,
}

fn frozen_inputs(fixture: Fixture) -> nekos::Result<(StoryContext, String, String, TurnDraft)> {
    let context = StoryContext {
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
    };
    let state: nekos::components::planning::state::PlanningState =
        nekos::components::planning::state::PlanningState::decode(&fixture.state.to_string())?;
    let (_, world) = nekos_tools::world_inputs(&context, &state, None)?;
    Ok((context, world, fixture.current_input, fixture.draft))
}

fn export_request(
    request: &nekos::components::review::requests::AuditRequest,
    path: &std::path::Path,
) -> nekos::Result<()> {
    let artifact = serde_json::json!({
        "instructions": request.instructions,
        "question": request.question,
        "context": {
            "fixed": request.context.fixed,
            "history": request.context.history,
            "input": request.context.input.text(),
            "authority": request.context.authority,
        },
        "schema": nekos::components::review::client::audit_schema(request.task)?,
    });
    std::fs::write(path, serde_json::to_string_pretty(&artifact)?)?;
    Ok(())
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
    let mut names: Vec<String> = args.collect();
    let export_only = names.iter().any(|arg| arg == "--export-only");
    names.retain(|arg| arg != "--export-only");
    let runtime = nekos_tools::runtime_configuration()?;
    nekos_tools::init_logging(&runtime)?;
    let prompts = runtime.review();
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
    let store = if export_only {
        None
    } else {
        Some(nekos::storage::Storage::open(dir.join("probe.sqlite3")).await?)
    };
    let client = if export_only {
        None
    } else {
        Some(
            runtime
                .prepare_selected_client(nekos::config::StartupClient::Audit(audit_id))?
                .build_structured(store.as_ref())?,
        )
    };
    // Variant B: PROBE_APPEND names a file appended to the production question.
    let variant = std::env::var("PROBE_VARIANT").expect("PROBE_VARIANT must label the experiment");
    let variant_audit = variant_audit(audit)?;
    let mut pending = FuturesUnordered::new();
    for name in &names {
        let fixture: Fixture = serde_json::from_str(&std::fs::read_to_string(
            dir.join(format!("fixture-{name}.json")),
        )?)?;
        let (context, world, current_input, draft) = frozen_inputs(fixture)?;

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
                    user_input: &current_input,
                    draft: &draft,
                    world_context_text: &world,
                    attempt_id: &attempt,
                    request_id: &attempt,
                },
            );
            if export_only {
                export_request(
                    &request,
                    &dir.join(format!("request-{variant}-{name}-{run}.json")),
                )?;
                continue;
            }
            let client = client.as_ref().expect("call mode prepared its client");
            pending.push(async move {
                let result = tokio::time::timeout(
                    std::time::Duration::from_secs(300),
                    audit_task(
                        client,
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

fn variant_audit(
    base: &nekos::components::review::config::AuditConfig,
) -> nekos::Result<nekos::components::review::config::AuditConfig> {
    let mut audit = base.clone();
    if let Ok(path) = std::env::var("PROBE_INSTRUCTIONS") {
        audit.instructions = std::fs::read_to_string(path)?;
    }
    if let Ok(path) = std::env::var("PROBE_REPAIR_RULE") {
        audit.instructions.push_str("\n\n");
        audit.instructions.push_str(&std::fs::read_to_string(path)?);
    }
    if let Ok(path) = std::env::var("PROBE_APPEND") {
        audit.question.push_str(&std::fs::read_to_string(path)?);
    }
    Ok(audit)
}
