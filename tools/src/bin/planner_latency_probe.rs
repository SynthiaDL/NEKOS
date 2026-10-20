//! Replay a captured planner component without opening or modifying gameplay storage.
use clap::{Parser, ValueEnum};
use nekos::{
    components::planning::{BackgroundPlanner, PlanningTask, RecognitionResult},
    contracts::persistence::{ArchivedTurn, Session},
    domain::{
        turns::{ContextDraft, TranscriptTurn},
        world::WorldState,
    },
    inference::types::StructuredClient,
    prompt_config::PromptConfig,
};
use serde::Deserialize;
use std::{path::PathBuf, sync::Arc, time::Instant};
#[derive(Clone, Copy, Debug, ValueEnum)]
enum Component {
    #[value(name = "drama_persona")]
    Persona,
    #[value(name = "drama_interaction")]
    Interaction,
    #[value(name = "drama_events")]
    Events,
    #[value(name = "drama_metrics")]
    Metrics,
    #[value(name = "drama_characterizations")]
    Characterizations,
}
impl Component {
    fn task(self) -> PlanningTask {
        match self {
            Self::Persona => PlanningTask::Persona,
            Self::Interaction => PlanningTask::Interaction,
            Self::Events => PlanningTask::Events,
            Self::Metrics => PlanningTask::Metrics,
            Self::Characterizations => PlanningTask::Characterizations,
        }
    }
}
#[derive(Parser)]
struct Args {
    #[arg(long, default_value = "codex")]
    backend: String,
    #[arg(long)]
    fixture: PathBuf,
    #[arg(long)]
    output_dir: PathBuf,
    /// Replay exact frozen instructions/input/schema instead of current prompt text.
    #[arg(long)]
    request_file: Option<PathBuf>,
    #[arg(long, default_value = "gpt-6.1-sol")]
    model: String,
    #[arg(long, default_value = "medium")]
    effort: String,
    #[arg(long, default_value_t = 3)]
    repeats: usize,
    #[arg(long, default_value = "drama_events")]
    component: Component,
    /// Append controlled committed turns and rebuild component windows between calls.
    #[arg(long)]
    continuous: bool,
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
    #[serde(default)]
    request_input: Option<serde_json::Value>,
    background: nekos::domain::background::BackgroundUpdate,
}
#[tokio::main]
async fn main() -> nekos::Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new("nekos=info"))
        .with_writer(std::io::stderr)
        .init();
    let args = Args::parse();
    let fixture: Fixture = serde_json::from_str(&std::fs::read_to_string(&args.fixture)?)?;
    let prompts = PromptConfig::load(std::path::Path::new("prompts.toml"))?;
    let prompt = prompts.planner.unwrap();
    if args.continuous && args.request_file.is_some() {
        return Err(nekos::Error::InvalidPromptConfig(
            "continuous replay cannot override a frozen request".into(),
        ));
    }
    let state = fixture.state.clone();
    let characters = prompt.characters.clone();
    let config = prompts.drama_designer.unwrap();
    let mut context = ContextDraft {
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
    };
    let build_planner = |context: ContextDraft| {
        BackgroundPlanner::new(
            state.clone(),
            (config.clone())
                .into_validated(&(characters.clone()))
                .unwrap(),
            context,
            fixture.current_input.clone(),
            "latency-replay".into(),
        )
    };
    let mut planner = build_planner(context.clone())?;
    let mut task = planner
        .recognition_tasks(&prompt.instructions)?
        .into_iter()
        .find(|r| r.task == args.component.task())
        .ok_or_else(|| {
            nekos::Error::InvalidPromptConfig(format!(
                "component {:?} is not applicable at this boundary",
                args.component
            ))
        })?;
    // Use the exact captured payload, not a newly reconstructed approximation.
    if let Some(input) = &fixture.request_input {
        task.request.input = serde_json::to_string(input)?.into();
    }
    if let Some(path) = &args.request_file {
        let frozen: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
        task.request.instructions = frozen["instructions"]
            .as_str()
            .ok_or_else(|| {
                nekos::Error::InvalidPromptConfig("frozen request missing instructions".into())
            })?
            .into();
        task.request.developer_instructions = frozen["developer_instructions"]
            .as_str()
            .unwrap_or("")
            .into();
        task.request.input = serde_json::to_string(&frozen["input"])?.into();
        task.request.schema = frozen["schema"].clone();
    }
    std::fs::create_dir_all(&args.output_dir)?;
    std::fs::write(
        args.output_dir.join("request.json"),
        serde_json::to_string_pretty(&serde_json::json!({
        "name":task.request.name,"instructions":task.request.instructions,"developer_instructions":task.request.developer_instructions,
        "input":serde_json::from_str::<serde_json::Value>(&task.request.input.text())?,"schema":task.request.schema}))?,
    )?;
    let client: Arc<dyn StructuredClient> = match args.backend.as_str() {
        "codex" => Arc::new(
            nekos::inference::backends::codex_app_server::CodexTransport::new(
                std::env::var("NEKOS_CODEX_BIN").unwrap_or_else(|_| "codex".into()),
                args.model.clone(),
                args.effort.clone(),
            )?,
        ),
        "antigravity" => Arc::new(
            nekos::inference::backends::antigravity::AntigravityTransport::new(
                std::env::var("NEKOS_ANTIGRAVITY_BIN").unwrap_or_else(|_| "agy".into()),
                args.model.clone(),
                args.effort.clone(),
            )?,
        ),
        "claude-code" => Arc::new(
            nekos::inference::backends::claude_code::ClaudeTransport::new(
                std::env::var("NEKOS_CLAUDE_BIN").unwrap_or_else(|_| "claude".into()),
                args.model.clone(),
                args.effort.clone(),
                128_000,
            )?,
        ),
        _ => {
            return Err(nekos::Error::InvalidPromptConfig(
                "probe backend must be codex, antigravity or claude-code".into(),
            ));
        }
    };
    let probe_store = nekos::storage::Storage::open(args.output_dir.join("probe.sqlite3")).await?;
    let client = nekos::inference::ManagedClient::bind(client, probe_store);
    for index in 1..=args.repeats {
        if args.continuous && index > 1 {
            let last = context.transcript.last().ok_or_else(|| {
                nekos::Error::InvalidPromptConfig(
                    "continuous replay requires committed history".into(),
                )
            })?;
            let parent = last.turn.id.clone();
            let mut turn = last.turn.clone();
            turn.id = uuid::Uuid::now_v7().to_string();
            turn.parent_turn_id = Some(parent);
            turn.turn_sequence += 1;
            turn.request_id = format!("probe-committed-{index}");
            turn.user_input = "（继续旁观，没有插话。）".into();
            let narrative = if index % 2 == 0 {
                "[巧克力靠着香草坐下，伸手把靠垫放到身旁。]\n巧克力：这里坐着好舒服。\n香草：嗯。香草也坐这里。"
            } else {
                "[红豆拿起桌上的鱼饼，椰子也从盘里拿了一块。]\n红豆：咱先吃这块。\n椰子：那我拿旁边的。"
            };
            context.session.last_turn_id = Some(turn.id.clone());
            context.transcript.push(TranscriptTurn {
                turn,
                narrative: narrative.into(),
            });
            planner = build_planner(context.clone())?;
            task = planner
                .recognition_tasks(&prompt.instructions)?
                .into_iter()
                .find(|r| r.task == args.component.task())
                .unwrap();
        }
        let attempt = format!("probe-attempt-{index}");
        task.bind(&context, &attempt, &format!("probe-request-{index}"))?;
        std::fs::write(
            args.output_dir.join(format!("request-{index}.json")),
            serde_json::to_string_pretty(
                &serde_json::json!({"name":task.request.name,"instructions":task.request.instructions,"developer_instructions":task.request.developer_instructions,"input":serde_json::from_str::<serde_json::Value>(&task.request.input.text())?,"schema":task.request.schema,"logical_context_fingerprint":task.request.logical_context.as_ref().unwrap().fingerprint()}),
            )?,
        )?;
        let started = Instant::now();
        let result = match client.complete(&task.request).await {
            Ok(result) => result,
            Err(error) => {
                std::fs::write(
                    args.output_dir.join(format!("run-{index}.error.json")),
                    serde_json::to_string_pretty(
                        &serde_json::json!({"run":index,"backend":args.backend,"model":args.model,"effort":args.effort,"wall_ms":started.elapsed().as_millis() as u64,"error":error.to_string()}),
                    )?,
                )?;
                return Err(error);
            }
        };
        let wall_ms = started.elapsed().as_millis() as u64;
        let schema = task
            .request
            .decode::<serde_json::Value>(result.clone())
            .map(|_| ());
        let semantic = if schema.is_ok() {
            RecognitionResult::decode(task.task, result.value.clone())
                .and_then(|value| planner.validate_recognition(&value, &fixture.background))
        } else {
            Err(nekos::Error::InvalidModelOutput("schema failed".into()))
        };
        let artifact = serde_json::json!({"run":index,"model":args.model,"effort":args.effort,"wall_ms":wall_ms,
            "duration_ms":result.metrics.duration_ms,"usage":result.usage,"input_bytes":task.request.input.text().len(),"continuous":args.continuous,"logical_context_fingerprint":task.request.logical_context.as_ref().unwrap().fingerprint(),
            "schema_passed":schema.is_ok(),"semantic_passed":semantic.is_ok(),
            "schema_error":schema.err().map(|e|e.to_string()),"semantic_error":semantic.err().map(|e|e.to_string()),"value":result.value});
        std::fs::write(
            args.output_dir.join(format!("run-{index}.json")),
            serde_json::to_string_pretty(&artifact)?,
        )?;
        if let Some(runtime) = client.runtime() {
            runtime
                .finish_attempt(
                    &attempt,
                    Some(
                        context
                            .session
                            .last_turn_id
                            .as_deref()
                            .unwrap_or("probe-initial"),
                    ),
                )
                .await?;
        }
        println!(
            "run={index} wall_ms={wall_ms} schema={} semantic={} usage={}",
            artifact["schema_passed"], artifact["semantic_passed"], artifact["usage"]
        );
    }
    Ok(())
}
