//! File boundary and strict TOML decoding for `options.toml`.
use super::{CheckedOptionsConfig, OptionsConfig};
use crate::{
    components::{context::HistoryPolicy, prompt::instructions},
    config::{Error, Result, files},
};

use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const OPTIONS_CONFIG_VERSION: u32 = 3;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionsConfigFile {
    version: u32,
    enabled: bool,
    option_count: usize,
    history: HistoryPolicy,
    thinking_enabled: bool,
    protocol_repair_attempts: usize,
    instructions_files: Vec<PathBuf>,
}

impl OptionsConfigFile {
    pub fn parse(source: &str) -> Result<Self> {
        let file: Self = files::parse(source)?;
        if file.version != OPTIONS_CONFIG_VERSION {
            return Err(Error::InvalidConfiguration(format!(
                "unsupported options config version {}; only v{OPTIONS_CONFIG_VERSION} is supported",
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
        let instructions = if self.enabled {
            instructions(base, &self.instructions_files)?
        } else {
            String::new()
        };
        OptionsConfig::new(super::OptionsConfigData {
            enabled: self.enabled,
            option_count: self.option_count,
            history: self.history,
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
