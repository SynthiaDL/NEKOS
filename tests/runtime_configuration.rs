mod common;

use common::StartupFixture;
use nekos::{
    components::{planning::PlanningTask, review::AuditId},
    orchestrator::{Clients, Orchestrator},
};
use nekos_inference::{
    BackendFuture,
    types::{ModelOutput, StructuredClient, StructuredRequest},
};
use nekos_storage::Storage;
use serde_json::Value;
use std::path::Path;
use strum::VariantArray;

#[derive(Clone)]
struct UncalledClient;
impl StructuredClient for UncalledClient {
    fn model_name(&self) -> &'static str {
        "gemini-4-neon-low"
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

fn settings(runtime_fixture: &common::RuntimeFixture) -> StartupFixture {
    common::load_config(Path::new("runtime.toml"), runtime_fixture).unwrap()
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
        expression_tasks: config
            .review
            .expression_tasks
            .iter()
            .filter(|t| t.enabled)
            .map(|t| {
                (
                    t.id.clone(),
                    Box::new(UncalledClient) as Box<dyn StructuredClient>,
                )
            })
            .collect(),
        repetition: config
            .review
            .repetition
            .enabled
            .then(|| Box::new(UncalledClient) as Box<dyn StructuredClient>),
        options: config
            .options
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
        config.options.check()?,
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
    let runtime_fixture = common::RuntimeFixture::new();
    let (_directory, storage) = storage().await;
    let mut config = settings(&runtime_fixture);
    config.review.expression_tasks = std::mem::take(&mut config.review.expression_tasks)
        .into_iter()
        .map(|task| {
            let mut task = task.into_unchecked();
            task.enabled = false;
            task.check().unwrap()
        })
        .collect();
    let complete = clients(&config);
    for task in [
        PlanningTask::Background,
        PlanningTask::Persona,
        PlanningTask::Comedy,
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
    let runtime_fixture = common::RuntimeFixture::new();
    let (_directory, storage) = storage().await;
    let config = settings(&runtime_fixture);
    let audit_id = config.review.audits[0].id.clone();
    let mut missing = clients(&config);
    missing.audits.remove(&audit_id);
    let error = assemble(storage.clone(), config.clone(), missing)
        .err()
        .unwrap();
    assert!(
        error
            .to_string()
            .contains(&format!("missing client for audits.{audit_id}"))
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
    let runtime_fixture = common::RuntimeFixture::new();
    let (_directory, storage) = storage().await;
    let mut config = settings(&runtime_fixture);
    let enabled_review_source =
        include_str!("../review.toml").replace("enabled = false", "enabled = true");
    config.review = nekos::components::review::config::file::ReviewConfigFile::parse(
        &enabled_review_source,
    )
    .unwrap()
    .resolve(std::path::Path::new("."))
    .unwrap()
    .into_unchecked();
    assert!(config.review.expression_tasks[0].enabled);
    for capability in ["argon_expression", "repetition"] {
        let mut bindings = clients(&config);
        if capability == "repetition" {
            bindings.repetition = None;
        } else {
            bindings.expression_tasks.remove(capability);
        }
        let error = assemble(storage.clone(), config.clone(), bindings)
            .err()
            .unwrap();
        assert!(error.to_string().contains(capability), "{error}");
    }
}

#[tokio::test]
async fn background_only_custom_assembly_requires_only_its_own_planning_client() {
    let runtime_fixture = common::RuntimeFixture::new();
    let (_directory, storage) = storage().await;
    let mut config = settings(&runtime_fixture);
    config.drama_designer = None;
    config.planner.as_mut().unwrap().relationships.enabled = false;
    config.review.expression_tasks = std::mem::take(&mut config.review.expression_tasks)
        .into_iter()
        .map(|task| {
            let mut task = task.into_unchecked();
            task.enabled = false;
            task.check().unwrap()
        })
        .collect();
    let bindings = clients(&config);
    assert_eq!(
        bindings.planning.keys().copied().collect::<Vec<_>>(),
        vec![PlanningTask::Background]
    );
    assert!(assemble(storage, config, bindings).is_ok());
}
