//! Initial draft and revision prompt sources and writing policies.
use super::{CheckedWritingConfig, WritingConfig};
use crate::{
    components::{context::HistoryPolicy, prompt::instructions},
    config::{
        Error, Result,
        files::{self, read},
    },
};

use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const WRITING_CONFIG_VERSION: u32 = 4;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WritingConfigFile {
    version: u32,
    draft: RawStageWritingConfig,
    revision: RawStageWritingConfig,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStageWritingConfig {
    history: HistoryPolicy,
    instructions_files: Vec<PathBuf>,
    thinking_enabled: bool,
    retain_attempt_thought_signatures: bool,
    turn_reminder_file: String,
}

impl RawStageWritingConfig {
    fn resolve(&self, base: &Path, stage: &str) -> Result<WritingConfig> {
        let turn_reminder = if self.turn_reminder_file == "none" {
            None
        } else if self.turn_reminder_file.trim().is_empty() {
            return Err(Error::InvalidConfiguration(
                "turn_reminder_file must be a path or \"none\"".into(),
            )
            .at_field(format!("{stage}.turn_reminder_file")));
        } else {
            Some(read(base, Path::new(&self.turn_reminder_file))?)
        };
        Ok(WritingConfig::new(super::WritingConfigData {
            instructions: instructions(base, &self.instructions_files)?,
            history: self.history,
            thinking_enabled: self.thinking_enabled,
            retain_attempt_thought_signatures: self.retain_attempt_thought_signatures,
            turn_reminder,
        }))
    }
}

impl WritingConfigFile {
    pub fn parse(source: &str) -> Result<Self> {
        let file: Self = files::parse(source)?;
        if file.version != WRITING_CONFIG_VERSION {
            return Err(Error::InvalidConfiguration(format!(
                "unsupported writing config version {}; only v{WRITING_CONFIG_VERSION} is supported",
                file.version
            )));
        }
        Ok(file)
    }
    pub fn load(path: &Path) -> Result<Self> {
        let source = files::read_path(path).map_err(|error| error.at_file(path))?;
        Self::parse(&source).map_err(|error| error.at_file(path))
    }
    pub fn draft(&self, base: &Path) -> Result<CheckedWritingConfig> {
        self.draft.resolve(base, "draft")?.check()
    }
    pub fn revision(&self, base: &Path) -> Result<CheckedWritingConfig> {
        self.revision.resolve(base, "revision")?.check()
    }
}
