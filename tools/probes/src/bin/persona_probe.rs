//! Export/review a production persona request against a small storage-free replay fixture.
use clap::Parser;
use nekos::Result;
use nekos::components::context::StoryContext;
use nekos::components::context::TranscriptTurn;
use nekos::components::error::Error as ComponentError;
use nekos::components::planning::PlanningTask;
use nekos::components::planning::RecognitionResult;
use nekos::components::planning::WorldPlanningSession;
use nekos::components::planning::config::CheckedPlanningConfig;
use nekos::components::planning::state::PlanningState;
use nekos::config::Error as ConfigError;
use nekos_contracts::persistence::ArchivedTurn;
use nekos_contracts::persistence::Session;
use serde::Deserialize;
use std::path::{Path, PathBuf};
#[derive(Parser)]
struct Args {
    #[arg(long)]
    fixture: PathBuf,
    #[arg(long)]
    writer_model: String,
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
    let planner =
        nekos::components::planning::config::file::PlanningConfigFile::load(&args.config)?
            .resolve_checked(args.config.parent().unwrap_or_else(|| Path::new(".")))
            .map_err(|error| {
                nekos::Error::new(error)
                    .context(format!("planning configuration {}", args.config.display()))
            })?
            .ok_or_else(|| {
                ConfigError::InvalidConfiguration("planner configuration required".into())
            })?;
    if planner.drama().is_none() {
        return Err(
            ConfigError::InvalidConfiguration("drama configuration required".into()).into(),
        );
    }
    let (p, bg) = prepare(fixture, &planner, &args.writer_model)?;
    let request = p
        .recognition_tasks()?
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
        let mut result: Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
        let value = result["value"].take();
        let checked = request.check_output(value)?;
        let semantic = checked
            .decode_with(|value| RecognitionResult::decode(PlanningTask::Persona, value))
            .and_then(|result| {
                p.check_recognition(
                    nekos::components::planning::Recognition::new(result),
                    &p.check_background(nekos::components::planning::Background::new(bg))?,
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

fn prepare<'a>(
    fixture: Fixture,
    planner: &'a CheckedPlanningConfig,
    writer_model: &str,
) -> Result<(
    WorldPlanningSession<'a>,
    nekos::components::planning::background::BackgroundUpdate,
)> {
    let chars = &planner.characters;
    let time = "2026-01-01T15:00:00Z";
    let mut state = PlanningState::default();
    state.background.foreground = fixture.foreground;
    for a in chars {
        if !state.background.foreground.contains(a) {
            state.background.actors.insert(
                a.clone(),
                nekos::components::planning::background::OffscreenActorState::new(
                    "其他房间",
                    "休息",
                    time,
                ),
            );
        }
    }
    let bg = nekos::components::planning::background::BackgroundUpdate {
        target_time: time.into(),
        foreground: state.background.foreground.clone(),
        updates: vec![],
        visible: vec![],
        offscreen_exits: vec![],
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
        nekos::components::planning::state::StoredPlanningState::new(state).check()?,
        planner,
        StoryContext {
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
        },
        "（继续旁观，没有插话。）".into(),
        "probe".into(),
        writer_model,
    )?;
    Ok((p, bg))
}
