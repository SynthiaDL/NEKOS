//! Typed failures owned by this boundary.

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no session is selected; use :new or :load <session>")]
    NoCurrentSession,
    #[error("invalid command: {0}")]
    InvalidCommand(String),
}
