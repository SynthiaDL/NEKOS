//! Typed failures owned by this boundary.
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid LLM call options: {0}")]
    InvalidCallOptions(String),
    #[error("{backend} does not support LLM call option {option}")]
    UnsupportedCallOption { backend: String, option: String },
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("inference file task failed: {0}")]
    FileTask(#[from] tokio::task::JoinError),
    #[error("Antigravity conversation unavailable: {0}")]
    AntigravityConversationMissing(String),
    #[error("Antigravity CLI error: {0}")]
    Antigravity(String),
    #[error("Claude Code conversation unavailable: {0}")]
    ClaudeConversationMissing(String),
    #[error("Claude Code CLI error: {0}")]
    ClaudeCode(String),
    #[error("Codex thread unavailable: {0}")]
    CodexThreadMissing(String),
    #[error("Codex app-server error: {0}")]
    AppServer(String),
    #[error("request timed out: {0}")]
    RequestTimeout(String),
    #[error("model refused the request: {0}")]
    Refusal(String),
    #[error("model response was incomplete: {0}")]
    Incomplete(String),
    #[error("model output token limit reached: {0}")]
    OutputLimit(String),
    #[error("invalid model output: {0}")]
    InvalidModelOutput(String),
    #[error("invalid configuration: {0}")]
    InvalidConfiguration(String),
    #[error("API request failed ({status}): {message}")]
    Api {
        status: u16,
        message: String,
        retry_after: Option<Duration>,
    },
    #[error("inference state persistence failed: {0}")]
    Storage(#[from] nekos_storage::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    pub(crate) fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Api { retry_after, .. } => *retry_after,
            _ => None,
        }
    }
}
