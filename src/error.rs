use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid stored document: {0}")]
    InvalidStoredDocument(String),
    #[error("invalid LLM call options: {0}")]
    InvalidCallOptions(String),
    #[error("{backend} does not support LLM call option {option}")]
    UnsupportedCallOption { backend: String, option: String },
    #[error(
        "session has no compatible v16 world state; create a new session with :new (old data is preserved)"
    )]
    IncompatibleWorldState,
    #[error("database error: {0}")]
    Database(#[from] tokio_rusqlite::Error),
    #[error("SQLite error: {0}")]
    Sqlite(#[from] tokio_rusqlite::rusqlite::Error),
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("TOML error: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Antigravity conversation unavailable: {0}")]
    AntigravityConversationMissing(String),
    #[error("Antigravity CLI error: {0}")]
    Antigravity(String),
    #[error("Claude Code conversation unavailable: {0}")]
    ClaudeConversationMissing(String),
    #[error("Claude Code CLI error: {0}")]
    ClaudeCode(String),
    #[error("Codex app-server error: {0}")]
    AppServer(String),
    #[error("request timed out: {0}")]
    RequestTimeout(String),
    #[error("terminal input error: {0}")]
    Readline(#[from] rustyline::error::ReadlineError),
    #[error("model refused the request: {0}")]
    Refusal(String),
    #[error("model response was incomplete: {0}")]
    Incomplete(String),
    #[error("model output token limit reached: {0}")]
    OutputLimit(String),
    #[error("invalid model output: {0}")]
    InvalidModelOutput(String),
    #[error("API request failed ({status}): {message}")]
    Api {
        status: u16,
        message: String,
        retry_after: Option<Duration>,
    },
    #[error("session not found: {0}")]
    SessionNotFound(String),
    #[error("turn not found in the current world: {0}")]
    TurnNotFound(String),
    #[error("session advanced while the turn was being generated; retry from the latest turn")]
    ConcurrentTurnConflict,
    #[error("no session is selected; use :new or :load <session>")]
    NoCurrentSession,
    #[error(
        "no player character is configured; use :player <character> or create a session with --player-character"
    )]
    MissingPlayerCharacter,
    #[error("player character must not be empty")]
    InvalidPlayerCharacter,
    #[error("invalid command: {0}")]
    InvalidCommand(String),
    #[error("invalid prompt configuration: {0}")]
    InvalidPromptConfig(String),
    #[error("incompatible database schema: {0}")]
    IncompatibleDatabaseSchema(String),
    #[error("invalid in-world time: {0}")]
    InvalidWorldTime(String),
    #[error("invalid scene: {0}")]
    InvalidScene(String),
    #[error("scene not found: {0}")]
    SceneNotFound(String),
}

impl Error {
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Http(error) => error.is_timeout() || error.is_connect() || error.is_request(),
            Self::Api { status, .. } => {
                *status == 408 || *status == 409 || *status == 429 || *status >= 500
            }
            Self::InvalidModelOutput(_) | Self::Incomplete(_) => true,
            _ => false,
        }
    }

    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Api { retry_after, .. } => *retry_after,
            _ => None,
        }
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
