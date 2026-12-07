#[path = "../support/runtime.rs"]
mod runtime;
pub use runtime::RuntimeFixture;
mod planning_client;
pub use planning_client::TestPlanningClient;

use nekos::components::planning::PlanningTask;
use nekos_inference::{ContextKind, HistoryEntry, LogicalContext, types::ModelContent};
use strum::VariantArray;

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

/// Test-only clones share response queues and observations across the exercised functions.
#[allow(dead_code)]
pub fn fixture_runtime<
    W: nekos_inference::types::StructuredClient + Clone,
    C: nekos_inference::types::StructuredClient + Clone,
>(
    storage: nekos_storage::Storage,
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
            .map(|a| (a.id.clone(), corrector.clone()))
            .collect(),
        verification: corrector.clone(),
        revision_continuity: corrector,

        repetition: None,
        options: None,
        expression_tasks: std::collections::BTreeMap::new(),
        planning: unused_planning_clients(),
    };
    nekos::orchestrator::Orchestrator::new(
        storage,
        clients,
        prompts.workflow.check()?,
        checked_planning(prompts.planner, prompts.drama_designer)?,
        prompts.writer.check()?,
        prompts.revision_writer.check()?,
        prompts.review.check()?,
        prompts.options.check()?,
    )
}
#[allow(dead_code)]
pub trait PlanningFixture: Sized {
    fn fixture_client(
        self,
        tasks: impl IntoIterator<Item = PlanningTask>,
        client: std::sync::Arc<dyn nekos_inference::types::StructuredClient>,
    ) -> Self;
    fn with_fixture_recognition(
        self,
        client: std::sync::Arc<dyn nekos_inference::types::StructuredClient>,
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
                        | Characterizations
                        | Relationships
                        | ComedyReview
                        | TurnTone
                )
            }),
            client,
        )
        .fixture_client([InputConstraints], std::sync::Arc::new(UnconstrainedInput))
    }
    fn with_fixture_background(
        self,
        client: std::sync::Arc<dyn nekos_inference::types::StructuredClient>,
    ) -> Self {
        self.fixture_client(std::iter::once(PlanningTask::Background), client)
    }
    fn with_fixture_assessment(
        self,
        client: std::sync::Arc<dyn nekos_inference::types::StructuredClient>,
    ) -> Self {
        use nekos::components::planning::PlanningTask::*;
        self.fixture_client(
            PlanningTask::VARIANTS.iter().copied().filter(|task| {
                matches!(
                    task,
                    Persona | Events | Characterizations | Relationships | ComedyReview
                )
            }),
            client,
        )
    }
    fn with_fixture_persona(
        self,
        client: std::sync::Arc<dyn nekos_inference::types::StructuredClient>,
    ) -> Self {
        use nekos::components::planning::PlanningTask::*;
        self.fixture_client(
            PlanningTask::VARIANTS
                .iter()
                .copied()
                .filter(|task| matches!(task, Persona | Characterizations | Relationships)),
            client,
        )
    }
    fn with_fixture_creative(
        self,
        client: std::sync::Arc<dyn nekos_inference::types::StructuredClient>,
    ) -> Self {
        use nekos::components::planning::PlanningTask::*;
        self.fixture_client(
            PlanningTask::VARIANTS.iter().copied().filter(|task| {
                matches!(task, Coupling | Setups | Comedy | Payoff | ComedyRevision)
            }),
            client,
        )
    }
}
impl<W: nekos_inference::types::StructuredClient, C: nekos_inference::types::StructuredClient>
    PlanningFixture for nekos::orchestrator::Orchestrator<W, C, TestPlanningClient>
{
    fn fixture_client(
        mut self,
        tasks: impl IntoIterator<Item = PlanningTask>,
        client: std::sync::Arc<dyn nekos_inference::types::StructuredClient>,
    ) -> Self {
        for task in tasks {
            self = self.with_planning_client(task, TestPlanningClient(client.clone()));
        }
        self
    }
}

/// Load the explicitly selected full startup configuration for offline fixtures.
#[allow(dead_code)]
pub fn load_config(
    path: &std::path::Path,
    environment: &RuntimeFixture,
) -> nekos::config::Result<StartupFixture> {
    environment.load(path).map(StartupFixture::from)
}
/// Select a temporary component file explicitly; other components keep their declared sources.
#[allow(dead_code)]
pub fn config_with_source(
    field: &str,
    source: &str,
    base: &std::path::Path,
    environment: &RuntimeFixture,
) -> nekos::config::Result<StartupFixture> {
    let file = tempfile::NamedTempFile::new_in(base).unwrap();
    std::fs::write(file.path(), source).unwrap();
    let mut runtime: toml::Value = toml::from_str(include_str!("../../runtime.toml")).unwrap();
    runtime[field] = toml::Value::String(file.path().display().to_string());
    environment
        .parse(&toml::to_string(&runtime).unwrap())?
        .resolve(std::path::Path::new("runtime.toml"))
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
    pub options_client: nekos::config::ClientConfig,
    pub planning: std::collections::BTreeMap<PlanningTask, nekos::config::ClientConfig>,
}
#[allow(dead_code)]
impl StartupFixture {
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

struct UnconstrainedInput;
impl nekos_inference::types::StructuredClient for UnconstrainedInput {
    fn model_name(&self) -> &'static str {
        "unconstrained-input-fixture"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete(
        &self,
        request: nekos_inference::types::StructuredRequest,
    ) -> nekos_inference::BackendFuture<'_, nekos_inference::types::ModelOutput<serde_json::Value>>
    {
        Box::pin(async move {
            assert_eq!(request.name, PlanningTask::InputConstraints.label());
            Ok(nekos_inference::types::ModelOutput {
                value: serde_json::json!({"required_actors":[], "rejected_hook_ids":[], "events_block_new_reason":null, "relationships_block_new_reason":null}),
                usage: nekos_contracts::Usage::ZERO,
                metrics: nekos_inference::types::ModelMetrics::default(),
                input: None,
                context: (),
            })
        })
    }
}
struct UnusedPlanningClient;
impl nekos_inference::types::StructuredClient for UnusedPlanningClient {
    fn model_name(&self) -> &'static str {
        "unused-test-planning"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete(
        &self,
        request: nekos_inference::types::StructuredRequest,
    ) -> nekos_inference::BackendFuture<'_, nekos_inference::types::ModelOutput<serde_json::Value>>
    {
        Box::pin(async move {
            panic!(
                "planning fixture must explicitly bind invoked task {}",
                request.name
            )
        })
    }
}

#[allow(dead_code)]
fn unused_planning_clients() -> std::collections::BTreeMap<PlanningTask, TestPlanningClient> {
    PlanningTask::VARIANTS
        .iter()
        .copied()
        .map(|task| {
            (
                task,
                TestPlanningClient(std::sync::Arc::new(UnusedPlanningClient)),
            )
        })
        .collect()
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
