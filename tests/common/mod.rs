mod planning_client;
pub use planning_client::TestPlanningClient;

use nekos::components::planning::PlanningTask;
use nekos::components::review::client::AuditFormat;
use nekos::inference::{ContextKind, LogicalContext, types::ModelContent};
use strum::VariantArray;

#[allow(dead_code)]
pub fn history_context(history: &[ModelContent], input: &str) -> LogicalContext {
    LogicalContext {
        kind: ContextKind::History,
        history: history.to_vec(),
        ..LogicalContext::snapshot(input.into(), None)
    }
}

/// Test-only clones share response queues and observations across the exercised functions.
#[allow(dead_code)]
pub fn fixture_runtime<
    W: nekos::inference::types::StructuredClient + Clone,
    C: nekos::inference::types::StructuredClient + Clone,
>(
    storage: nekos::storage::Storage,
    writer: W,
    corrector: C,
    prompts: StartupFixture,
) -> nekos::Result<nekos::orchestrator::Orchestrator<W, C, TestPlanningClient>> {
    let clients = nekos::orchestrator::Clients {
        draft: writer.clone(),
        revision: writer,
        audits: prompts
            .review
            .audits
            .iter()
            .map(|a| (a.id.clone(), (corrector.clone(), AuditFormat::Review)))
            .collect(),
        verification: (corrector.clone(), AuditFormat::Review),
        revision_continuity: (corrector, AuditFormat::Review),
        voice: None,
        balance: None,
        planning: std::collections::BTreeMap::new(),
    };
    nekos::orchestrator::Orchestrator::new(
        storage,
        clients,
        prompts.workflow,
        prompts.planner,
        prompts.drama_designer,
        prompts.writer,
        prompts.revision_writer,
        prompts.review,
    )
}
#[allow(dead_code)]
pub trait PlanningFixture: Sized {
    fn fixture_client(
        self,
        tasks: impl IntoIterator<Item = PlanningTask>,
        client: std::sync::Arc<dyn nekos::inference::types::StructuredClient>,
    ) -> Self;
    fn with_fixture_recognition(
        self,
        client: std::sync::Arc<dyn nekos::inference::types::StructuredClient>,
    ) -> Self {
        use nekos::components::planning::PlanningTask::*;
        self.fixture_client(
            PlanningTask::VARIANTS.iter().copied().filter(|task| {
                matches!(
                    task,
                    Background
                        | Persona
                        | Interaction
                        | Events
                        | Metrics
                        | Characterizations
                        | OpeningReview
                )
            }),
            client,
        )
    }
    fn with_fixture_background(
        self,
        client: std::sync::Arc<dyn nekos::inference::types::StructuredClient>,
    ) -> Self {
        self.fixture_client(std::iter::once(PlanningTask::Background), client)
    }
    fn with_fixture_assessment(
        self,
        client: std::sync::Arc<dyn nekos::inference::types::StructuredClient>,
    ) -> Self {
        use nekos::components::planning::PlanningTask::*;
        self.fixture_client(
            PlanningTask::VARIANTS.iter().copied().filter(|task| {
                matches!(
                    task,
                    Persona | Events | Metrics | Characterizations | OpeningReview
                )
            }),
            client,
        )
    }
    fn with_fixture_persona(
        self,
        client: std::sync::Arc<dyn nekos::inference::types::StructuredClient>,
    ) -> Self {
        use nekos::components::planning::PlanningTask::*;
        self.fixture_client(
            PlanningTask::VARIANTS
                .iter()
                .copied()
                .filter(|task| matches!(task, Persona | Metrics | Characterizations)),
            client,
        )
    }
    fn with_fixture_creative(
        self,
        client: std::sync::Arc<dyn nekos::inference::types::StructuredClient>,
    ) -> Self {
        use nekos::components::planning::PlanningTask::*;
        self.fixture_client(
            PlanningTask::VARIANTS.iter().copied().filter(|task| {
                matches!(task, Coupling | Setups | Opening | Payoff | OpeningRevision)
            }),
            client,
        )
    }
}
impl<W: nekos::inference::types::StructuredClient, C: nekos::inference::types::StructuredClient>
    PlanningFixture for nekos::orchestrator::Orchestrator<W, C, TestPlanningClient>
{
    fn fixture_client(
        mut self,
        tasks: impl IntoIterator<Item = PlanningTask>,
        client: std::sync::Arc<dyn nekos::inference::types::StructuredClient>,
    ) -> Self {
        for task in tasks {
            self = self.with_planning_client(task, TestPlanningClient(client.clone()));
        }
        self
    }
}

