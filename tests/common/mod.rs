#[path = "../support/catalog.rs"]
#[allow(dead_code)]
pub mod catalog_fixture;
#[path = "../support/runtime.rs"]
mod runtime;
pub use runtime::RuntimeFixture;

use nekos::components::planning::PlanningTask;
use nekos_inference::{ContextKind, HistoryEntry, LogicalContext, types::ModelContent};

#[allow(dead_code)]
pub fn history_context(history: &[ModelContent], input: &str) -> LogicalContext {
    LogicalContext {
        kind: ContextKind::History,
        history: history
            .iter()
            .enumerate()
            .map(|(index, message)| HistoryEntry::new(format!("h-{index}"), vec![message.clone()]))
            .collect(),
        ..LogicalContext::snapshot(input.into(), None)
    }
}

pub const RUNTIME_PATH: &str = "tests/fixtures/config/runtime.toml";

#[allow(dead_code)]
pub fn load_config(environment: &RuntimeFixture) -> nekos::config::Result<StartupFixture> {
    environment
        .load(std::path::Path::new(RUNTIME_PATH))
        .map(StartupFixture::from)
}

/// Mutable test inputs; production configuration exposes only checked accessors.
#[allow(dead_code)]
#[derive(Clone)]
pub struct StartupFixture {
    pub database: std::path::PathBuf,
    pub workflow: nekos::orchestrator::config::WorkflowConfig,
    pub planner: Option<nekos::components::planning::config::PlanningConfig>,
    pub drama_designer: Option<
        nekos::components::planning::drama::DramaConfig<
            nekos::components::planning::drama::ConfigChecked,
        >,
    >,
    pub writer: nekos::components::writing::config::WritingConfig,
    pub revision_writer: nekos::components::writing::config::WritingConfig,
    pub review: nekos::components::review::config::ReviewConfig,
    pub options: nekos::components::options::OptionsConfig,
    pub player_character: String,
    pub logging: nekos::config::LoggingConfig,
    pub llm_backends: nekos::config::LlmBackendsConfig,
    pub draft: nekos::config::ClientConfig,
    pub revision: nekos::config::ClientConfig,
    pub audits:
        std::collections::BTreeMap<nekos::components::review::AuditId, nekos::config::ClientConfig>,
    pub verification: nekos::config::ClientConfig,
    pub revision_continuity: nekos::config::ClientConfig,
    pub expression_tasks: std::collections::BTreeMap<String, nekos::config::ClientConfig>,
    pub repetition: nekos::config::ClientConfig,
    pub adv: Option<nekos::components::adv::Binding<nekos::config::ClientConfig>>,
    pub options_client: nekos::config::ClientConfig,
    pub planning: std::collections::BTreeMap<PlanningTask, nekos::config::ClientConfig>,
}
#[allow(dead_code)]
impl StartupFixture {
    /// A disabled task has no loaded rules. Resolve its resources before enabling it.
    pub fn enable_expression_task(&mut self) {
        use nekos::components::review::config::file::ReviewConfigFile;

        let base = std::path::Path::new(RUNTIME_PATH).parent().unwrap();
        let source = std::fs::read_to_string(base.join("review.toml")).unwrap();
        let mut review: toml::Value = toml::from_str(&source).unwrap();
        let [task] = review["expression_tasks"]
            .as_array_mut()
            .unwrap()
            .as_mut_slice()
        else {
            panic!("expected one expression task in the review fixture");
        };
        task["enabled"] = true.into();
        let checked = ReviewConfigFile::parse(&toml::to_string(&review).unwrap())
            .unwrap()
            .resolve(base)
            .unwrap();
        self.review
            .expression_tasks
            .clone_from(&checked.expression_tasks);
    }

