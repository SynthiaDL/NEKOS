//! Structured command outcomes, shared by execution and presentation.
use nekos::{
    contracts::persistence::{GenerationAttempt, GenerationStage, Scene, Session},
    domain::{
        drama::DramaState,
        scene::SceneFile,
        turns::{CommittedContext, CompletedTurn, TranscriptTurn},
        world::WorldState,
    },
};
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
