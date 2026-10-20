//! Export/review a production persona request against a small storage-free replay fixture.
use clap::Parser;
use nekos::{
    Result,
    components::planning::{BackgroundPlanner, PlanningTask, RecognitionResult},
    contracts::persistence::{ArchivedTurn, Session},
    domain::{
        turns::{ContextDraft, TranscriptTurn},
        world::WorldState,
    },
    prompt_config::PromptConfig,
};
use serde::Deserialize;
use std::path::PathBuf;
#[derive(Parser)]
struct Args {
    #[arg(long)]
    fixture: PathBuf,
    #[arg(long)]
    output_dir: PathBuf,
    #[arg(long)]
    disable: bool,
    /// Validate a structured_probe result without further model calls.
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
    let cfg = PromptConfig::load(std::path::Path::new("prompts.toml"))?;
    let mut drama = cfg.drama_designer.unwrap();
    drama.characterizations.enabled = !args.disable;
    let chars = cfg.planner.as_ref().unwrap().characters.clone();
    let time = "2026-01-01T15:00:00Z";
    let mut state = WorldState::default();
    state.background.foreground = fixture.foreground;
    for a in &chars {
        if !state.background.foreground.contains(a) {
            state.background.actors.insert(
                a.clone(),
                nekos::domain::background::BackgroundAction {
                    actor: a.clone(),
                    location: "其他房间".into(),
                    action: "休息".into(),
                },
            );
        }
    }
    let bg = nekos::domain::background::BackgroundUpdate {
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
    let p = BackgroundPlanner::new(
        state,
        (drama).into_validated(&(chars)).unwrap(),
        ContextDraft {
            session: Session {
                id: "probe".into(),
                player_character: "嘉祥".into(),
                scene_id: None,
                parent_session_id: None,
                parent_session_last_turn_id: None,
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
    let request = p
        .recognition_tasks(&cfg.planner.unwrap().instructions)?
        .into_iter()
        .find(|r| r.task == PlanningTask::Persona)
        .unwrap()
        .request;
    std::fs::create_dir_all(&args.output_dir)?;
    std::fs::write(
        args.output_dir.join("instructions.txt"),
        &request.instructions,
    )?;
    std::fs::write(args.output_dir.join("input.json"), request.input.text())?;
    std::fs::write(
        args.output_dir.join("schema.json"),
        serde_json::to_string_pretty(&request.schema)?,
    )?;
    if let Some(path) = args.result {
        let result: Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
        let value = &result["value"];
        jsonschema::validate(&request.schema, value)
            .map_err(|e| nekos::Error::InvalidModelOutput(e.to_string()))?;
        let semantic = RecognitionResult::decode(PlanningTask::Persona, value.clone())
            .and_then(|result| p.validate_recognition(&result, &bg));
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
