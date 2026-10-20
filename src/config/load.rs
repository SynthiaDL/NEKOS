use super::{BackendConfig, ClientConfig, ConfigurationSource, Infrastructure, StartupConfig};
use crate::components::planning::PlanningTask;
use crate::config::{Error, Result};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// Parsed file references; loading credentials is a separate explicit operation.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeFile {
    version: u32,
    database: PathBuf,
    prompt_config: PathBuf,
    character_canon: String,
    player_character: String,
    infrastructure: InfrastructureFile,
    draft: ClientConfig,
    revision: ClientConfig,
    audits: BTreeMap<String, ClientConfig>,
    verification: ClientConfig,
    revision_continuity: ClientConfig,
    balance: ClientConfig,
    voice: ClientConfig,
    planning: BTreeMap<PlanningTask, ClientConfig>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InfrastructureFile {
    log_filter: String,
    claude_bin: String,
    claude_rotation_input_limit: u64,
    antigravity_bin: String,
    codex_bin: String,
    codex_cache_read_ratio: f64,
    gemini_api_key_env: String,
    gemini_api_base: String,
    gemini_proxy: String,
    gemini_bind_address: String,
    openai_api_key_env: String,
    openai_api_base: String,
    openrouter_api_key_env: String,
    openrouter_api_base: String,
    deepseek_api_key_env: String,
    deepseek_api_base: String,
    max_attempts: u32,
}
impl RuntimeFile {
    pub fn parse(source: &str) -> Result<Self> {
        Ok(toml::from_str(source)?)
    }
    pub fn load(path: &Path) -> Result<StartupConfig> {
        let file =
            Self::parse(
                &std::fs::read_to_string(path).map_err(|source| Error::ReadFile {
                    path: path.into(),
                    source,
                })?,
            )?;
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        let prompts = crate::prompt_config::PromptConfig::load(&base.join(&file.prompt_config))?;
        file.resolve(path, prompts, |name| std::env::var(name).ok())
    }
    pub fn resolve(
        self,
        path: &Path,
        prompts: crate::prompt_config::PromptConfig,
        mut environment: impl FnMut(&str) -> Option<String>,
    ) -> Result<StartupConfig> {
        if self.version != 1 {
            return Err(Error::InvalidConfiguration(format!(
                "unsupported runtime config version {}",
                self.version
            )));
        }
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        let mut sources = BTreeMap::new();
        let mut key = |backend: BackendConfig, name: &str| -> Result<String> {
            if name.trim().is_empty() {
                return Err(Error::InvalidConfiguration(
                    "credential environment variable name must be explicit".into(),
                ));
            }
            sources.insert(
                format!("credential:{}", backend.name()),
                ConfigurationSource::Environment { name: name.into() },
            );
            Ok(environment(name).unwrap_or_default())
        };
        let i = self.infrastructure;
        let infrastructure = Infrastructure {
            log_filter: i.log_filter,
            gemini_api_key: key(BackendConfig::Gemini, &i.gemini_api_key_env)?,
            openai_api_key: key(BackendConfig::Openai, &i.openai_api_key_env)?,
            openrouter_api_key: key(BackendConfig::Openrouter, &i.openrouter_api_key_env)?,
            deepseek_api_key: key(BackendConfig::Deepseek, &i.deepseek_api_key_env)?,
            claude_bin: i.claude_bin,
            claude_rotation_input_limit: i.claude_rotation_input_limit,
            antigravity_bin: i.antigravity_bin,
            codex_bin: i.codex_bin,
            codex_cache_read_ratio: i.codex_cache_read_ratio,
            gemini_api_base: i.gemini_api_base,
            gemini_proxy: if i.gemini_proxy == "none" {
                None
            } else {
                Some(i.gemini_proxy)
            },
            gemini_bind_address: if i.gemini_bind_address == "none" {
                None
            } else {
                Some(i.gemini_bind_address.parse().map_err(|_| {
                    Error::InvalidConfiguration("invalid Gemini bind address".into())
                })?)
            },
            openai_api_base: i.openai_api_base,
            openrouter_api_base: i.openrouter_api_base,
            deepseek_api_base: i.deepseek_api_base,
            max_attempts: i.max_attempts,
        };
        let mut record = |field: String| {
            sources.insert(
                field.clone(),
                ConfigurationSource::File {
                    path: path.into(),
                    field,
                },
            );
        };
        for field in [
            "database",
            "prompt_config",
            "character_canon",
            "player_character",
            "infrastructure",
            "draft",
            "revision",
            "verification",
            "revision_continuity",
            "balance",
            "voice",
        ] {
            record(field.into());
        }
        for name in self.audits.keys() {
            record(format!("audits.{name}"));
        }
        for task in self.planning.keys() {
            record(format!("planning.{}", task.configuration_key()));
        }
        let config = StartupConfig {
            prompts,
            database: base.join(self.database),
            prompt_config: base.join(self.prompt_config),
            character_canon: self.character_canon,
            player_character: self.player_character,
            infrastructure,
            draft: self.draft,
            revision: self.revision,
            audits: self.audits,
            verification: self.verification,
            revision_continuity: self.revision_continuity,
            balance: self.balance,
            voice: self.voice,
            planning: self.planning,
            sources,
        };
        config.validate_prompts(&config.prompts)?;
        Ok(config)
    }
}
