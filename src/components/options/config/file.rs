//! File boundary and strict TOML decoding for `options.toml`.
use super::{CheckedOptionsConfig, OptionsConfig};
use crate::{
    components::{context::HistorySelection, prompt::instructions},
    config::{Error, Result, files},
};

use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionsConfigFile {
    version: u32,
    enabled: bool,
    option_count: usize,
    history_window: HistorySelection,
    recent_events: usize,
    thinking_enabled: bool,
    protocol_repair_attempts: usize,
    instructions_files: Vec<PathBuf>,
}

impl OptionsConfigFile {
    pub fn parse(source: &str) -> Result<Self> {
        let file: Self = files::parse(source)?;
        if file.version != 1 {
            return Err(Error::InvalidConfiguration(format!(
                "unsupported options config version {}; only v1 is supported",
                file.version
            )));
        }
        Ok(file)
    }

    pub fn load(path: &Path) -> Result<Self> {
        let source = files::read_path(path).map_err(|error| error.at_file(path))?;
        Self::parse(&source).map_err(|error| error.at_file(path))
    }

    pub fn resolve(self, base: &Path) -> Result<CheckedOptionsConfig> {
        let instructions = instructions(base, &self.instructions_files)?;
        OptionsConfig::new(super::OptionsConfigData {
            enabled: self.enabled,
            option_count: self.option_count,
            history_window: self.history_window,
            recent_events: self.recent_events,
            thinking_enabled: self.thinking_enabled,
            protocol_repair_attempts: self.protocol_repair_attempts,
            instructions,
        })
        .check()
    }

    pub fn load_checked(path: &Path) -> Result<CheckedOptionsConfig> {
        let file = Self::load(path)?;
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        file.resolve(base).map_err(|error| error.at_file(path))
    }
}
