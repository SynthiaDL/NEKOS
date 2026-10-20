//! Replay frozen real drafts through six concurrent Claude audits; no gameplay writes.
use futures::{StreamExt, stream::FuturesUnordered};
use nekos::{
    components::review::client::{ClaudeCodeClient, CorrectorClient},
    contracts::persistence::{ArchivedTurn, Session},
    domain::{
        narrative::TurnDraft,
        turns::{ContextDraft, TranscriptTurn},
        world::WorldState,
    },
    prompt_config::PromptConfig,
};
use serde::Deserialize;
use std::{path::PathBuf, time::Instant};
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
    state: WorldState,
    draft: TurnDraft,
}
#[tokio::main]
async fn main() -> nekos::Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter("nekos=info")
        .with_writer(std::io::stderr)
        .init();
    let dir = PathBuf::from(std::env::args().nth(1).expect("artifact directory"));
    let prompts = PromptConfig::load(std::path::Path::new("prompts.toml"))?;
    let store = nekos::storage::Storage::open(dir.join("probe.sqlite3")).await?;
    let client = ClaudeCodeClient::new(
        store,
        std::env::var("NEKOS_CLAUDE_BIN").unwrap_or_else(|_| "claude".into()),
        "claude-opus-5-5".into(),
        "medium".into(),
        128_000,
    )?;
    for round in 1..=3 {
        let fixture: Fixture = serde_json::from_str(&std::fs::read_to_string(
            dir.join(format!("fixture-{round}.json")),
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
        let (_, world) = nekos_tools::world_inputs(&context, &fixture.state, None)?;
        let voice = prompts.corrector.voice_monitor.as_ref().and_then(|c| {
            nekos::domain::voice_monitor::Window::new(&context, &fixture.draft.narrative, c)
        });
        let mut requests = Vec::new();
        for audit in &prompts.corrector.audits {
            let attempt = format!("corrector-probe-{round}");
            let request = nekos::components::review::requests::audit_request(
                &prompts,
                audit,
                nekos::components::review::requests::AuditInput {
                    context: &context,
                    user_input: &fixture.current_input,
                    draft: &fixture.draft,
                    authority: &world,
                    attempt_id: &attempt,
                    request_id: &attempt,
                },
            )?;
            let instructions = &request.instructions;
            let question = &request.question;
            let logical = &request.context;
            std::fs::write(
                dir.join(format!("request-{round}-{}.json", audit.name)),
                serde_json::to_string_pretty(
                    &serde_json::json!({"instructions":instructions,"question":question,"fixed":logical.fixed,"history":logical.history,"input":logical.input.text(),"authority":logical.authority,"fingerprint":logical.fingerprint()}),
                )?,
            )?;
            requests.push((audit.name.clone(), request));
        }
        let wall = Instant::now();
        let mut pending: FuturesUnordered<_> = requests
            .into_iter()
            .map(|(name, request)| {
                let client = &client;
                async move {
                    let started = Instant::now();
                    let result = tokio::time::timeout(
                        std::time::Duration::from_secs(180),
                        client.audit_task(
                            request.task,
                            &request.instructions,
                            &request.question,
                            &request.context,
                        ),
                    )
                    .await;
                    (name, started.elapsed().as_millis() as u64, result)
                }
            })
            .collect();
        let mut outcomes = Vec::new();
        while let Some((name, wall_ms, result)) = pending.next().await {
            let mut record = match result {
                Ok(Ok(output)) => {
                    serde_json::json!({"name":name,"wall_ms":wall_ms,"value":output.value,"usage":output.usage,"duration_ms":output.metrics.duration_ms,"request_attempts":output.metrics.request_attempts,"retry_wait_ms":output.metrics.retry_wait_ms,"ok":true})
                }
                Ok(Err(e)) => {
                    serde_json::json!({"name":name,"wall_ms":wall_ms,"error":e.to_string(),"ok":false})
                }
                Err(e) => {
                    serde_json::json!({"name":name,"wall_ms":wall_ms,"error":e.to_string(),"ok":false})
                }
            };
            if prompts.corrector.audits.iter().any(|audit| {
                audit.name == name
                    && audit.task == nekos::components::review::client::AuditTask::Character
            }) && record["ok"] == true
                && let Some(v) = &voice
            {
                {
                    let check = record["value"]["voice_style"].clone();
                    let valid = serde_json::from_value(check)
                        .map_err(|e| e.to_string())
                        .and_then(|a| {
                            v.decide(
                                a,
                                prompts.corrector.voice_monitor.as_ref().unwrap(),
                                "probe",
                            )
                            .map_err(|e| e.to_string())
                        });
                    record["voice_validation"] = match valid {
                        Ok(d) => serde_json::json!({"ok":true,"decision":d}),
                        Err(e) => serde_json::json!({"ok":false,"error":e}),
                    };
                }
            }
            std::fs::write(
                dir.join(format!("run-{round}-{name}.json")),
                serde_json::to_string_pretty(&record)?,
            )?;
            println!(
                "round={round} lane={name} wall_ms={wall_ms} ok={}",
                record["ok"]
            );
            outcomes.push(record);
        }
        let record = serde_json::json!({"round":round,"wall_ms":wall.elapsed().as_millis() as u64,"model":"claude-opus-5-5","effort":"medium","history_turns":context.transcript.len(),"outcomes":outcomes});
        std::fs::write(
            dir.join(format!("round-{round}.json")),
            serde_json::to_string_pretty(&record)?,
        )?;
        println!("round={round} all_audits_wall_ms={}", record["wall_ms"]);
        if let Some(runtime) = client.runtime() {
            runtime
                .finish_attempt(
                    &format!("corrector-probe-{round}"),
                    Some("frozen-reference"),
                )
                .await?;
        }
    }
    Ok(())
}
