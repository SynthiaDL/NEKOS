//! Structured command outcomes, shared by execution and presentation.
use super::command::{DramaAction, PlanningAction};
use nekos::components::context::StoryContext;
use nekos::components::context::TranscriptTurn;
use nekos::components::options::CheckedStoredOptions;
use nekos::components::planning::drama::DramaState;
use nekos::components::planning::state::CheckedPlanningState;
use nekos::components::scenes::SceneFile;
use nekos::components::turns::CompletedTurn;
use nekos::orchestrator::{ContextWarningNotice, DebugConfigInfo};
use nekos_contracts::backend::BackendConversation;
use nekos_contracts::persistence::{
    CheckedGenerationAttempt, ForkOrigin, GenerationStage, Session,
};
use std::collections::BTreeMap;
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

#[derive(Debug, Clone)]
pub(super) struct SessionEcho {
    pub session_id: String,
    pub scene_id: Option<String>,
    pub player_character: String,
    pub turn_count: usize,
    pub world_time: String,
    pub fork_origin: Option<ForkOrigin>,
    pub scene_title: Option<String>,
    pub scene_context: Option<String>,
    pub latest_turn: Option<Box<LatestTurnEcho>>,
    pub options: Option<CheckedStoredOptions>,
}

#[derive(Debug, Clone)]
pub(super) struct LatestTurnEcho {
    pub turn_sequence: u64,
    pub user_input: String,
    pub narrative: String,
    pub end_time: String,
}

#[derive(Debug, Clone)]
pub(super) struct SessionRow {
    pub session: Session,
    pub time: String,
    pub turn_count: usize,
}

pub(super) enum Event {
    SessionCreated {
        session: Session,
        scene: Option<String>,
        time: String,
        echo: Option<SessionEcho>,
    },
    SceneMissing(String),
    SceneWarning(super::files::SceneWarning),
    PlayerRequired,
    Scenes(Vec<(PathBuf, SceneFile)>),
    Sessions(Vec<SessionRow>),
    SessionLoaded {
        id: String,
        echo: Option<SessionEcho>,
    },
    Exported {
        path: PathBuf,
        turns: usize,
    },
    Player(String),
    PlayerSet(String),
    Forked {
        session: Session,
        target_description: String,
        echo: Option<SessionEcho>,
    },
    State(std::sync::Arc<StoryContext>),
    Config(Box<DebugConfigInfo>),
    Lanes {
        boundary: nekos_contracts::persistence::Boundary,
        lanes: Vec<BackendConversation>,
        context_windows: BTreeMap<(String, String), u64>,
    },
    AdvRetry,
    DebugAdv {
        images: Vec<(String, bool, nekos::orchestrator::ImageState)>,
        track: Option<nekos::components::adv::CheckedTrack>,
        json: bool,
    },
    DebugOptions {
        options: Option<CheckedStoredOptions>,
        json: bool,
    },
    Planning {
        state: Box<CheckedPlanningState>,
        action: Option<PlanningAction>,
    },
    Drama {
        state: Option<Box<DramaState>>,
        turn: usize,
        view: Option<DramaAction>,
    },
    Context {
        scene: String,
    },
    History {
        entries: Vec<TranscriptTurn>,
        attempts: Vec<Option<String>>,
    },
    Attempts {
        total: usize,
        rows: Vec<(CheckedGenerationAttempt, Vec<GenerationStage>)>,
    },
    Attempt {
        attempt: CheckedGenerationAttempt,
        stages: Vec<GenerationStage>,
        show_input: bool,
    },
    Options(CheckedStoredOptions),
    OptionChosen {
        index: usize,
        input: String,
    },
    OptionPrefill {
        index: usize,
        input: String,
    },
    TurnCancelled,
    Turn(CompletedTurn),
    ContextWarnings(Vec<ContextWarningNotice>),
}
