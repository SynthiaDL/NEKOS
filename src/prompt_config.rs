use std::path::Path;

use serde::Deserialize;

use crate::{Error, Result};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PromptConfig {
    pub version: u32,
    pub simulator: PromptSection,
    pub renderer: RendererPromptSection,
    pub compaction: PromptSection,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PromptSection {
    pub instructions: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RendererPromptSection {
    pub instructions: String,
    pub default_style: String,
}

impl PromptConfig {
    pub fn load(path: &Path) -> Result<Self> {
        let source = std::fs::read_to_string(path)?;
        let config: Self = toml::from_str(&source)?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<()> {
        if self.version != 1 {
            return Err(Error::InvalidPromptConfig(format!(
                "unsupported version {}; expected 1",
                self.version
            )));
        }
        for (name, value) in [
            ("simulator.instructions", &self.simulator.instructions),
            ("renderer.instructions", &self.renderer.instructions),
            ("renderer.default_style", &self.renderer.default_style),
            ("compaction.instructions", &self.compaction.instructions),
        ] {
            if value.trim().is_empty() {
                return Err(Error::InvalidPromptConfig(format!(
                    "{name} must not be empty"
                )));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::PromptConfig;

    #[test]
    fn invariant_bundled_prompt_config_has_supported_complete_schema() {
        let config: PromptConfig = toml::from_str(include_str!("../prompts.toml")).unwrap();
        config.validate().unwrap();
    }

    #[test]
    fn invariant_prompt_config_rejects_empty_required_values() {
        let config: PromptConfig = toml::from_str(
            r#"
                version = 1
                [simulator]
                instructions = ""
                [renderer]
                instructions = "render"
                default_style = "style"
                [compaction]
                instructions = "compact"
            "#,
        )
        .unwrap();
        assert!(config.validate().is_err());
    }
}
