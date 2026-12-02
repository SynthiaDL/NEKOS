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

pub const RUNTIME_CONFIG_VERSION: u32 = 15;

/// Parsed file references; loading credentials is a separate explicit operation.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeConfigFile {
    version: u32,
    database: PathBuf,
    planning_config: PathBuf,
    writing_config: PathBuf,
    review_config: PathBuf,
    options_config: PathBuf,
    workflow: crate::orchestrator::config::WorkflowConfig,
    player_character: String,
    logging: LoggingConfigFile,
    llm_backends: LlmBackendsFile,
    draft: ClientFile,
    revision: ClientFile,
    // Keep validation and client assembly iteration deterministic by audit ID.
    audits: BTreeMap<AuditId, ClientFile>,
    verification: ClientFile,
    revision_continuity: ClientFile,
    expression_tasks: BTreeMap<String, ClientFile>,
    repetition: ClientFile,
    options: ClientFile,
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
        super::files::parse(source)
    }
    pub fn load(path: &Path) -> Result<StartupConfig> {
        let file =
            Self::parse(&super::files::read_path(path)?).map_err(|error| error.at_file(path))?;
        file.resolve(path, |name| std::env::var(name).ok())
    }
    /// Read connection settings for backend operations without preparing business clients.
    pub fn load_backends(path: &Path) -> Result<super::LlmBackendsConfig> {
        let file =
            Self::parse(&super::files::read_path(path)?).map_err(|error| error.at_file(path))?;
        if file.version != RUNTIME_CONFIG_VERSION {
            return Err(Error::InvalidConfiguration(format!(
                "unsupported runtime config version {}",
                file.version
            ))
            .at_file(path));
        }
        file.llm_backends
            .resolve(
                path.parent().unwrap_or_else(|| Path::new(".")),
                |backend, name| {
                    resolve_credential(backend, name, &mut |name| std::env::var(name).ok())
                },
            )
            .map_err(|error| error.at_file(path))
    }
    pub fn resolve(
        self,
        path: &Path,
        mut environment: impl FnMut(&str) -> Option<String>,
    ) -> Result<StartupConfig> {
        let result = (|| -> Result<StartupConfig> {
            if self.version != RUNTIME_CONFIG_VERSION {
                return Err(Error::InvalidConfiguration(format!(
                    "unsupported runtime config version {}",
                    self.version
                ))
                .at_field("version"));
            }
            let base = path.parent().unwrap_or_else(|| Path::new("."));
            let filter = tracing_subscriber::EnvFilter::try_new(self.logging.filter)
                .map_err(|source| Error::LoggingFilter(source).at_field("logging.filter"))?;
            let llm_backends = self.llm_backends.resolve(base, |backend, name| {
                resolve_credential(backend, name, &mut environment)
            })?;
            let planning_path = base.join(&self.planning_config);
            let writing_path = base.join(&self.writing_config);
            let review_path = base.join(&self.review_config);
            let options_path = base.join(&self.options_config);
            let planning_error =
                |error: Error| error.at_file(&planning_path).at_field("planning_config");
            let writing_error =
                |error: Error| error.at_file(&writing_path).at_field("writing_config");
            let review_error = |error: Error| error.at_file(&review_path).at_field("review_config");
            let options_error =
                |error: Error| error.at_file(&options_path).at_field("options_config");
            let planning =
                crate::components::planning::config::file::PlanningConfigFile::load(&planning_path)
                    .map_err(planning_error)?;
            let writing =
                crate::components::writing::config::file::WritingConfigFile::load(&writing_path)
                    .map_err(writing_error)?;
            let review =
                crate::components::review::config::file::ReviewConfigFile::load(&review_path)
                    .map_err(review_error)?;
            let options =
                crate::components::options::config::file::OptionsConfigFile::load(&options_path)
                    .map_err(options_error)?;
            let planning_base = planning_path.parent().unwrap_or_else(|| Path::new("."));
            let writing_base = writing_path.parent().unwrap_or_else(|| Path::new("."));
            let review_base = review_path.parent().unwrap_or_else(|| Path::new("."));
            let options_base = options_path.parent().unwrap_or_else(|| Path::new("."));
            let planner = planning
                .resolve_checked(planning_base)
                .map_err(planning_error)?;
            let options = options.resolve(options_base).map_err(options_error)?;
            let config = StartupConfig::new(
                base.join(self.database),
                self.workflow
                    .check()
                    .map_err(|error| error.at_field("workflow"))?,
                planner,
                writing.draft(writing_base).map_err(writing_error)?,
                writing.revision(writing_base).map_err(writing_error)?,
                review.resolve(review_base).map_err(review_error)?,
                options,
                self.player_character,
                LoggingConfig { filter },
                llm_backends,
                self.draft.into_config(),
                self.revision.into_config(),
                self.audits
                    .into_iter()
                    .map(|(id, client)| (id, client.into_config()))
                    .collect(),
                self.verification.into_config(),
                self.revision_continuity.into_config(),
                self.expression_tasks
                    .into_iter()
                    .map(|(id, client)| (id, client.into_config()))
                    .collect(),
                self.repetition.into_config(),
                self.options.into_config(),
                self.planning
                    .into_iter()
                    .map(|(task, client)| (task, client.into_config()))
                    .collect(),
            );
            config.check()
        })();
        result.map_err(|error| error.at_file(path))
    }
}

fn resolve_credential(
    backend: super::BackendKind,
    name: &str,
    environment: &mut impl FnMut(&str) -> Option<String>,
) -> Result<ApiCredential> {
    if name.trim().is_empty() {
        return Err(Error::InvalidConfiguration(
            "credential environment variable name must be explicit".into(),
        )
        .at_field(format!(
            "llm_backends.{}.api_key_env",
            backend.backends_table_key()
        )));
    }
    Ok(ApiCredential::from_environment(
        backend,
        name,
        environment(name),
    ))
}
