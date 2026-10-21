use super::backends::LlmBackendsFile;
use super::client::ClientFile;
use super::{ApiCredential, LoggingConfig, StartupConfig};
use crate::components::{planning::PlanningTask, review::AuditId};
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
    planning_config: PathBuf,
    writing_config: PathBuf,
    review_config: PathBuf,
    workflow: crate::orchestrator::config::WorkflowConfig,
    character_canon: String,
    player_character: String,
    logging: LoggingConfigFile,
    llm_backends: LlmBackendsFile,
    draft: ClientFile,
    revision: ClientFile,
    // Keep validation and client assembly iteration deterministic by audit ID.
    audits: BTreeMap<AuditId, ClientFile>,
    verification: ClientFile,
    revision_continuity: ClientFile,
    balance: ClientFile,
    voice: ClientFile,
    // Keep validation and client assembly iteration deterministic by task order.
    planning: BTreeMap<PlanningTask, ClientFile>,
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
        file.resolve(path, |name| std::env::var(name).ok())
    }
    pub fn resolve(
        self,
        path: &Path,
        mut environment: impl FnMut(&str) -> Option<String>,
    ) -> Result<StartupConfig> {
        self.resolve_inner(path, &mut environment)
            .map_err(|error| error.at_file(path))
    }
    fn resolve_inner(
        self,
        path: &Path,
        mut environment: impl FnMut(&str) -> Option<String>,
    ) -> Result<StartupConfig> {
        if self.version != 4 {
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
        let planning_path = base.join(&self.planning_config);
        let writing_path = base.join(&self.writing_config);
        let review_path = base.join(&self.review_config);
        let planning_error =
            |error: Error| error.at_file(&planning_path).at_field("planning_config");
        let writing_error = |error: Error| error.at_file(&writing_path).at_field("writing_config");
        let review_error = |error: Error| error.at_file(&review_path).at_field("review_config");
        let planning =
            crate::components::planning::config::file::PlanningConfigFile::load(&planning_path)
                .map_err(planning_error)?;
        let writing =
            crate::components::writing::config::file::WritingConfigFile::load(&writing_path)
                .map_err(writing_error)?;
        let review =
            crate::components::review::config::review::ReviewConfigFile::load(&review_path)
                .map_err(review_error)?;
        let planning_base = planning_path.parent().unwrap_or_else(|| Path::new("."));
        let writing_base = writing_path.parent().unwrap_or_else(|| Path::new("."));
        let review_base = review_path.parent().unwrap_or_else(|| Path::new("."));
        let planner = planning.planner(planning_base).map_err(planning_error)?;
        let drama_designer = planning
            .drama(planning_base, planner.as_ref())
            .map_err(planning_error)?;
        let resolve_client = |field: &str, client: ClientFile| {
            client.resolve().map_err(|error| error.at_field(field))
        };
        let config = StartupConfig {
            state: crate::contracts::state::Unchecked,
            workflow: self.workflow,
            writer: writing.writer(writing_base).map_err(writing_error)?,
            revision_writer: writing.revision(writing_base).map_err(writing_error)?,
            review: review.resolve(review_base).map_err(review_error)?,
            planner,
            drama_designer,
            database: base.join(self.database),
            character_canon: self.character_canon,
            player_character: self.player_character,
            logging: LoggingConfig { filter },
            llm_backends,
            draft: resolve_client("draft", self.draft)?,
            revision: resolve_client("revision", self.revision)?,
            audits: self
                .audits
                .into_iter()
                .map(|(id, client)| {
                    Ok((id.clone(), resolve_client(&format!("audits.{id}"), client)?))
                })
                .collect::<Result<_>>()?,
            verification: resolve_client("verification", self.verification)?,
            revision_continuity: resolve_client("revision_continuity", self.revision_continuity)?,
            balance: resolve_client("balance", self.balance)?,
            voice: resolve_client("voice", self.voice)?,
            planning: self
                .planning
                .into_iter()
                .map(|(task, client)| {
                    Ok((
                        task,
                        resolve_client(&format!("planning.{}", task.configuration_key()), client)?,
                    ))
                })
                .collect::<Result<_>>()?,
        };
        config.check()
    }
}
