use super::TestPlanningClient;
use crate::common::checked_planning;
use nekos::components::planning::{PlanningTask, drama::DramaConfig};
use strum::VariantArray;

/// Workflow-only inputs for fake clients. No backend, database or logging settings.
#[derive(Clone)]
pub struct TurnFixture {
    pub catalog: std::sync::Arc<nekos::components::adv::Catalog>,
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
}

/// Test-only clones share response queues and observations across the exercised functions.
pub fn fixture_runtime<
    W: nekos_inference::types::StructuredClient + Clone,
    C: nekos_inference::types::StructuredClient + Clone,
>(
    storage: nekos_storage::Storage,
    writer: W,
    corrector: C,
    prompts: TurnFixture,
) -> nekos::Result<nekos::orchestrator::Orchestrator<W, C, TestPlanningClient>> {
    fixture_runtime_with_adv(storage, writer, corrector, prompts, None)
}

pub fn fixture_runtime_with_adv<
    W: nekos_inference::types::StructuredClient + Clone,
    C: nekos_inference::types::StructuredClient + Clone,
>(
    storage: nekos_storage::Storage,
    writer: W,
    corrector: C,
    prompts: TurnFixture,
    adv: Option<nekos::components::adv::Binding<Box<dyn nekos_inference::types::StructuredClient>>>,
) -> nekos::Result<nekos::orchestrator::Orchestrator<W, C, TestPlanningClient>> {
    let clients = nekos::orchestrator::Clients {
        catalog: prompts.catalog,
        adv,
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
                        | TurnAssessment
                )
            }),
            client,
        )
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
                matches!(task, Persona | Events | Characterizations | Relationships)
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

struct UnusedPlanningClient;
impl nekos_inference::types::StructuredClient for UnusedPlanningClient {
    fn cache_identity(&self) -> Option<String> {
        Some("fixture-unchanged-foreground".into())
    }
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
            if request.name == PlanningTask::Foreground.label() {
                return Ok(super::clients::output(
                    serde_json::json!({"entered":[],"exited":[]}),
                ));
            }
            panic!(
                "planning fixture must explicitly bind invoked task {}",
                request.name
            )
        })
    }
}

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

impl TurnFixture {
    pub(crate) fn edit_drama<R>(&mut self, edit: impl FnOnce(&mut DramaConfig) -> R) -> R {
        let mut data = self.drama_designer.take().unwrap().into_unchecked();
        let result = edit(&mut data);
        self.drama_designer = Some(
            data.check(&self.planner.as_ref().unwrap().characters)
                .unwrap(),
        );
        result
    }
}
