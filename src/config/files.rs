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
