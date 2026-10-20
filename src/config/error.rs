//! Typed failures owned by this boundary.

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot read {}", path.display())]
    ReadFile {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid configuration: {0}")]
    InvalidConfiguration(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("TOML error: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("domain configuration validation failed: {0}")]
    Domain(#[from] crate::domain::Error),
    #[error("model client configuration failed: {0}")]
    Inference(#[from] crate::inference::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
