//! Structured command outcomes, shared by execution and presentation.
use nekos::components::context::CommittedContext;
use nekos::components::context::TranscriptTurn;
use nekos::components::planning::drama::DramaState;
use nekos::components::planning::world::WorldState;
use nekos::components::scenes::SceneFile;
use nekos::components::turns::CompletedTurn;
use nekos::contracts::persistence::GenerationAttempt;
use nekos::contracts::persistence::GenerationStage;
use nekos::contracts::persistence::Scene;
use nekos::contracts::persistence::Session;
use std::path::PathBuf;

pub(super) struct Execution {
    pub events: Vec<Event>,
    pub quit: bool,
    pub failure: Option<Failure>,
}

pub(super) enum Failure {
    Command(anyhow::Error),
    Turn(anyhow::Error),
}

pub(super) enum Event {
    SessionCreated {
        session: Session,
        scene: Option<String>,
        time: String,
    },
    SceneImported {
        id: String,
        path: PathBuf,
    },
    SceneMissing(String),
    SceneWarning(super::files::SceneWarning),
    PlayerRequired,
    SceneLoaded(Scene),
    Scenes {
        imported: Vec<Scene>,
        files: Vec<(PathBuf, SceneFile)>,
    },
    Sessions(Vec<(Session, String)>),
    SessionLoaded(String),
    Exported {
        path: PathBuf,
        turns: usize,
    },
    Player(String),
    PlayerSet(String),
    Forked {
        session: Session,
        turn: String,
    },
    State(Box<CommittedContext>),
    World(Box<WorldState>),
    Drama {
        state: Option<Box<DramaState>>,
        turn: usize,
        view: Option<String>,
    },
    Context {
        canon: String,
        scene: String,
    },
    History(Vec<TranscriptTurn>),
    Attempts {
        total: usize,
        rows: Vec<(GenerationAttempt, Vec<GenerationStage>)>,
    },
    AttemptMissing(String),
    AttemptAmbiguous(String),
    Attempt {
        attempt: GenerationAttempt,
        stages: Vec<GenerationStage>,
    },
    Canon(String),
    CanonLoaded(PathBuf),
    CanonSet,
    Turn(CompletedTurn),
}
