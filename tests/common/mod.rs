use nekos::components::planning::PlanningTask;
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

/// Test-only explicit reuse of one double across the exercised functions.
#[allow(dead_code)]
pub fn fixture_runtime<
    W: nekos::components::writing::client::WriterClient,
    C: nekos::components::review::client::CorrectorClient,
>(
    storage: nekos::storage::Storage,
    writer: W,
    corrector: C,
    prompts: nekos::config::StartupData,
) -> nekos::Result<nekos::orchestrator::Orchestrator<W, C>> {
    let writer = std::sync::Arc::new(writer);
    let corrector = std::sync::Arc::new(corrector);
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
        revision_continuity: corrector.clone(),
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
impl<
    W: nekos::components::writing::client::WriterClient,
    C: nekos::components::review::client::CorrectorClient,
> PlanningFixture for nekos::orchestrator::Orchestrator<W, C>
{
    fn fixture_client(
        mut self,
        tasks: impl IntoIterator<Item = PlanningTask>,
        client: std::sync::Arc<dyn nekos::inference::types::StructuredClient>,
    ) -> Self {
        for task in tasks {
            self = self.with_planning_client(task, client.clone());
        }
        self
    }
}

#[allow(dead_code)]
pub fn fixture_balance_runtime<
    W: nekos::components::writing::client::WriterClient,
    C: nekos::components::review::client::CorrectorClient
        + nekos::components::balance::client::BalanceClient
        + 'static,
>(
    storage: nekos::storage::Storage,
    writer: W,
    corrector: C,
    prompts: nekos::config::StartupData,
) -> nekos::Result<nekos::orchestrator::Orchestrator<W, C>> {
    let writer = std::sync::Arc::new(writer);
    let corrector = std::sync::Arc::new(corrector);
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
        revision_continuity: corrector.clone(),
        voice: None,
        balance: Some(corrector.clone()),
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
pub fn load_config(path: &std::path::Path) -> nekos::config::Result<nekos::config::StartupData> {
    nekos::config::RuntimeConfigFile::load(path).map(nekos::config::StartupConfig::into_data)
}
/// Select a temporary component file explicitly; other components keep their declared sources.
#[allow(dead_code)]
pub fn config_with_source(
    field: &str,
    source: &str,
    base: &std::path::Path,
) -> nekos::config::Result<nekos::config::StartupData> {
    let file = tempfile::NamedTempFile::new_in(base).unwrap();
    std::fs::write(file.path(), source).unwrap();
    let mut runtime: toml::Value = toml::from_str(include_str!("../../runtime.toml")).unwrap();
    runtime[field] = toml::Value::String(file.path().display().to_string());
    nekos::config::RuntimeConfigFile::parse(&toml::to_string(&runtime).unwrap())?
        .resolve(std::path::Path::new("runtime.toml"), |_| None)
        .map(nekos::config::StartupConfig::into_data)
}
