use nekos::inference::{ContextKind, LogicalContext, types::ModelContent};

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
    W: nekos::components::review::client::WriterClient,
    C: nekos::components::review::client::CorrectorClient,
>(
    storage: nekos::storage::Storage,
    writer: W,
    corrector: C,
    prompts: nekos::prompt_config::PromptConfig,
) -> nekos::Result<nekos::orchestrator::Orchestrator<W, C>> {
    let writer = std::sync::Arc::new(writer);
    let corrector = std::sync::Arc::new(corrector);
    let clients = nekos::orchestrator::Clients {
        draft: writer.clone(),
        revision: writer,
        audits: prompts
            .corrector
            .audits
            .iter()
            .map(|a| (a.name.clone(), corrector.clone()))
            .collect(),
        verification: corrector.clone(),
        revision_continuity: corrector.clone(),
        voice: Some(corrector.clone()),
        balance: Some(corrector),
        planning: Default::default(),
    };
    nekos::orchestrator::Orchestrator::new(storage, clients, prompts)
}
#[allow(dead_code)]
pub trait PlanningFixture: Sized {
    fn fixture_client(
        self,
        tasks: &[nekos::components::planning::PlanningTask],
        client: std::sync::Arc<dyn nekos::inference::types::StructuredClient>,
    ) -> Self;
    fn with_fixture_recognition(
        self,
        client: std::sync::Arc<dyn nekos::inference::types::StructuredClient>,
    ) -> Self {
        use nekos::components::planning::PlanningTask::*;
        self.fixture_client(
            &[
                Background,
                Persona,
                Interaction,
                Events,
                Metrics,
                Characterizations,
                OpeningReview,
            ],
            client,
        )
    }
    fn with_fixture_background(
        self,
        client: std::sync::Arc<dyn nekos::inference::types::StructuredClient>,
    ) -> Self {
        self.fixture_client(
            &[nekos::components::planning::PlanningTask::Background],
            client,
        )
    }
    fn with_fixture_assessment(
        self,
        client: std::sync::Arc<dyn nekos::inference::types::StructuredClient>,
    ) -> Self {
        use nekos::components::planning::PlanningTask::*;
        self.fixture_client(
            &[Persona, Events, Metrics, Characterizations, OpeningReview],
            client,
        )
    }
    fn with_fixture_persona(
        self,
        client: std::sync::Arc<dyn nekos::inference::types::StructuredClient>,
    ) -> Self {
        use nekos::components::planning::PlanningTask::*;
        self.fixture_client(&[Persona, Metrics, Characterizations], client)
    }
    fn with_fixture_creative(
        self,
        client: std::sync::Arc<dyn nekos::inference::types::StructuredClient>,
    ) -> Self {
        use nekos::components::planning::PlanningTask::*;
        self.fixture_client(
            &[Coupling, Setups, Opening, Payoff, OpeningRevision],
            client,
        )
    }
}
impl<
    W: nekos::components::review::client::WriterClient,
    C: nekos::components::review::client::CorrectorClient,
> PlanningFixture for nekos::orchestrator::Orchestrator<W, C>
{
    fn fixture_client(
        mut self,
        tasks: &[nekos::components::planning::PlanningTask],
        client: std::sync::Arc<dyn nekos::inference::types::StructuredClient>,
    ) -> Self {
        for task in tasks {
            self = self.with_planning_client(*task, client.clone());
        }
        self
    }
}
