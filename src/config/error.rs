//! Typed failures owned by this boundary.

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("configuration file {}", path.display())]
    AtFile {
        path: std::path::PathBuf,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    #[error("configuration field {field}")]
    AtField {
        field: String,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    #[error(transparent)]
    MissingCredential(#[from] super::MissingCredential),
    #[error("invalid log filter: {0}")]
    LoggingFilter(#[source] tracing_subscriber::filter::ParseError),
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
    #[error("component configuration validation failed: {0}")]
    Component(#[from] crate::components::error::Error),
    #[error("model client configuration failed: {0}")]
    Inference(#[from] crate::inference::Error),
}

impl Error {
    pub(crate) fn at_file(self, path: &std::path::Path) -> Self {
        Self::AtFile {
            path: path.into(),
            source: Box::new(self),
        }
    }

    pub(crate) fn at_field(self, field: impl Into<String>) -> Self {
        Self::AtField {
            field: field.into(),
            source: Box::new(self),
        }
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
