//! Common business-validation failures shared by components and their loading adapters.

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("TOML error: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("invalid configuration: {0}")]
    InvalidConfiguration(String),
    #[error(
        "session has no compatible v16 planning state; create a new session with :new (old data is preserved)"
    )]
    IncompatiblePlanningState,
    #[error("invalid model output: {0}")]
    InvalidModelOutput(String),
    #[error("invalid scene: {0}")]
    InvalidScene(String),
    #[error("invalid in-world time: {0}")]
    InvalidWorldTime(String),
    #[error(
        "no player character is configured; use :player <character> or create a session with --player-character"
    )]
    MissingPlayerCharacter,
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
