use super::backends::LlmBackendsFile;
use super::{ApiCredential, ClientConfig, LoggingConfig, StartupConfig};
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
pub struct RuntimeConfigFile {
    version: u32,
    database: PathBuf,
    prompt_config: PathBuf,
    character_canon: String,
    player_character: String,
    logging: LoggingConfigFile,
    llm_backends: LlmBackendsFile,
    draft: ClientConfig,
    revision: ClientConfig,
    // Keep validation and client assembly iteration deterministic by audit name.
    audits: BTreeMap<String, ClientConfig>,
    verification: ClientConfig,
    revision_continuity: ClientConfig,
    balance: ClientConfig,
    voice: ClientConfig,
    // Keep validation and client assembly iteration deterministic by task order.
    planning: BTreeMap<PlanningTask, ClientConfig>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LoggingConfigFile {
    filter: String,
}

impl RuntimeConfigFile {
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
            )
            .map_err(|error| error.at_file(path))?;
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        let prompt_path = base.join(&file.prompt_config);
        let prompts =
            crate::prompt_config::BehaviorConfig::load(&prompt_path).map_err(|error| {
                error
                    .at_file(&prompt_path)
                    .at_field("prompt_config")
                    .at_file(path)
            })?;
        file.resolve(path, prompts, |name| std::env::var(name).ok())
    }
    pub fn resolve(
        self,
        path: &Path,
        prompts: crate::prompt_config::BehaviorConfig,
        mut environment: impl FnMut(&str) -> Option<String>,
    ) -> Result<StartupConfig> {
        self.resolve_inner(path, prompts, &mut environment)
            .map_err(|error| error.at_file(path))
    }

    fn resolve_inner(
        self,
        path: &Path,
        prompts: crate::prompt_config::BehaviorConfig,
        mut environment: impl FnMut(&str) -> Option<String>,
    ) -> Result<StartupConfig> {
        if self.version != 3 {
            return Err(Error::InvalidConfiguration(format!(
                "unsupported runtime config version {}",
                self.version
            ))
            .at_field("version"));
        }
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        let filter = tracing_subscriber::EnvFilter::try_new(self.logging.filter)
            .map_err(|source| Error::LoggingFilter(source).at_field("logging.filter"))?;
        let llm_backends = self.llm_backends.resolve(|backend, name| {
            if name.trim().is_empty() {
                return Err(Error::InvalidConfiguration(
                    "credential environment variable name must be explicit".into(),
                )
                .at_field(format!(
                    "llm_backends.{}.api_key_env",
                    backend.configuration_key()
                )));
            }
            Ok(ApiCredential::from_environment(
                backend,
                name,
                environment(name),
            ))
        })?;
        let config = super::StartupData {
            prompts,
            database: base.join(self.database),
            prompt_config_path: base.join(self.prompt_config),
            character_canon: self.character_canon,
            player_character: self.player_character,
            logging: LoggingConfig { filter },
            llm_backends,
            draft: self.draft,
            revision: self.revision,
            audits: self.audits,
            verification: self.verification,
            revision_continuity: self.revision_continuity,
            balance: self.balance,
            voice: self.voice,
            planning: self.planning,
        };
        StartupConfig::new(config).check()
    }
}
