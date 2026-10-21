//! Export/review a production persona request against a small storage-free replay fixture.
use clap::Parser;
use nekos::Result;
use nekos::components::context::CommittedContext;
use nekos::components::context::TranscriptTurn;
use nekos::components::error::Error as ComponentError;
use nekos::components::planning::PlanningTask;
use nekos::components::planning::RecognitionResult;
use nekos::components::planning::WorldPlanningSession;
use nekos::components::planning::config::PlanningConfig;
use nekos::components::planning::world::WorldState;
use nekos::config::Error as ConfigError;
use nekos::contracts::persistence::ArchivedTurn;
use nekos::contracts::persistence::Session;
use serde::Deserialize;
use std::path::PathBuf;
#[derive(Parser)]
struct Args {
    #[arg(long)]
    fixture: PathBuf,
    #[arg(long)]
    output_dir: PathBuf,
    #[arg(long)]
    config: PathBuf,
    /// Validate a `structured_probe` result without further model calls.
    #[arg(long)]
    result: Option<PathBuf>,
}
#[derive(Deserialize)]
struct Fixture {
    scene: String,
    foreground: Vec<String>,
    turns: Vec<Turn>,
}
#[derive(Deserialize)]
struct Turn {
    user: String,
    narrative: String,
}
fn main() -> Result<()> {
    let args = Args::parse();
    let fixture: Fixture = serde_json::from_str(&std::fs::read_to_string(args.fixture)?)?;
    let planner = nekos::components::planning::config::file::load_planning_config(&args.config)?
        .ok_or_else(|| {
            ConfigError::InvalidConfiguration("planner configuration required".into())
        })?;
    let drama = nekos::components::planning::config::file::load_drama_config(&args.config)?
        .ok_or_else(|| ConfigError::InvalidConfiguration("drama configuration required".into()))?;
    let (p, bg, instructions) = prepare(fixture, planner, drama)?;
    let request = p
        .recognition_tasks(&instructions)?
        .into_iter()
        .find(|r| r.task == PlanningTask::Persona)
        .ok_or_else(|| ComponentError::InvalidModelOutput("persona task is unavailable".into()))?
        .request;
    std::fs::create_dir_all(&args.output_dir)?;
    std::fs::write(
        args.output_dir.join("instructions.txt"),
        &request.instructions,
    )?;
    std::fs::write(
        args.output_dir.join("input.json"),
        request.input.text().as_bytes(),
    )?;
    std::fs::write(
        args.output_dir.join("schema.json"),
        serde_json::to_string_pretty(&request.schema)?,
    )?;
    if let Some(path) = args.result {
        let result: Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
        let value = &result["value"];
        let checked = request.check_output(value.clone())?;
        let semantic = checked
            .decode_with(|value| RecognitionResult::decode(PlanningTask::Persona, value))
            .and_then(|result| {
                p.check_recognition(
                    nekos::components::planning::Recognition::new(result),
                    &p.check_background(nekos::components::planning::Background::new(bg.clone()))?,
                )
            });
        std::fs::write(
            args.output_dir.join("validation.json"),
            serde_json::to_string_pretty(
                &serde_json::json!({"schema":true,"semantic":semantic.is_ok(),"error":semantic.as_ref().err().map(ToString::to_string)}),
            )?,
        )?;
        semantic?;
    }
    Ok(())
}
use serde_json::Value;

fn prepare(
    fixture: Fixture,
    planner: PlanningConfig,
    drama: nekos::components::planning::drama::DramaConfig<
        nekos::components::planning::drama::ConfigChecked,
    >,
) -> Result<(
    WorldPlanningSession,
    nekos::components::planning::background::BackgroundUpdate,
    nekos::components::planning::config::PlanningInstructions,
)> {
    let chars = &planner.characters;
    let time = "2026-01-01T15:00:00Z";
    let mut state = WorldState::default();
    state.background.foreground = fixture.foreground;
    for a in chars {
        if !state.background.foreground.contains(a) {
            state.background.actors.insert(
                a.clone(),
                nekos::components::planning::background::BackgroundAction {
                    actor: a.clone(),
                    location: "其他房间".into(),
                    action: "休息".into(),
                },
            );
        }
    }
    let bg = nekos::components::planning::background::BackgroundUpdate {
        target_time: time.into(),
        foreground: state.background.foreground.clone(),
        updates: vec![],
        visible: vec![],
    };
    let transcript = fixture
        .turns
        .into_iter()
        .enumerate()
        .map(|(i, t)| TranscriptTurn {
            turn: ArchivedTurn {
                id: format!("turn-{i}"),
                session_id: "probe".into(),
                parent_turn_id: None,
                request_id: format!("request-{i}"),
                turn_sequence: i as u64 + 1,
                user_input: t.user,
                end_time: time.into(),
            },
            narrative: t.narrative,
        })
        .collect();
    let p = WorldPlanningSession::new(
        state,
        planner.clone(),
        Some(drama),
        CommittedContext {
            session: Session {
                id: "probe".into(),
                player_character: "嘉祥".into(),
                scene_id: None,
                fork_origin: None,
                last_turn_id: None,
                context_revision: 0,
            },
            current_time: time.into(),
            scene_context: fixture.scene,
            transcript,
            character_canon: String::new(),
        },
        "（继续旁观，没有插话。）".into(),
        "probe".into(),
    )?;
    Ok((p, bg, planner.instructions))
}
