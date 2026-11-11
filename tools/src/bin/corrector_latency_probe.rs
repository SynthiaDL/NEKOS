//! Replay frozen real drafts through six concurrent Claude audits; no gameplay writes.
use clap::Parser;
use futures::{StreamExt, stream::FuturesUnordered};
use nekos::components::context::StoryContext;
use nekos::components::context::TranscriptTurn;
use nekos::components::planning::state::PlanningState;
use nekos::components::review::client::audit_task;
use nekos::components::writing::TurnDraft;
use nekos::config::Error as ConfigError;
use nekos::contracts::persistence::ArchivedTurn;
use nekos::contracts::persistence::Session;
use nekos::inference::types::StructuredClient;
use serde::Deserialize;
use std::{path::PathBuf, time::Instant};
#[derive(Parser)]
struct Args {
    directory: PathBuf,
}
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
    state: PlanningState,
    draft: TurnDraft,
}
#[tokio::main]
#[expect(
    clippy::too_many_lines,
    reason = "keep experiment setup, measurement, and artifact export as one explicit sequence"
)]
async fn main() -> nekos::Result<()> {
    let dir = Args::parse().directory;
    let runtime = nekos_tools::runtime_configuration()?;
    nekos_tools::init_logging(&runtime)?;
    let prompts = runtime.review();
    let store = nekos::storage::Storage::open(dir.join("probe.sqlite3")).await?;
    let clients = runtime
        .audits()
        .iter()
        .map(|(id, config)| {
            if config.backend().kind() != nekos::config::BackendKind::ClaudeCode {
                return Err(ConfigError::InvalidConfiguration(
                    "corrector_latency_probe requires explicit Claude Code settings for each audited function".into(),
                ).into());
            }
            let client = runtime
                .prepare_selected_client(nekos::config::StartupClient::Audit(id.clone()))?
                .build_structured(Some(&store))?;
            Ok((id.clone(), client))
        })
        .collect::<nekos::Result<std::collections::BTreeMap<_, _>>>()?;
    for round in 1..=3 {
        let fixture: Fixture = serde_json::from_str(&std::fs::read_to_string(
            dir.join(format!("fixture-{round}.json")),
        )?)?;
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
        let (_, world) = nekos_tools::world_inputs(&context, &fixture.state, None)?;
        let mut requests = Vec::new();
        for audit in &prompts.audits {
            let attempt = format!("corrector-probe-{round}");
            let request = nekos::components::review::requests::audit_request(
                audit,
                nekos::components::review::requests::AuditInput {
                    context: &context,
                    user_input: &fixture.current_input,
                    draft: &fixture.draft,
                    world_context_text: &world,
                    attempt_id: &attempt,
                    request_id: &attempt,
                },
            );
            let instructions = &request.instructions;
            let question = &request.question;
            let logical = &request.context;
            std::fs::write(
                dir.join(format!("request-{round}-{}.json", audit.id)),
                serde_json::to_string_pretty(
                    &serde_json::json!({"instructions":instructions,"question":question,"fixed":logical.fixed,"history":logical.history,"input":logical.input.text(),"authority":logical.authority,"fingerprint":logical.fingerprint()}),
                )?,
            )?;
            requests.push((audit.id.clone(), request));
        }
        let wall = Instant::now();
        let mut pending: FuturesUnordered<_> = requests
            .into_iter()
            .map(|(id, request)| {
                let client = &clients[&id];
                async move {
                    let started = Instant::now();
                    let result = tokio::time::timeout(
                        std::time::Duration::from_secs(180),
                        audit_task(
                            client,
                            request.task,
                            &request.instructions,
                            &request.question,
                            &request.context,
                        ),
                    )
                    .await;
                    (id, started.elapsed().as_millis(), result)
                }
            })
            .collect();
        let mut outcomes = Vec::new();
        while let Some((id, wall_ms, result)) = pending.next().await {
            let configured = &runtime.audits()[&id];
            let model = configured.model();
            let effort = configured.backend().reasoning_effort();
            let record = match result {
                Ok(Ok(output)) => {
                    serde_json::json!({"id":id,"model":model,"effort":effort,"wall_ms":wall_ms,"value":output.value,"usage":output.usage,"duration_ms":output.metrics.duration_ms,"request_attempts":output.metrics.request_attempts,"retry_wait_ms":output.metrics.retry_wait_ms,"ok":true})
                }
                Ok(Err(e)) => {
                    serde_json::json!({"id":id,"model":model,"effort":effort,"wall_ms":wall_ms,"error":e.to_string(),"ok":false})
                }
                Err(e) => {
                    serde_json::json!({"id":id,"model":model,"effort":effort,"wall_ms":wall_ms,"error":e.to_string(),"ok":false})
                }
            };
            std::fs::write(
                dir.join(format!("run-{round}-{id}.json")),
                serde_json::to_string_pretty(&record)?,
            )?;
            println!(
                "round={round} lane={id} wall_ms={wall_ms} ok={}",
                record["ok"]
            );
            outcomes.push(record);
        }
        let configured_audits: std::collections::BTreeMap<_, _> = runtime
            .audits()
            .iter()
            .map(|(id, cfg)| {
                (
                    id.as_str(),
                    serde_json::json!({
                        "model": cfg.model(),
                        "effort": cfg.backend().reasoning_effort(),
                    }),
                )
            })
            .collect();
        let record = serde_json::json!({"round":round,"wall_ms":wall.elapsed().as_millis(),"audits":configured_audits,"history_turns":context.transcript.len(),"outcomes":outcomes});
        std::fs::write(
            dir.join(format!("round-{round}.json")),
            serde_json::to_string_pretty(&record)?,
        )?;
        println!("round={round} all_audits_wall_ms={}", record["wall_ms"]);
        for client in clients.values() {
            if let Some(runtime) = client.runtime() {
                runtime
                    .finish_attempt(
                        &format!("corrector-probe-{round}"),
                        Some("frozen-reference"),
                    )
                    .await?;
            }
        }
    }
    Ok(())
}