#[allow(dead_code)]
pub fn fixture_balance_runtime<
    W: nekos::inference::types::StructuredClient + Clone,
    C: nekos::inference::types::StructuredClient + Clone + 'static,
>(
    storage: nekos::storage::Storage,
    writer: W,
    corrector: C,
    prompts: StartupFixture,
) -> nekos::Result<nekos::orchestrator::Orchestrator<W, C, TestPlanningClient>> {
    let clients = nekos::orchestrator::Clients {
        draft: writer.clone(),
        revision: writer,
        audits: prompts
            .review
            .audits
            .iter()
            .map(|a| (a.id.clone(), (corrector.clone(), AuditFormat::Review)))
            .collect(),
        verification: (corrector.clone(), AuditFormat::Review),
        revision_continuity: (corrector.clone(), AuditFormat::Review),
        voice: None,
        balance: Some(std::sync::Arc::new(corrector)),
        planning: std::collections::BTreeMap::new(),
    };
    nekos::orchestrator::Orchestrator::new(
        storage,
        clients,
        prompts.workflow,
        prompts.planner,
        prompts.drama_designer,
        prompts.writer,
        prompts.revision_writer,
        prompts.review,
    )
}

/// Load the explicitly selected full startup configuration for offline fixtures.
#[allow(dead_code)]
pub fn load_config(path: &std::path::Path) -> nekos::config::Result<StartupFixture> {
    nekos::config::RuntimeConfigFile::load(path).map(StartupFixture::from)
}
/// Select a temporary component file explicitly; other components keep their declared sources.
#[allow(dead_code)]
pub fn config_with_source(
    field: &str,
    source: &str,
    base: &std::path::Path,
) -> nekos::config::Result<StartupFixture> {
    let file = tempfile::NamedTempFile::new_in(base).unwrap();
    std::fs::write(file.path(), source).unwrap();
    let mut runtime: toml::Value = toml::from_str(include_str!("../../runtime.toml")).unwrap();
    runtime[field] = toml::Value::String(file.path().display().to_string());
    nekos::config::RuntimeConfigFile::parse(&toml::to_string(&runtime).unwrap())?
        .resolve(std::path::Path::new("runtime.toml"), |_| None)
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
    pub character_canon: String,
    pub player_character: String,
    pub logging: nekos::config::LoggingConfig,
    pub llm_backends: nekos::config::LlmBackendsConfig,
    pub draft: nekos::config::ClientConfig,
    pub revision: nekos::config::ClientConfig,
    pub audits:
        std::collections::BTreeMap<nekos::components::review::AuditId, nekos::config::ClientConfig>,
    pub verification: nekos::config::ClientConfig,
    pub revision_continuity: nekos::config::ClientConfig,
    pub balance: nekos::config::ClientConfig,
    pub voice: nekos::config::ClientConfig,
    pub planning: std::collections::BTreeMap<PlanningTask, nekos::config::ClientConfig>,
}
#[allow(dead_code)]
impl StartupFixture {
    pub fn planning_enabled(&self, task: PlanningTask) -> bool {
        nekos::components::planning::config::planning_enabled(
            self.planner.as_ref(),
            self.drama_designer.as_ref(),
            task,
        )
    }
    pub fn into_unchecked(
        self,
    ) -> nekos::config::StartupConfig<nekos::contracts::state::Unchecked> {
        nekos::config::StartupConfig::new(
            self.database,
            self.workflow,
            self.planner,
            self.drama_designer,
            self.writer,
            self.revision_writer,
            self.review,
            self.character_canon,
            self.player_character,
            self.logging,
            self.llm_backends,
            self.draft,
            self.revision,
            self.audits,
            self.verification,
            self.revision_continuity,
            self.balance,
            self.voice,
            self.planning,
        )
    }
}

impl From<nekos::config::StartupConfig> for StartupFixture {
    fn from(config: nekos::config::StartupConfig) -> Self {
        Self {
            database: config.database().clone(),
            workflow: config.workflow().clone(),
            planner: config.planner().clone(),
            drama_designer: config.drama_designer().clone(),
            writer: config.writer().clone(),
            revision_writer: config.revision_writer().clone(),
            review: config.review().clone(),
            character_canon: config.character_canon().clone(),
            player_character: config.player_character().clone(),
            logging: config.logging().clone(),
            llm_backends: config.llm_backends().clone(),
            draft: config.draft().clone(),
            revision: config.revision().clone(),
            audits: config.audits().clone(),
            verification: config.verification().clone(),
            revision_continuity: config.revision_continuity().clone(),
            balance: config.balance().clone(),
            voice: config.voice().clone(),
            planning: config.planning().clone(),
        }
    }
}