    pub fn planning_enabled(&self, task: PlanningTask) -> bool {
        let checked = checked_planning(self.planner.clone(), self.drama_designer.clone())
            .expect("StartupFixture::planning_enabled requires valid planning configuration");
        nekos::components::planning::config::planning_enabled(checked.as_ref(), task)
    }
    pub fn into_unchecked(
        self,
    ) -> nekos::config::Result<nekos::config::StartupConfig<nekos_contracts::state::Unchecked>>
    {
        Ok(nekos::config::StartupConfig::new(
            self.database,
            "tests/fixtures/config/scenes".into(),
            catalog_fixture::catalog(),
            self.workflow.check()?,
            checked_planning(self.planner, self.drama_designer)?,
            self.writer.check()?,
            self.revision_writer.check()?,
            self.review.check()?,
            self.options.check()?,
            self.player_character,
            self.logging,
            self.llm_backends.resolve(std::path::Path::new("."))?,
            self.draft,
            self.revision,
            self.audits,
            self.verification,
            self.revision_continuity,
            self.expression_tasks,
            self.repetition,
            self.options_client,
            self.adv,
            self.planning,
        ))
    }
}

impl From<nekos::config::StartupConfig> for StartupFixture {
    fn from(config: nekos::config::StartupConfig) -> Self {
        Self {
            database: config.database().clone(),
            workflow: config.workflow().clone().into_unchecked(),
            planner: config
                .planner()
                .clone()
                .map(|checked| checked.into_unchecked().0),
            drama_designer: config.drama_designer().cloned(),
            writer: config.writer().clone().into_unchecked(),
            revision_writer: config.revision_writer().clone().into_unchecked(),
            review: config.review().clone().into_unchecked(),
            options: config.options().clone().into_unchecked(),
            player_character: config.player_character().clone(),
            logging: config.logging().clone(),
            llm_backends: config.llm_backends().clone().into_unchecked(),
            draft: config.draft().clone(),
            revision: config.revision().clone(),
            audits: config.audits().clone(),
            verification: config.verification().clone(),
            revision_continuity: config.revision_continuity().clone(),
            expression_tasks: config.expression_tasks().clone(),
            repetition: config.repetition().clone(),
            adv: config.adv().clone(),
            options_client: config.options_client().clone(),
            planning: config.planning().clone(),
        }
    }
}

#[allow(dead_code)]
pub fn checked_planning(
    planner: Option<nekos::components::planning::config::PlanningConfig>,
    drama: Option<
        nekos::components::planning::DramaConfig<nekos::components::planning::ConfigChecked>,
    >,
) -> nekos::config::Result<Option<nekos::components::planning::config::CheckedPlanningConfig>> {
    nekos::components::planning::config::CheckedPlanningConfig::check_optional(planner, drama)
}

/// Owns the per-test CLI profile/work directories for the complete backend lifetime.
#[allow(dead_code)]
pub struct CliEnvironmentFixture {
    _root: tempfile::TempDir,
    prepared: nekos_inference::backends::environment::PreparedEnvironment,
}
#[allow(dead_code)]
impl CliEnvironmentFixture {
    pub fn new(binary: impl AsRef<str>, backend: &str) -> Self {
        use nekos_inference::backends::environment::CliEnvironment;
        let root = tempfile::tempdir().unwrap();
        let prepared = CliEnvironment::new(
            root.path().join("profile"),
            root.path().join("work"),
            vec![],
        )
        .resolve(root.path(), backend)
        .unwrap()
        .prepare(binary.as_ref(), backend)
        .unwrap();
        Self {
            _root: root,
            prepared,
        }
    }

    pub fn prepared(&self) -> nekos_inference::backends::environment::PreparedEnvironment {
        self.prepared.clone()
    }
}

// Pack mutations are relative to the original fixture, even in a temporary folder.
#[allow(dead_code)]
pub fn custom_pack(
    runtime: &mut toml::Value,
    dir: &std::path::Path,
    edit: impl FnOnce(&mut toml::Value),
) {
    let base = std::path::Path::new(RUNTIME_PATH)
        .canonicalize()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned();
    let mut pack: toml::Value =
        toml::from_str(include_str!("../fixtures/config/pack.toml")).unwrap();
    for (key, value) in pack.as_table_mut().unwrap() {
        if !matches!(key.as_str(), "id" | "player_character") {
            *value = base
                .join(value.as_str().unwrap())
                .display()
                .to_string()
                .into();
        }
    }
    edit(&mut pack);
    let file = dir.join("pack.toml");
    std::fs::write(&file, toml::to_string(&pack).unwrap()).unwrap();
    runtime["content"] = file.display().to_string().into();
}
