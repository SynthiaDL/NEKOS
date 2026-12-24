//! Business-neutral file reading and TOML decoding.
use super::{Error, Result};
use serde::de::DeserializeOwned;
use std::path::Path;
pub fn read_path(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).map_err(|source| Error::ReadFile {
        path: path.to_path_buf(),
        source,
    })
}
pub fn read(base: &Path, path: &Path) -> Result<String> {
    read_path(&base.join(path))
}
pub fn parse<T: DeserializeOwned>(source: &str) -> Result<T> {
    toml::from_str(source).map_err(|mut error: toml::de::Error| {
        // Connection URLs can contain proxy credentials. Retain the typed
        // decode error and field path without retaining the whole source file.
        error.set_input(None);
        Error::Toml(error)
    })
}

/// Each consumer chooses its own list, even when two choices point to the same file.
#[derive(Clone, serde::Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(crate) enum List<T> {
    Inline(Vec<T>),
    File { file: std::path::PathBuf },
}
impl<T: DeserializeOwned + Clone> List<T> {
    pub(crate) fn resolve(&self, base: &Path, enabled: bool) -> Result<Vec<T>> {
        match self {
            Self::Inline(values) => Ok(values.clone()),
            Self::File { file } if file.as_os_str().is_empty() => {
                Err(Error::InvalidConfiguration("empty list file".into()))
            }
            Self::File { .. } if !enabled => Ok(Vec::new()),
            Self::File { file } => serde_json::from_str(&read(base, file)?)
                .map_err(|e| Error::InvalidConfiguration(e.to_string()).at_file(&base.join(file))),
        }
    }
}
