//! Compare explicit prompt variants on frozen drafts using the production audit request builder.
//! Full/sliding history and request rendering follow the selected audit configuration.
use futures::{StreamExt, stream::FuturesUnordered};
use nekos::components::review::AuditId;
use nekos::components::review::client::audit_task;
use nekos::components::writing::TurnDraft;
use nekos::config::Error as ConfigError;
use nekos_contracts::persistence::Session;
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
    // Select an audit explicitly; instruction variants are independent controls.
    let audit_id = std::env::var("PROBE_AUDIT")
        .map_err(|error| {
            nekos::Error::new(error).context("PROBE_AUDIT must select the audited function")
        })?
        .parse::<AuditId>()
        .map_err(|error| nekos::Error::new(error).context("PROBE_AUDIT"))?;
    if prompts.audit(&audit_id).is_none() {
        return Err(ConfigError::InvalidConfiguration(format!(
            "PROBE_AUDIT selects unknown audit id {audit_id}"
        ))
        .into());
    }
    let client = if export_only {
        None
    } else {
        let store = nekos_storage::Storage::open(dir.join("probe.sqlite3")).await?;
        Some(
            runtime
                .prepare_selected_client(nekos::config::StartupClient::Audit(audit_id.clone()))?
                .build_structured(&store)?,
        )
    };
    // Variant B: PROBE_APPEND names a file appended to the production instructions.
    let variant = std::env::var("PROBE_VARIANT").expect("PROBE_VARIANT must label the experiment");
    let mut raw_review = prompts.clone().into_unchecked();
    let variant_audit = raw_review
        .audits
        .iter_mut()
        .find(|a| a.id == audit_id)
        .expect("selected audit exists");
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
            .instructions
            .push_str(&std::fs::read_to_string(path)?);
    }
    let checked_review = raw_review.check()?;
    let variant_audit = checked_review
        .audit(&audit_id)
        .expect("checked review preserves selected audit");
    let mut sessions = nekos_tools::ReplaySessions::default();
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
        let world_prompts = nekos_tools::WorldInputPrompts::from_runtime(&runtime);
        let worlds = nekos_tools::world_inputs(&context, &state, None, &world_prompts)?;
        let current_input = fixture.current_input;
        let draft = fixture.draft.check(&context.session.player_character)?;

        for run in 1..=repeat {
            let out = dir.join(format!("run-{variant}-{name}-{run}.json"));
            if out.exists() {
                continue;
            }
            let attempt = format!("stable-{variant}-{name}-{run}");
            let request = nekos::components::review::requests::audit_request(
                variant_audit,
                nekos::components::review::requests::AuditInput {
                    context: &context,
                    user_input: &current_input,
                    draft: &draft,
                    world_context_text: &worlds.review,
                    continuity_timing_text: &worlds.continuity_timing,
                    attempt_id: &attempt,
                    request_id: &attempt,
                },
            );
            if export_only {
                let artifact = serde_json::json!({
                    "instructions": request.instructions,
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
            let id = &context.session.id;
            let client = sessions.bind(client, id)?;
            pending.push(async move {
                let result = tokio::time::timeout(
                    std::time::Duration::from_secs(300),
                    audit_task(
                        &client,
                        request.task,
                        &request.instructions,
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
    sessions.close().await;
    Ok(())
}
