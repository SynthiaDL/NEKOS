use std::{collections::VecDeque, future::Future, sync::Mutex};

use nekos::{
    Error, Result,
    domain::{
        CompactionResult, PlannedDialogue, RenderedOption, RendererResult, ResolvedTurn,
        SimulatorResult, Usage,
    },
    model::{ModelClient, ModelOutput},
    orchestrator::Orchestrator,
    storage::Storage,
};

struct FakeModel {
    simulations: Mutex<VecDeque<Result<SimulatorResult>>>,
    renders: Mutex<VecDeque<Result<RendererResult>>>,
    compactions: Mutex<VecDeque<Result<CompactionResult>>>,
}

impl FakeModel {
    fn successful() -> Self {
        Self {
            simulations: Mutex::new(VecDeque::from([Ok(simulator(1, "The door opens."))])),
            renders: Mutex::new(VecDeque::from([Ok(renderer("The old door swings open."))])),
            compactions: Mutex::new(VecDeque::new()),
        }
    }
}

impl ModelClient for FakeModel {
    fn simulate(
        &self,
        _: &str,
        _: &str,
    ) -> impl Future<Output = Result<ModelOutput<SimulatorResult>>> + Send {
        std::future::ready(
            self.simulations
                .lock()
                .unwrap()
                .pop_front()
                .unwrap()
                .map(output),
        )
    }
    fn render(
        &self,
        _: &str,
        _: &str,
    ) -> impl Future<Output = Result<ModelOutput<RendererResult>>> + Send {
        std::future::ready(
            self.renders
                .lock()
                .unwrap()
                .pop_front()
                .unwrap()
                .map(output),
        )
    }
    fn compact(
        &self,
        _: &str,
        _: &str,
    ) -> impl Future<Output = Result<ModelOutput<CompactionResult>>> + Send {
        std::future::ready(
            self.compactions
                .lock()
                .unwrap()
                .pop_front()
                .unwrap()
                .map(output),
        )
    }
}

fn simulator(tick_advance: u64, event: &str) -> SimulatorResult {
    SimulatorResult {
        events: vec![event.into()],
        tick_advance,
        resolved_turn: ResolvedTurn {
            dialogue: vec![PlannedDialogue {
                speaker: "Mika".into(),
                meaning: "Mika acknowledges the opening door.".into(),
            }],
            narration: Some("The door opens.".into()),
            options: vec![nekos::domain::UserOption {
                intent: "Enter the room".into(),
            }],
        },
    }
}

fn renderer(narrative: &str) -> RendererResult {
    RendererResult {
        narrative: narrative.into(),
        options: vec![RenderedOption {
            label: "Step inside".into(),
            intent: "Enter the room".into(),
        }],
    }
}

fn output<T>(value: T) -> ModelOutput<T> {
    ModelOutput {
        value,
        usage: Usage {
            input_tokens: 10,
            output_tokens: 5,
            total_tokens: 15,
        },
    }
}

async fn database() -> (tempfile::TempDir, Storage) {
    let directory = tempfile::tempdir().unwrap();
    let storage = Storage::open(directory.path().join("world.sqlite3"))
        .await
        .unwrap();
    (directory, storage)
}

#[tokio::test]
async fn successful_turn_atomically_updates_both_archives_and_head() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("day-zero", "Mika is careful.")
        .await
        .unwrap();
    let runtime = Orchestrator::new(storage.clone(), FakeModel::successful(), usize::MAX, None);

    let completed = runtime
        .run_turn(&session.id, "Open the door", Some("request-1"))
        .await
        .unwrap();

    assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
    assert_eq!(storage.narratives(&session.id).await.unwrap().len(), 1);
    assert_eq!(
        storage
            .load_context(&session.id)
            .await
            .unwrap()
            .events
            .len(),
        1
    );
    let updated = storage.get_session(&session.id).await.unwrap();
    assert_eq!(
        updated.head_turn_id.as_deref(),
        Some(completed.turn_id.as_str())
    );
    assert_eq!(updated.in_world_tick, 1);
}

#[tokio::test]
async fn renderer_failure_commits_nothing() {
    let (_directory, storage) = database().await;
    let session = storage.create_session("day-zero", "").await.unwrap();
    let model = FakeModel {
        simulations: Mutex::new(VecDeque::from([Ok(simulator(1, "An event"))])),
        renders: Mutex::new(VecDeque::from([Err(Error::Incomplete("cut off".into()))])),
        compactions: Mutex::new(VecDeque::new()),
    };
    let runtime = Orchestrator::new(storage.clone(), model, usize::MAX, None);

    assert!(
        runtime
            .run_turn(&session.id, "Act", Some("request-failed"))
            .await
            .is_err()
    );
    assert!(storage.history(&session.id).await.unwrap().is_empty());
    assert!(storage.narratives(&session.id).await.unwrap().is_empty());
    assert_eq!(
        storage
            .get_session(&session.id)
            .await
            .unwrap()
            .in_world_tick,
        0
    );
}

#[tokio::test]
async fn duplicate_request_id_returns_existing_turn() {
    let (_directory, storage) = database().await;
    let session = storage.create_session("day-zero", "").await.unwrap();
    let runtime = Orchestrator::new(storage.clone(), FakeModel::successful(), usize::MAX, None);
    let first = runtime
        .run_turn(&session.id, "Act", Some("same-request"))
        .await
        .unwrap();
    let second = runtime
        .run_turn(&session.id, "ignored", Some("same-request"))
        .await
        .unwrap();
    assert_eq!(first, second);
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn fork_excludes_target_turn_and_inherits_previous_tick() {
    let (_directory, storage) = database().await;
    let session = storage.create_session("day-zero", "canon").await.unwrap();
    let model = FakeModel {
        simulations: Mutex::new(VecDeque::from([
            Ok(simulator(2, "First event")),
            Ok(simulator(3, "Wrong event")),
        ])),
        renders: Mutex::new(VecDeque::from([
            Ok(renderer("First")),
            Ok(renderer("Wrong")),
        ])),
        compactions: Mutex::new(VecDeque::new()),
    };
    let runtime = Orchestrator::new(storage.clone(), model, usize::MAX, None);
    runtime
        .run_turn(&session.id, "first", Some("one"))
        .await
        .unwrap();
    let wrong = runtime
        .run_turn(&session.id, "wrong", Some("two"))
        .await
        .unwrap();

    let fork = storage
        .fork_before(&session.id, &wrong.turn_id)
        .await
        .unwrap();
    let history = storage.history(&fork.id).await.unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(fork.in_world_tick, 2);
    let context = storage.load_context(&fork.id).await.unwrap();
    assert!(context.snapshot.contains("First event"));
    assert!(!context.snapshot.contains("Wrong event"));
}

#[tokio::test]
async fn debug_reads_do_not_create_turns() {
    let (_directory, storage) = database().await;
    let session = storage.create_session("day-zero", "canon").await.unwrap();
    let _ = storage.load_context(&session.id).await.unwrap();
    let _ = storage.history(&session.id).await.unwrap();
    let _ = storage.narratives(&session.id).await.unwrap();
    assert!(storage.history(&session.id).await.unwrap().is_empty());
}
