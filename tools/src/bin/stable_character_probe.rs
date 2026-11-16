//! Compare explicit prompt variants on frozen drafts using the production audit request builder.
//! Full/sliding history and request rendering follow the selected audit configuration.
use futures::{StreamExt, stream::FuturesUnordered};
use nekos::components::review::AuditId;
use nekos::components::review::client::audit_task;
use nekos::components::writing::TurnDraft;
use nekos::config::Error as ConfigError;
use nekos::contracts::persistence::Session;
use serde::Deserialize;
use std::path::PathBuf;
#[derive(Deserialize)]
struct Fixture {
    session: Session,
    transcript: Vec<nekos_tools::ReplayTurn>,
    current_time: String,
    scene_context: String,
    current_input: String,
    state: serde_json::Value,
    draft: TurnDraft,
}

#[derive(clap::Parser)]
struct Args {
    directory: PathBuf,
    repeat: usize,
    fixtures: Vec<String>,
    #[arg(long)]
    export_only: bool,
}

#[tokio::main]
async fn main() -> nekos::Result<()> {
    let Args {
        directory: dir,
        repeat,
        fixtures: names,
        export_only,
    } = <Args as clap::Parser>::parse();
    let runtime = nekos_tools::runtime_configuration()?;
    nekos_tools::init_logging(&runtime)?;
    let prompts = runtime.review();
    // Select an audit explicitly; instruction and question variants are independent controls.
    let audit_id = std::env::var("PROBE_AUDIT")
        .map_err(|error| {
            nekos::Error::new(error).context("PROBE_AUDIT must select the audited function")
        })?
        .parse::<AuditId>()
        .map_err(|error| nekos::Error::new(error).context("PROBE_AUDIT"))?;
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
    let mut variant_audit = audit.clone();
    if let Ok(path) = std::env::var("PROBE_INSTRUCTIONS") {
        variant_audit.instructions = std::fs::read_to_string(path)?;
    }
    if let Ok(path) = std::env::var("PROBE_REPAIR_RULE") {
        variant_audit.instructions.push_str("\n\n");
        variant_audit
            .instructions
            .push_str(&std::fs::read_to_string(path)?);
    }
    if let Ok(path) = std::env::var("PROBE_APPEND") {
        variant_audit
            .question
            .push_str(&std::fs::read_to_string(path)?);
    }
    let mut pending = FuturesUnordered::new();
    for name in &names {
        let fixture: Fixture = serde_json::from_str(&std::fs::read_to_string(
            dir.join(format!("fixture-{name}.json")),
        )?)?;
        let context = nekos_tools::story_context(
            fixture.session,
            fixture.transcript,
            fixture.current_time,
            fixture.scene_context,
        );
        let state =
            nekos::components::planning::state::PlanningState::decode(&fixture.state.to_string())?;
        let (_, world) = nekos_tools::world_inputs(&context, &state, None)?;
        let current_input = fixture.current_input;
        let draft = fixture.draft;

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
                std::fs::write(
                    dir.join(format!("request-{variant}-{name}-{run}.json")),
                    serde_json::to_string_pretty(&artifact)?,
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
