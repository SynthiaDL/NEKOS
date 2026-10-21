//! Business-neutral file reading and TOML decoding.
use super::{Error, Result};
use serde::de::DeserializeOwned;
use std::path::Path;
pub fn read(base: &Path, path: &Path) -> Result<String> {
    let path = base.join(path);
    std::fs::read_to_string(&path).map_err(|source| Error::ReadFile { path, source })
}
pub fn parse<T: DeserializeOwned>(source: &str) -> Result<T> {
    Ok(toml::from_str(source)?)
}
