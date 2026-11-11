//! Available credentials carry values; missing credentials carry diagnostic context.
use super::{BackendKind, Error, Result};

#[derive(Clone, Debug, thiserror::Error)]
#[error("missing credential for LLM backend {}: environment variable {environment} must be set", backend.wire_id())]
pub struct MissingCredential {
    pub backend: BackendKind,
    pub environment: String,
}

/// Credential values are deliberately excluded from Debug and serialized diagnostics.
#[derive(Clone)]
pub struct ApiCredential {
    value: std::result::Result<String, MissingCredential>,
}

impl ApiCredential {
    pub fn from_environment(backend: BackendKind, name: &str, value: Option<String>) -> Self {
        Self {
            value: value
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| MissingCredential {
                    backend,
                    environment: name.into(),
                }),
        }
    }

    // Used only after binding validation against the same immutable backend settings.
    pub(super) fn validated_value(&self) -> &str {
        self.value.as_deref().expect("validated backend credential")
    }

    pub fn value(&self) -> Result<&str> {
        self.value.as_deref().map_err(|missing| {
            Error::MissingCredential(missing.clone()).at_field(format!(
                "llm_backends.{}.api_key_env",
                missing.backend.backends_table_key()
            ))
        })
    }
}
