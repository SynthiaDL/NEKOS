mod common;

use common::StartupFixture;
use nekos::{
    components::{planning::PlanningTask, review::AuditId},
    inference::{
        BackendFuture,
        types::{ModelOutput, StructuredClient, StructuredRequest},
    },
    orchestrator::{Clients, Orchestrator},
    storage::Storage,
};
use serde_json::Value;
use std::path::Path;
use strum::VariantArray;

#[derive(Clone)]
struct UncalledClient;
impl StructuredClient for UncalledClient {
    fn model_name(&self) -> &'static str {
        "configuration-boundary-test"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete(&self, _: StructuredRequest) -> BackendFuture<'_, ModelOutput<Value>> {
        panic!("configuration assembly must not invoke a model")
    }
}

type Runtime = Orchestrator<UncalledClient, UncalledClient, UncalledClient>;
type Bindings = Clients<UncalledClient, UncalledClient, UncalledClient>;

fn settings() -> StartupFixture {
    common::load_config(Path::new("runtime.toml")).unwrap()
}

fn clients(config: &StartupFixture) -> Bindings {
    Clients {
        draft: UncalledClient,
        revision: UncalledClient,
        audits: config
            .review
            .audits
            .iter()
            .map(|audit| (audit.id.clone(), UncalledClient))
            .collect(),
        verification: UncalledClient,
        revision_continuity: UncalledClient,
        expression_frequency: config
            .review
            .expression_frequency
            .policy
            .as_ref()
            .map(|_| Box::new(UncalledClient) as Box<dyn StructuredClient>),
        expression_style: config
            .review
            .expression_style
            .monitoring
            .as_ref()
            .map(|_| Box::new(UncalledClient) as Box<dyn StructuredClient>),
        repetition: config
            .review
            .repetition
            .enabled
            .then(|| Box::new(UncalledClient) as Box<dyn StructuredClient>),
        planning: PlanningTask::VARIANTS
            .iter()
            .copied()
            .filter(|task| config.planning_enabled(*task))
            .map(|task| (task, UncalledClient))
            .collect(),
    }
}

fn assemble(
    storage: Storage,
    config: StartupFixture,
    bindings: Bindings,
) -> nekos::Result<Runtime> {
    Orchestrator::new(
        storage,
        bindings,
        config.workflow.check()?,
        common::checked_planning(config.planner, config.drama_designer)?,
        config.writer.check()?,
        config.revision_writer.check()?,
        config.review.check()?,
    )
}

async fn storage() -> (tempfile::TempDir, Storage) {
    let directory = tempfile::tempdir().unwrap();
    let storage = Storage::open(directory.path().join("configuration.sqlite3"))
        .await
        .unwrap();
    (directory, storage)
}

#[tokio::test]
async fn every_enabled_planning_client_is_required_at_custom_assembly() {
    let (_directory, storage) = storage().await;
    let mut config = settings();
    config.review.expression_frequency.policy = None;
    config.review.expression_style.monitoring = None;
    let complete = clients(&config);
    for task in [
        PlanningTask::Background,
        PlanningTask::Persona,
        PlanningTask::Opening,
        PlanningTask::Payoff,
    ] {
        assert!(
            complete.planning.contains_key(&task),
            "fixture must enable {task:?}"
        );
    }
    assert!(assemble(storage.clone(), config.clone(), complete).is_ok());
    // This includes tasks whose first use can be deferred until a later turn.
    for &task in PlanningTask::VARIANTS {
        if config.planning_enabled(task) {
            let mut bindings = clients(&config);
            bindings.planning.remove(&task);
            let error = assemble(storage.clone(), config.clone(), bindings)
                .err()
                .unwrap();
            assert!(
                error
                    .to_string()
                    .contains(&format!("planning.{}", task.configuration_key())),
                "{task:?}: {error}"
            );
        }
    }
}

#[tokio::test]
async fn custom_assembly_requires_exact_audit_bindings() {
    let (_directory, storage) = storage().await;
    let config = settings();
    let audit_id = config.review.audits[0].id.clone();
    let mut missing = clients(&config);
    missing.audits.remove(&audit_id);
    let error = assemble(storage.clone(), config.clone(), missing)
        .err()
        .unwrap();
    assert!(
        error
            .to_string()
            .contains(&format!("missing client for audit {audit_id}"))
    );

    let unknown_id = AuditId::new("unconfigured-audit").unwrap();
    let mut unknown = clients(&config);
    unknown.audits.insert(unknown_id.clone(), UncalledClient);
    let error = assemble(storage, config, unknown).err().unwrap();
    assert!(
        error
            .to_string()
            .contains(&format!("unknown audit client audits.{unknown_id}"))
    );
}

#[tokio::test]
async fn enabled_recognition_capabilities_require_clients_at_custom_assembly() {
    let (_directory, storage) = storage().await;
    let config = settings();
    assert!(config.review.expression_frequency.policy.is_some());
    assert!(config.review.expression_style.monitoring.is_some());
    for capability in ["ExpressionFrequency", "ExpressionStyle", "repetition"] {
        let mut bindings = clients(&config);
        match capability {
            "ExpressionFrequency" => bindings.expression_frequency = None,
            "ExpressionStyle" => bindings.expression_style = None,
            "repetition" => bindings.repetition = None,
            _ => unreachable!(),
        }
        let error = assemble(storage.clone(), config.clone(), bindings)
            .err()
            .unwrap();
        assert!(
            error
                .to_string()
                .contains(&format!("enabled {capability} requires its own client"))
        );
    }
}

#[tokio::test]
async fn background_only_custom_assembly_requires_only_its_own_planning_client() {
    let (_directory, storage) = storage().await;
    let mut config = settings();
    config.drama_designer = None;
    config.review.expression_frequency.policy = None;
    config.review.expression_style.monitoring = None;
    let bindings = clients(&config);
    assert_eq!(
        bindings.planning.keys().copied().collect::<Vec<_>>(),
        vec![PlanningTask::Background]
    );
    assert!(assemble(storage, config, bindings).is_ok());
}
