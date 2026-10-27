//! Replay a captured planner component without opening or modifying gameplay storage.
use clap::{Parser, ValueEnum};
use nekos::components::context::StoryContext;
use nekos::components::context::TranscriptTurn;
use nekos::components::planning::PlanningTask;
use nekos::components::planning::RecognitionResult;
use nekos::components::planning::WorldPlanningSession;
use nekos::components::planning::state::PlanningState;
use nekos::config::Error as ConfigError;
use nekos::contracts::persistence::ArchivedTurn;
use nekos::contracts::persistence::Session;
use nekos::inference::types::StructuredClient;
use serde::Deserialize;
use std::{path::PathBuf, time::Instant};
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
    #[value(name = "relationships")]
    Relationships,
}
impl Component {
    fn task(self) -> PlanningTask {
        match self {
            Self::Persona => PlanningTask::Persona,
            Self::Interaction => PlanningTask::Interaction,
            Self::Events => PlanningTask::Events,
            Self::Metrics => PlanningTask::Metrics,
            Self::Characterizations => PlanningTask::Characterizations,
            Self::Relationships => PlanningTask::Relationships,
        }
    }
}
#[derive(Parser)]
struct Args {
    #[arg(long)]
    backend: String,
    #[arg(long)]
    fixture: PathBuf,
    #[arg(long)]
    output_dir: PathBuf,
    /// Replay exact frozen instructions/input/schema instead of current prompt text.
    #[arg(long)]
    request_file: Option<PathBuf>,
    #[arg(long)]
    model: String,
    #[arg(long)]
    effort: String,
    #[arg(long)]
    repeats: usize,
    #[arg(long)]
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
    state: PlanningState,
    transcript: Vec<Turn>,
    current_time: String,
    scene_context: String,
    current_input: String,
    #[serde(default)]
    request_input: Option<serde_json::Value>,
    background: nekos::components::planning::background::BackgroundUpdate,
}
#[tokio::main]
#[expect(
    clippy::too_many_lines,
    reason = "keep experiment setup, measurement, and artifact export as one explicit sequence"
)]
async fn main() -> nekos::Result<()> {
    let args = Args::parse();
    let fixture: Fixture = serde_json::from_str(&std::fs::read_to_string(&args.fixture)?)?;
    let runtime = nekos_tools::runtime_configuration()?;
    nekos_tools::init_logging(&runtime)?;
    let prompts = &runtime;
    let prompt = prompts.planner().as_ref().unwrap();
    if args.continuous && args.request_file.is_some() {
        return Err(ConfigError::InvalidConfiguration(
            "continuous replay cannot override a frozen request".into(),
        )
        .into());
    }
    let state = fixture.state;
    let mut context = StoryContext {
        session: fixture.session,
        current_time: fixture.current_time,
        scene_context: fixture.scene_context,
        transcript: fixture
            .transcript
            .into_iter()
            .map(|t| TranscriptTurn {
                turn: t.turn,
                narrative: t.narrative,
            })
            .collect(),
    };
    let build_planner = |context: StoryContext| {
        WorldPlanningSession::new(
            state.clone(),
            prompt,
            context,
            fixture.current_input.clone(),
            "latency-replay".into(),
        )
    };
    let mut planner = build_planner(context.clone())?;
    let component_task = |planner: &WorldPlanningSession| -> nekos::Result<_> {
        let task = if matches!(args.component, Component::Characterizations) {
            planner.characterization_task()?
        } else {
            planner
                .recognition_tasks()?
                .into_iter()
                .find(|r| r.task == args.component.task())
        };
        task.ok_or_else(|| {
            ConfigError::InvalidConfiguration(format!(
                "component {:?} is not applicable at this boundary",
                args.component
            ))
            .into()
        })
    };
    let mut task = component_task(&planner)?;
    // Use the exact captured payload, not a newly reconstructed approximation.
    if let Some(input) = &fixture.request_input {
        task.request.input = serde_json::to_string(input)?.into();
    }
    if let Some(path) = &args.request_file {
        let frozen: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
        task.request.instructions = frozen["instructions"]
            .as_str()
            .ok_or_else(|| {
                ConfigError::InvalidConfiguration("frozen request missing instructions".into())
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
    let client_config = runtime
        .planning()
        .get(&args.component.task())
        .ok_or_else(|| {
            ConfigError::InvalidConfiguration(
                "missing selected recognition function configuration".into(),
            )
        })?;
    let backend = match args.backend.as_str() {
        "codex" => nekos::config::BackendKind::CodexAppServer,
        "antigravity" => nekos::config::BackendKind::Antigravity,
        "claude-code" => nekos::config::BackendKind::ClaudeCode,
        _ => {
            return Err(ConfigError::InvalidConfiguration(
                "probe backend must be codex, antigravity or claude-code".into(),
            )
            .into());
        }
    };
    let client_config =
        nekos_tools::reconfigure_client(client_config, backend, &args.model, &args.effort)?;
    let probe_store = nekos::storage::Storage::open(args.output_dir.join("probe.sqlite3")).await?;
    let client = nekos::config::prepare_client(client_config, runtime.llm_backends())?
        .build_structured(Some(&probe_store))?;
    for index in 1..=args.repeats {
        if args.continuous && index > 1 {
            let last = context.transcript.last().ok_or_else(|| {
                ConfigError::InvalidConfiguration(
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
            task = component_task(&planner)?;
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
        let result = match client.complete(task.request.clone()).await {
            Ok(result) => result,
            Err(error) => {
                std::fs::write(
                    args.output_dir.join(format!("run-{index}.error.json")),
                    serde_json::to_string_pretty(
                        &serde_json::json!({"run":index,"backend":args.backend,"model":args.model,"effort":args.effort,"wall_ms":started.elapsed().as_millis(),"error":error.to_string()}),
                    )?,
                )?;
                return Err(error.into());
            }
        };
        let wall_ms = started.elapsed().as_millis();
        let schema = task.request.check_output(result.value.clone());
        let schema_passed = schema.is_ok();
        let schema_error = schema.as_ref().err().map(ToString::to_string);
        let semantic = schema.map_err(nekos::Error::from).and_then(|checked| {
            if matches!(args.component, Component::Characterizations) {
                let result: nekos::components::planning::CharacterizationsResult =
                    checked.decode()?;
                let config = prompt.drama().ok_or_else(|| {
                    ConfigError::InvalidConfiguration(
                        "characterization probe requires drama".into(),
                    )
                })?;
                let offered = config.characterizations().offered(
                    &planner.state().background.foreground,
                    &planner.context().session.player_character,
                );
                config
                    .characterizations()
                    .validate_verdicts(&offered, &result.characterizations)?;
                Ok(())
            } else {
                let value =
                    checked.decode_with(|value| RecognitionResult::decode(task.task, value))?;
                planner
                    .check_recognition(
                        nekos::components::planning::Recognition::new(value),
                        &planner.check_background(nekos::components::planning::Background::new(
                            fixture.background.clone(),
                        ))?,
                    )
                    .map(|_| ())
            }
        });
        let artifact = serde_json::json!({"run":index,"model":args.model,"effort":args.effort,"wall_ms":wall_ms,
            "duration_ms":result.metrics.duration_ms,"usage":result.usage,"input_bytes":task.request.input.text().len(),"continuous":args.continuous,"logical_context_fingerprint":task.request.logical_context.as_ref().unwrap().fingerprint(),
            "schema_passed":schema_passed,"semantic_passed":semantic.is_ok(),
            "schema_error":schema_error,"semantic_error":semantic.err().map(|e|e.to_string()),"value":result.value});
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
