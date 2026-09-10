use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::{Error, Result};

#[derive(Debug, Clone)]
pub struct PromptConfig {
    pub writer: WriterPrompt,
    pub corrector: CorrectorPrompt,
}

#[derive(Debug, Clone)]
pub struct WriterPrompt {
    pub instructions: String,
    pub options_enabled: bool,
}

#[derive(Debug, Clone)]
pub struct CorrectorPrompt {
    pub instructions: String,
    pub audits: Vec<AuditPrompt>,
    pub verification: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditPrompt {
    pub name: String,
    pub question: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPromptConfig {
    version: u32,
    shared_instructions_file: PathBuf,
    writer: RawWriterPrompt,
    corrector: RawCorrectorPrompt,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWriterPrompt {
    instructions_file: PathBuf,
    #[serde(default)]
    options_enabled: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCorrectorPrompt {
    instructions_file: PathBuf,
    audits: Vec<AuditPrompt>,
    verification: String,
}

impl PromptConfig {
    pub fn load(path: &Path) -> Result<Self> {
        let source = std::fs::read_to_string(path)?;
        let raw: RawPromptConfig = toml::from_str(&source)?;
        if raw.version != 4 {
            return Err(Error::InvalidPromptConfig(format!(
                "unsupported version {}; expected 4",
                raw.version
            )));
        }
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        let shared = read_prompt(base, &raw.shared_instructions_file)?;
        let writer = WriterPrompt {
            instructions: combine(&shared, &read_prompt(base, &raw.writer.instructions_file)?),
            options_enabled: raw.writer.options_enabled,
        };
        let corrector = CorrectorPrompt {
            instructions: combine(
                &shared,
                &read_prompt(base, &raw.corrector.instructions_file)?,
            ),
            audits: raw.corrector.audits,
            verification: raw.corrector.verification,
        };
        let config = Self { writer, corrector };
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<()> {
        require("writer.instructions", &self.writer.instructions)?;
        require("corrector.instructions", &self.corrector.instructions)?;
        require("corrector.verification", &self.corrector.verification)?;
        if self.corrector.audits.len() != 4 {
            return Err(Error::InvalidPromptConfig(
                "corrector.audits must contain exactly four specialist questions".into(),
            ));
        }
        for audit in &self.corrector.audits {
            require("corrector.audit.name", &audit.name)?;
            require("corrector.audit.question", &audit.question)?;
        }
        Ok(())
    }
}

fn read_prompt(base: &Path, path: &Path) -> Result<String> {
    let resolved = if path.is_absolute() {
        path.to_owned()
    } else {
        base.join(path)
    };
    std::fs::read_to_string(&resolved).map_err(|error| {
        Error::InvalidPromptConfig(format!("cannot read {}: {error}", resolved.display()))
    })
}

fn require(name: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() {
        Err(Error::InvalidPromptConfig(format!(
            "{name} must not be empty"
        )))
    } else {
        Ok(())
    }
}

fn combine(shared: &str, role_specific: &str) -> String {
    format!("{}\n\n{}", shared.trim_end(), role_specific.trim_start())
}

#[cfg(test)]
mod tests {
    use super::PromptConfig;

    #[test]
    fn bundled_prompt_config_is_complete_v4() {
        let prompts = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
        let shared_marker = "时雨是人类女性，是嘉祥有血缘关系的亲妹妹";
        assert!(prompts.writer.instructions.contains(shared_marker));
        assert!(prompts.corrector.instructions.contains(shared_marker));
        assert!(
            prompts
                .writer
                .instructions
                .starts_with("# NEKOPARA Post-Vol. 4 Shared")
        );
        assert!(
            prompts
                .corrector
                .instructions
                .starts_with("# NEKOPARA Post-Vol. 4 Shared")
        );
    }
}
