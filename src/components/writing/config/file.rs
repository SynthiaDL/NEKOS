//! Initial draft and revision prompt sources and writing policies.
use super::{CheckedWritingConfig, RevisionPrompts, WritingConfig, WritingStagePrompts};
use crate::{
    components::{context::HistoryPolicy, prompt::instructions},
    config::{
        Error, Result,
        files::{self, read},
    },
};

use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const WRITING_CONFIG_VERSION: u32 = 5;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WritingConfigFile {
    version: u32,
    draft: RawDraftWritingConfig,
    revision: RawRevisionWritingConfig,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDraftWritingConfig {
    history: HistoryPolicy,
    instructions_files: Vec<PathBuf>,
    thinking_enabled: bool,
    retain_attempt_thought_signatures: bool,
    turn_reminder_file: String,
    world_boundary_file: PathBuf,
    draft_task_file: PathBuf,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRevisionWritingConfig {
    history: HistoryPolicy,
    instructions_files: Vec<PathBuf>,
    thinking_enabled: bool,
    retain_attempt_thought_signatures: bool,
    turn_reminder_file: String,
    world_boundary_file: PathBuf,
    revision_prompts_file: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRevisionPrompts {
    section_intro: String,
    continuation_intro: String,
    rules: String,
}

fn resolve_turn_reminder(
    base: &Path,
    stage: &str,
    turn_reminder_file: &str,
) -> Result<Option<String>> {
    if turn_reminder_file == "none" {
        Ok(None)
    } else if turn_reminder_file.trim().is_empty() {
        Err(
            Error::InvalidConfiguration("turn_reminder_file must be a path or \"none\"".into())
                .at_field(format!("{stage}.turn_reminder_file")),
        )
    } else {
        Ok(Some(read(base, Path::new(turn_reminder_file))?))
    }
}

impl RawDraftWritingConfig {
    fn resolve(&self, base: &Path) -> Result<WritingConfig> {
        let turn_reminder = resolve_turn_reminder(base, "draft", &self.turn_reminder_file)?;
        let world_boundary = read(base, &self.world_boundary_file)?.trim().to_owned();
        let draft_task = read(base, &self.draft_task_file)?.trim().to_owned();
        Ok(WritingConfig::new(super::WritingConfigData {
            instructions: instructions(base, &self.instructions_files)?,
            history: self.history,
            thinking_enabled: self.thinking_enabled,
            retain_attempt_thought_signatures: self.retain_attempt_thought_signatures,
            turn_reminder,
            world_boundary,
            stage_prompts: WritingStagePrompts::Draft { task: draft_task },
        }))
    }
}

impl RawRevisionWritingConfig {
    fn resolve(&self, base: &Path) -> Result<WritingConfig> {
        let turn_reminder = resolve_turn_reminder(base, "revision", &self.turn_reminder_file)?;
        let world_boundary = read(base, &self.world_boundary_file)?.trim().to_owned();
        let revision_prompts_path = base.join(&self.revision_prompts_file);
        let raw_revision: RawRevisionPrompts =
            serde_json::from_str(&files::read_path(&revision_prompts_path)?)
                .map_err(|error| Error::Json(error).at_file(&revision_prompts_path))?;
        Ok(WritingConfig::new(super::WritingConfigData {
            instructions: instructions(base, &self.instructions_files)?,
            history: self.history,
            thinking_enabled: self.thinking_enabled,
            retain_attempt_thought_signatures: self.retain_attempt_thought_signatures,
            turn_reminder,
            world_boundary,
            stage_prompts: WritingStagePrompts::Revision(RevisionPrompts {
                section_intro: raw_revision.section_intro,
                continuation_intro: raw_revision.continuation_intro,
                rules: raw_revision.rules,
            }),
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
        self.draft.resolve(base)?.check()
    }
    pub fn revision(&self, base: &Path) -> Result<CheckedWritingConfig> {
        self.revision.resolve(base)?.check()
    }
}
