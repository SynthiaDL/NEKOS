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
    pub thinking_enabled: bool,
    pub revision_thought_signatures: bool,
}

#[derive(Debug, Clone)]
pub struct CorrectorPrompt {
    pub instructions: String,
    pub audits: Vec<AuditPrompt>,
    pub sliding_window_turns: usize,
    pub verification: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditPrompt {
    pub name: String,
    pub question: String,
    #[serde(default)]
    pub full_context: bool,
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
    #[serde(default = "default_true")]
    thinking_enabled: bool,
    #[serde(default = "default_true")]
    revision_thought_signatures: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCorrectorPrompt {
    instructions_file: PathBuf,
    audits: Vec<AuditPrompt>,
    #[serde(default = "default_sliding_window_turns")]
    sliding_window_turns: usize,
    verification: String,
}

const REQUIRED_AUDITS: [&str; 6] = [
    "continuity_reality",
    "provenance_authority",
    "stable_character",
    "response_selection_drift",
    "conditional_performance",
    "interaction_continuity",
];

const fn default_sliding_window_turns() -> usize {
    5
}
const fn default_true() -> bool {
    true
}

impl PromptConfig {
    pub fn load(path: &Path) -> Result<Self> {
        let source = std::fs::read_to_string(path)?;
        let raw: RawPromptConfig = toml::from_str(&source)?;
        if raw.version != 5 {
            return Err(Error::InvalidPromptConfig(format!(
                "unsupported version {}; expected 5 (Director-free configuration)",
                raw.version
            )));
        }
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        let shared = read_prompt(base, &raw.shared_instructions_file)?;
        let writer = WriterPrompt {
            instructions: combine(&shared, &read_prompt(base, &raw.writer.instructions_file)?),
            options_enabled: raw.writer.options_enabled,
            thinking_enabled: raw.writer.thinking_enabled,
            revision_thought_signatures: raw.writer.revision_thought_signatures,
        };
        let corrector = CorrectorPrompt {
            instructions: combine(
                &shared,
                &read_prompt(base, &raw.corrector.instructions_file)?,
            ),
            audits: raw.corrector.audits,
            sliding_window_turns: raw.corrector.sliding_window_turns,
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
        let names = self
            .corrector
            .audits
            .iter()
            .map(|audit| audit.name.as_str())
            .collect::<Vec<_>>();
        if names != REQUIRED_AUDITS {
            return Err(Error::InvalidPromptConfig(format!(
                "corrector.audits must contain these specialist questions in order: {}",
                REQUIRED_AUDITS.join(", ")
            )));
        }
        if self.corrector.sliding_window_turns == 0 {
            return Err(Error::InvalidPromptConfig(
                "corrector.sliding_window_turns must be greater than zero".into(),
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

pub fn render_player_character(instructions: &str, player_character: &str) -> String {
    instructions.replace("{{PLAYER_CHARACTER}}", player_character.trim())
}

#[cfg(test)]
mod tests {
    use super::PromptConfig;
    use std::path::Path;

    #[test]
    fn bundled_config_has_six_audits() {
        let config = PromptConfig::load(Path::new("prompts.toml")).unwrap();
        assert_eq!(config.corrector.audits.len(), 6);
    }
    #[test]
    fn player_control_placeholders_are_rendered() {
        let rendered = super::render_player_character(
            "{{PLAYER_CHARACTER}} 是主控；不创建 {{PLAYER_CHARACTER}}：发言块。",
            "枫",
        );
        assert_eq!(rendered, "枫 是主控；不创建 枫：发言块。");
        assert!(!rendered.contains("PLAYER_CHARACTER"));
    }

    #[test]
    fn version_four_is_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("prompts.toml");
        std::fs::write(
            &path,
            "version = 4\nshared_instructions_file = 'shared.md'\n\n[writer]\ninstructions_file = 'writer.md'\n\n[corrector]\ninstructions_file = 'corrector.md'\naudits = []\nverification = 'verify'\n",
        )
        .unwrap();
        assert!(
            PromptConfig::load(&path)
                .unwrap_err()
                .to_string()
                .contains("expected 5")
        );
    }
}
