use super::backends::LlmBackendsFile;
use super::client::ClientFile;
use super::{LoggingConfig, StartupConfig};
use crate::components::{adv::Repair, planning::PlanningTask, review::AuditId};
use crate::config::{Error, Result};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    num::NonZeroUsize,
    path::{Path, PathBuf},
};

mod databases;

pub const RUNTIME_CONFIG_VERSION: u32 = 34;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PackFile {
    id: String,
    notice: PathBuf,
    scenes: PathBuf,
    player_character: String,
    planning_config: PathBuf,
    writing_config: PathBuf,
    review_config: PathBuf,
    options_config: PathBuf,
    backgrounds: PathBuf,
    portraits: PathBuf,
    portrait_directory: PathBuf,
    direction_file: PathBuf,
    style_file: PathBuf,
    composition_file: PathBuf,
}

/// Parsed file references; path resolution and validation are explicit operations.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeConfigFile {
    version: u32,
    databases: BTreeMap<String, PathBuf>,
    content: PathBuf,
    workflow: crate::orchestrator::config::WorkflowConfig,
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
    adv: AdvFile,
    // Keep validation and client assembly iteration deterministic by task order.
    planning: BTreeMap<PlanningTask, ClientFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LoggingConfigFile {
    filter: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImagesFile {
    enabled: bool,
    selection_file: PathBuf,
    instructions_file: PathBuf,
    codex_model: String,
    reasoning_effort: String,
    policy: crate::components::adv::Policy,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdleFile {
    mode: crate::components::adv::Installation,
    libraries: BTreeMap<String, PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DirectionFile {
    history_turns: NonZeroUsize,
    mode: crate::components::adv::Installation,
    protocol_repair_attempts: NonZeroUsize,
    protocol_correction_file: PathBuf,
    client: ClientFile,
    idle: IdleFile,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AdvFile {
    direction: DirectionFile,
    images: ImagesFile,
    enabled: bool,
    instructions_file: PathBuf,
    protocol_repair_attempts: NonZeroUsize,
    protocol_correction_file: PathBuf,
    client: ClientFile,
}

impl AdvFile {
    fn repair(
        base: &Path,
        file: &Path,
        attempts: NonZeroUsize,
    ) -> Result<Repair<crate::components::adv::Checked>> {
        let path = base.join(file);
        let instruction =
            super::files::read_path(&path).map_err(|e| e.at_field("protocol_correction_file"))?;
        Repair::new(attempts, instruction).check().map_err(|e| {
            Error::from(e)
                .at_file(&path)
                .at_field("protocol_correction_file")
        })
    }

    fn resolve(
        self,
        base: &Path,
        root: &Path,
        pack: &PackFile,
        catalog: &crate::components::adv::Catalog,
    ) -> Result<Option<crate::components::adv::Binding<super::ClientConfig>>> {
        use crate::components::adv::Installation;

        if self.instructions_file.as_os_str().is_empty() {
            return Err(Error::InvalidConfiguration(
                "empty instructions_file".into(),
            ));
        }
        let files = self.images;
        let policy = files.policy.check()?;
        if files.enabled && !self.enabled {
            return Err(Error::InvalidConfiguration(
                "adv.images requires adv.enabled".into(),
            ));
        }
        let direction = self.direction;
        Repair::check_budget(self.protocol_repair_attempts)
            .map_err(|e| Error::from(e).at_field("protocol_repair_attempts"))?;
        if self.protocol_correction_file.as_os_str().is_empty() {
            return Err(Error::InvalidConfiguration("empty correction path".into())
                .at_field("protocol_correction_file"));
        }
        Repair::check_budget(direction.protocol_repair_attempts).map_err(|e| {
            Error::from(e)
                .at_field("protocol_repair_attempts")
                .at_field("direction")
        })?;
        crate::components::adv::Director::check_history_turns(direction.history_turns).map_err(
            |e| {
                Error::from(e)
                    .at_field("history_turns")
                    .at_field("direction")
            },
        )?;
        if direction.protocol_correction_file.as_os_str().is_empty() {
            return Err(Error::InvalidConfiguration("empty correction path".into())
                .at_field("protocol_correction_file")
                .at_field("direction"));
        }
        if direction.idle.mode == Installation::Required
            && (!self.enabled || direction.mode == Installation::Disabled)
        {
            return Err(Error::InvalidConfiguration(
                "required idle library needs ADV and portrait direction enabled".into(),
            )
            .at_field("mode")
            .at_field("idle")
            .at_field("direction"));
        }
        if pack.portrait_directory.as_os_str().is_empty()
            || pack.direction_file.as_os_str().is_empty()
        {
            return Err(Error::InvalidConfiguration(
                "empty direction directory or instructions_file".into(),
            ));
        }
        for (pack_id, dir) in &direction.idle.libraries {
            if pack_id.is_empty() || pack_id.trim() != pack_id || dir.as_os_str().is_empty() {
                return Err(Error::InvalidConfiguration(
                    "empty or padded idle library pack id or path".into(),
                )
                .at_field("libraries")
                .at_field("idle")
                .at_field("direction"));
            }
        }
        if !self.enabled {
            return Ok(None);
        }
        let path = base.join(if files.enabled {
            files.selection_file
        } else {
            self.instructions_file
        });
        let mut settings = crate::components::adv::Settings::new(
            super::files::read_path(&path)?,
            Self::repair(
                base,
                &self.protocol_correction_file,
                self.protocol_repair_attempts,
            )?,
        );
        if files.enabled {
            let mut parts = Vec::new();
            for (base, file) in [
                (base, &files.instructions_file),
                (root, &pack.style_file),
                (root, &pack.composition_file),
            ] {
                let text = super::files::read(base, file)?;
                if text.trim().is_empty() {
                    return Err(
                        Error::InvalidConfiguration("blank image instruction".into())
                            .at_file(&base.join(file)),
                    );
                }
                parts.push(text);
            }
            let paint = crate::components::adv::Painting::new(
                files.codex_model,
                files.reasoning_effort,
                parts.join("\n\n"),
                policy,
            )
            .check()?;
            settings = settings.with_painting(paint);
        }
        let binding = settings
            .bind(self.client.into_config())
            .map_err(|e| Error::from(e).at_file(&path))?;
        // A required idle library cannot operate without the full static cast.
        let portrait_mode = if direction.idle.mode == Installation::Required {
            Installation::Required
        } else {
            direction.mode
        };
        let Some(portraits) = crate::components::adv::Portraits::read(
            catalog,
            &root.join(&pack.portrait_directory),
            portrait_mode,
        )
        .map_err(|e| Error::from(e).at_field("portrait_directory"))?
        else {
            return Ok(Some(binding));
        };
        let portraits = match (direction.idle.mode, direction.idle.libraries.get(&pack.id)) {
            (Installation::Disabled, _) | (Installation::IfInstalled, None) => portraits,
            (Installation::Required, None) => {
                return Err(Error::InvalidConfiguration(format!(
                    "missing idle library for pack {}",
                    pack.id
                ))
                .at_field("libraries")
                .at_field("idle")
                .at_field("direction"));
            }
            (mode, Some(dir)) => portraits
                .with_idle(&base.join(dir), mode)
                .map_err(|e| Error::from(e).at_field("idle").at_field("direction"))?,
        };
        let instructions = super::files::read_path(&root.join(&pack.direction_file))?;
        Ok(Some(
            binding.with_direction(
                direction.history_turns,
                direction.client.into_config(),
                instructions,
                Self::repair(
                    base,
                    &direction.protocol_correction_file,
                    direction.protocol_repair_attempts,
                )
                .map_err(|e| e.at_field("direction"))?,
                std::sync::Arc::new(portraits),
            )?,
        ))
    }
}

impl RuntimeConfigFile {
    pub fn parse(source: &str) -> Result<Self> {
        super::files::parse(source)
    }
    pub fn load(path: &Path) -> Result<StartupConfig> {
        let file =
            Self::parse(&super::files::read_path(path)?).map_err(|error| error.at_file(path))?;
        file.resolve(path)
    }
    /// Read connection settings for backend operations without preparing business clients.
    pub fn load_backends(path: &Path) -> Result<super::CheckedLlmBackendsConfig> {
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
            .resolve(path.parent().unwrap_or_else(|| Path::new(".")))
            .map_err(|error| error.at_file(path))
    }
    pub fn resolve(self, path: &Path) -> Result<StartupConfig> {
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
            let llm_backends = self.llm_backends.resolve(base)?;
            let entry = base.join(&self.content);
            let root = entry
                .parent()
                .ok_or_else(|| Error::InvalidConfiguration("content path is empty".into()))?;
            let pack: PackFile = super::files::parse(&super::files::read_path(&entry)?)
                .map_err(|e| e.at_file(&entry))?;
            if pack.id.trim().is_empty()
                || pack.player_character.trim().is_empty()
                || pack.scenes.as_os_str().is_empty()
            {
                return Err(Error::InvalidConfiguration(
                    "missing content id, player_character or scenes".into(),
                )
                .at_file(&entry));
            }
            let database = databases::resolve(base, &self.databases, &pack.id)?;
            let scenes = root.join(&pack.scenes);
            if !scenes.is_dir() {
                return Err(Error::InvalidConfiguration(format!(
                    "missing scenes directory {}",
                    scenes.display()
                ))
                .at_file(&entry));
            }
            let notice = super::files::read(root, &pack.notice)?;
            let catalog = crate::components::adv::Catalog::load(
                &root.join(&pack.backgrounds),
                &root.join(&pack.portraits),
                &pack.id,
                &notice,
            )
            .map_err(|e| Error::from(e).at_file(&entry))?;
            let planning_path = root.join(&pack.planning_config);
            let writing_path = root.join(&pack.writing_config);
            let review_path = root.join(&pack.review_config);
            let options_path = root.join(&pack.options_config);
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
                database,
                scenes,
                catalog.clone(),
                self.workflow
                    .check()
                    .map_err(|error| error.at_field("workflow"))?,
                planner,
                writing.draft(writing_base).map_err(writing_error)?,
                writing.revision(writing_base).map_err(writing_error)?,
                review.resolve(review_base).map_err(review_error)?,
                options,
                pack.player_character.clone(),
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
                self.adv
                    .resolve(base, root, &pack, &catalog)
                    .map_err(|e| e.at_field("adv"))?,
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
