//! Decode terminal input once, without runtime or presentation dependencies.
use clap::{Parser, Subcommand, error::ErrorKind};
use std::path::PathBuf;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Command {
    Quit,
    New(Option<String>),
    SceneLoad(PathBuf),
    SceneList,
    SessionList,
    SessionLoad(String),
    Export(PathBuf),
    PlayerShow,
    PlayerSet(String),
    Fork(String),
    DebugState,
    DebugPlanning,
    DebugDrama(Option<String>),
    DebugContext,
    DebugHistory,
    DebugAttempts,
    DebugAttempt(Option<String>),
    Turn(String),
}

// This wire shape owns the CLI grammar; Command owns execution semantics.
#[derive(Parser)]
#[command(name = ":", no_binary_name = true, color = clap::ColorChoice::Never)]
struct CommandLine {
    #[command(subcommand)]
    command: InputCommand,
}

#[derive(Subcommand)]
enum InputCommand {
    /// Exit the REPL
    Quit,
    /// Advance without new player input
    Continue,
    /// Create a session, optionally from a scene
    New { scene: Option<String> },
    /// Load or list scenes
    #[command(subcommand)]
    Scene(SceneCommand),
    /// List sessions or select a session
    Load { session: Option<String> },
    /// Export the current session
    Export { path: PathBuf },
    /// Show or set the player character
    Player { character: Option<String> },
    /// Fork before the specified turn
    Fork { turn: String },
    /// Inspect committed state and diagnostics
    #[command(subcommand)]
    Debug(DebugCommand),
}

#[derive(Subcommand)]
enum SceneCommand {
    /// Import a scene file
    Load { path: PathBuf },
    /// List available scenes
    List,
}

#[derive(Subcommand)]
enum DebugCommand {
    State,
    Planning,
    Drama {
        #[arg(value_name = "draw|history|json|id")]
        view: Option<String>,
    },
    Context,
    History,
    Attempts,
    Attempt {
        #[arg(value_name = "latest|id")]
        selector: Option<String>,
    },
}

impl Command {
    pub(super) fn parse(input: &str) -> Result<Self, clap::Error> {
        let Some(command) = input.strip_prefix(':') else {
            return Ok(Self::Turn(input.to_owned()));
        };
        let arguments = shlex::split(command).ok_or_else(|| {
            clap::Error::raw(
                ErrorKind::InvalidValue,
                "invalid quoting or trailing escape",
            )
        })?;
        let parsed = CommandLine::try_parse_from(arguments)?;
        Ok(match parsed.command {
            InputCommand::Quit => Self::Quit,
            InputCommand::Continue => Self::Turn(String::new()),
            InputCommand::New { scene } => Self::New(scene),
            InputCommand::Scene(SceneCommand::Load { path }) => Self::SceneLoad(path),
            InputCommand::Scene(SceneCommand::List) => Self::SceneList,
            InputCommand::Load { session: Some(id) } => Self::SessionLoad(id),
            InputCommand::Load { session: None } => Self::SessionList,
            InputCommand::Export { path } => Self::Export(path),
            InputCommand::Player {
                character: Some(name),
            } => Self::PlayerSet(name),
            InputCommand::Player { character: None } => Self::PlayerShow,
            InputCommand::Fork { turn } => Self::Fork(turn),
            InputCommand::Debug(debug) => match debug {
                DebugCommand::State => Self::DebugState,
                DebugCommand::Planning => Self::DebugPlanning,
                DebugCommand::Drama { view } => Self::DebugDrama(view),
                DebugCommand::Context => Self::DebugContext,
                DebugCommand::History => Self::DebugHistory,
                DebugCommand::Attempts => Self::DebugAttempts,
                DebugCommand::Attempt { selector } => Self::DebugAttempt(selector),
            },
        })
    }
}
