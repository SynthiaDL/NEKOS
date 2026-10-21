//! Initial draft and revision prompt sources and writing policies.
use super::WritingConfig;
use crate::{
    components::prompt::instructions,
    config::{
        Error, Result,
        files::{self, read},
    },
};
use serde::Deserialize;
use std::path::{Path, PathBuf};
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WritingConfigFile {
    version: u32,
    writer: RawWriter,
    revision: RawRevision,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWriter {
    instructions_files: Vec<PathBuf>,
    #[serde(rename = "options_enabled")]
    suggested_options_enabled: bool,
    thinking_enabled: bool,
    revision_thought_signatures: bool,
    turn_reminder_file: String,
    expression_styles: RawExpression,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawExpression {
    enabled: bool,
    shared_catalog_file: PathBuf,
    character_catalog_files: Vec<PathBuf>,
}
fn writer(base: &Path, r: RawWriter) -> Result<WritingConfig> {
    Ok(WritingConfig {
        instructions: instructions(base, &r.instructions_files)?,
        suggested_options_enabled: r.suggested_options_enabled,
        thinking_enabled: r.thinking_enabled,
        revision_thought_signatures: r.revision_thought_signatures,
        turn_reminder: if r.turn_reminder_file == "none" {
            None
        } else {
            Some(read(base, Path::new(&r.turn_reminder_file))?)
        },
        expression_styles: if r.expression_styles.enabled {
            Some(
                crate::components::writing::config::expression::load_expression(
                    &base.join(r.expression_styles.shared_catalog_file),
                    &r.expression_styles
                        .character_catalog_files
                        .into_iter()
                        .map(|p| base.join(p))
                        .collect::<Vec<_>>(),
                )?,
            )
        } else {
            None
        },
    })
}
impl WritingConfigFile {
    pub fn parse(source: &str) -> Result<Self> {
        let file: Self = files::parse(source)?;
        if file.version != 1 {
            return Err(Error::InvalidConfiguration(format!(
                "unsupported writing config version {}; only v1 is supported",
                file.version
            )));
        }
        Ok(file)
    }
    pub fn load(path: &Path) -> Result<Self> {
        let source = read(Path::new("."), path).map_err(|error| error.at_file(path))?;
        Self::parse(&source).map_err(|error| error.at_file(path))
    }
    pub fn writer(&self, base: &Path) -> Result<WritingConfig> {
        let config = writer(base, self.writer.clone())?;
        config.validate()?;
        Ok(config)
    }
    pub fn revision(&self, base: &Path) -> Result<WritingConfig> {
        let config = revision(base, &self.revision)?;
        config.validate()?;
        Ok(config)
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRevision {
    instructions_files: Vec<PathBuf>,
    #[serde(rename = "options_enabled")]
    suggested_options_enabled: bool,
    thinking_enabled: bool,
    revision_thought_signatures: bool,
    turn_reminder_file: String,
}
fn revision(base: &Path, r: &RawRevision) -> Result<WritingConfig> {
    Ok(WritingConfig {
        instructions: instructions(base, &r.instructions_files)?,
        suggested_options_enabled: r.suggested_options_enabled,
        thinking_enabled: r.thinking_enabled,
        revision_thought_signatures: r.revision_thought_signatures,
        turn_reminder: if r.turn_reminder_file == "none" {
            None
        } else {
            Some(read(base, Path::new(&r.turn_reminder_file))?)
        },
        expression_styles: None,
    })
}
