//! Replay a captured planner component without opening or modifying gameplay storage.
use clap::Parser;
use nekos::{
    background_planner::BackgroundPlanner,
    llm::StructuredClient,
    prompt_config::PromptConfig,
    runtime_types::{ArchivedTurn, ContextDraft, Session, TranscriptTurn},
    world::WorldState,
};
use serde::Deserialize;
use std::{path::PathBuf, time::Instant};
#[derive(Parser)]
struct Args {
    #[arg(long)]
    fixture: PathBuf,
    #[arg(long)]
    output_dir: PathBuf,
    #[arg(long, default_value = "gpt-6.1-sol")]
    model: String,
    #[arg(long, default_value = "medium")]
    effort: String,
    #[arg(long, default_value_t = 3)]
    repeats: usize,
    #[arg(long, default_value = "drama_events")]
    component: String,
}
#[derive(Deserialize)]
struct Turn {
    turn: ArchivedTurn,
    narrative: String,
}
#[derive(Deserialize)]
struct Fixture {
    session: Session,
    state: WorldState,
    transcript: Vec<Turn>,
    current_time: String,
    scene_context: String,
    character_canon: String,
    current_input: String,
    request_input: serde_json::Value,
    background: nekos::background::BackgroundUpdate,
}
#[tokio::main]
async fn main() -> nekos::Result<()> {
    dotenvy::dotenv().ok();
    let args = Args::parse();
    let fixture: Fixture = serde_json::from_str(&std::fs::read_to_string(&args.fixture)?)?;
    let prompts = PromptConfig::load(std::path::Path::new("prompts.toml"))?;
    let prompt = prompts.planner.unwrap();
    let planner = BackgroundPlanner::new(
        fixture.state,
        prompt.characters,
        prompts.drama_designer.unwrap(),
        ContextDraft {
            session: fixture.session,
            current_time: fixture.current_time,
            scene_context: fixture.scene_context,
            character_canon: fixture.character_canon,
            transcript: fixture
                .transcript
                .into_iter()
                .map(|t| TranscriptTurn {
                    turn: t.turn,
                    narrative: t.narrative,
                })
                .collect(),
        },
        fixture.current_input,
        "latency-replay".into(),
    )?;
    let mut request = planner
        .recognition_requests(&prompt.instructions)?
        .into_iter()
        .find(|r| r.name == args.component)
        .ok_or_else(|| {
            nekos::Error::InvalidPromptConfig(format!("unknown component {}", args.component))
        })?;
    // Use the exact captured payload, not a newly reconstructed approximation.
    request.input = serde_json::to_string(&fixture.request_input)?.into();
    std::fs::create_dir_all(&args.output_dir)?;
    std::fs::write(
        args.output_dir.join("request.json"),
        serde_json::to_string_pretty(&serde_json::json!({
        "name":request.name,"instructions":request.instructions,"developer_instructions":request.developer_instructions,
        "input":fixture.request_input,"schema":request.schema}))?,
    )?;
    let client = nekos::codex_app_server::CodexTransport::new(
        std::env::var("NEKOS_CODEX_BIN").unwrap_or_else(|_| "codex".into()),
        args.model.clone(),
        args.effort.clone(),
    )?;
    for index in 1..=args.repeats {
        let started = Instant::now();
        let result = client.complete(&request).await?;
        let wall_ms = started.elapsed().as_millis() as u64;
        let schema = request
            .decode::<serde_json::Value>(result.clone())
            .map(|_| ());
        let semantic = if schema.is_ok() {
            planner.validate_recognition_component(
                &request.name,
                &result.value,
                &fixture.background,
            )
        } else {
            Err(nekos::Error::InvalidModelOutput("schema failed".into()))
        };
        let artifact = serde_json::json!({"run":index,"model":args.model,"effort":args.effort,"wall_ms":wall_ms,
            "duration_ms":result.metrics.duration_ms,"usage":result.usage,
            "schema_passed":schema.is_ok(),"semantic_passed":semantic.is_ok(),
            "schema_error":schema.err().map(|e|e.to_string()),"semantic_error":semantic.err().map(|e|e.to_string()),"value":result.value});
        std::fs::write(
            args.output_dir.join(format!("run-{index}.json")),
            serde_json::to_string_pretty(&artifact)?,
        )?;
        println!(
            "run={index} wall_ms={wall_ms} schema={} semantic={} usage={}",
            artifact["schema_passed"], artifact["semantic_passed"], artifact["usage"]
        );
    }
    Ok(())
}
