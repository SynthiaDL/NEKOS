//! Typed failures owned by this boundary.

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid stored document: {0}")]
    InvalidStoredDocument(String),
    #[error("stored component validation failed: {0}")]
    Component(#[from] crate::components::error::Error),
    #[error("repository storage operation failed: {0}")]
    Storage(#[from] crate::storage::Error),
    #[error("stored document codec failed: {0}")]
    Document(#[from] crate::contracts::persistence::DocumentError),
    #[error("repository JSON codec failed: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
