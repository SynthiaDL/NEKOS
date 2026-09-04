use std::{
    collections::VecDeque,
    future::Future,
    sync::{Arc, Mutex},
};

use tokio::sync::Barrier;

use nekos::{
    Error, Result,
    model_client::{ModelClient, ModelOutput},
    orchestrator::Orchestrator,
    runtime_types::{RenderedOption, RendererResult, SimulatorResult, Usage, UserOption},
    scene_file::SceneFile,
    storage::Storage,
};

struct FakeModel {
    simulations: Mutex<VecDeque<Result<SimulatorResult>>>,
    renders: Mutex<VecDeque<Result<RendererResult>>>,
}

#[derive(Clone)]
struct ConcurrentModel {
    ready: Arc<Barrier>,
}

impl ModelClient for ConcurrentModel {
    fn simulate(
        &self,
        _: &str,
        _: &str,
    ) -> impl Future<Output = Result<ModelOutput<SimulatorResult>>> + Send {
        let ready = self.ready.clone();
        async move {
            ready.wait().await;
            Ok(output(simulator(1)))
        }
    }

    fn render(
        &self,
        _: &str,
        _: &str,
    ) -> impl Future<Output = Result<ModelOutput<RendererResult>>> + Send {
        std::future::ready(Ok(output(renderer("巧克力：主人，欢迎回来！"))))
    }
}

impl FakeModel {
    fn new(simulations: Vec<SimulatorResult>) -> Self {
        let renders = simulations
            .iter()
            .map(|_| Ok(renderer("巧克力：主人，欢迎回来！")))
            .collect();
        Self {
            simulations: Mutex::new(simulations.into_iter().map(Ok).collect()),
            renders: Mutex::new(renders),
        }
    }

    fn successful() -> Self {
        Self::new(vec![simulator(1)])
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
}

fn simulator(elapsed_minutes: u32) -> SimulatorResult {
    SimulatorResult {
        elapsed_minutes,
        narrative: "巧克力：主人，欢迎回来！".into(),
        options: vec![UserOption {
            input: "嘉祥：我回来了。".into(),
        }],
    }
}

fn renderer(narrative: &str) -> RendererResult {
    RendererResult {
        narrative: narrative.into(),
        options: vec![RenderedOption {
            label: "回应巧克力".into(),
            input: "嘉祥：我回来了。".into(),
        }],
    }
}

fn output<T>(value: T) -> ModelOutput<T> {
    ModelOutput {
        value,
        usage: Usage {
            input_tokens: 10,
            cached_input_tokens: 0,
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

fn bakery_scene() -> SceneFile {
    SceneFile {
        version: 1,
        id: "bakery-noon".into(),
        title: "Bakery Noon".into(),
        character_canon: "巧克力很活泼。".into(),
        current_time: "2026-09-03T12:00:00+09:00".into(),
        context: "### 时间：2026-09-03T12:00:00+09:00\n\n世界：嘉祥回到店里。".into(),
    }
}

#[tokio::test]
async fn invariant_successful_turn_atomically_commits_timestamped_transcript_and_last_turn() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "canon", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(storage.clone(), FakeModel::successful(), "style".into())
        .with_renderer_enabled(false);

    let turn = runtime
        .run_turn(&session.id, "嘉祥：巧克力，我回来了。", Some("request-1"))
        .await
        .unwrap();
    let context = storage.load_context(&session.id).await.unwrap();

    assert_eq!(turn.end_time, "2026-09-03T12:01:00+09:00");
    assert_eq!(context.current_time, turn.end_time);
    assert_eq!(context.transcript.len(), 1);
    assert_eq!(
        context.transcript[0].turn.user_input,
        "嘉祥：巧克力，我回来了。"
    );
    assert_eq!(context.transcript[0].narrative, "巧克力：主人，欢迎回来！");
    assert_eq!(
        context.session.last_turn_id.as_deref(),
        Some(turn.turn_id.as_str())
    );
}

#[tokio::test]
async fn invariant_request_id_is_idempotent_and_committed_once() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(storage.clone(), FakeModel::successful(), "style".into())
        .with_renderer_enabled(false);
    let first = runtime
        .run_turn(&session.id, "hello", Some("same-request"))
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
async fn invariant_renderer_failure_commits_no_turn_state() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let model = FakeModel {
        simulations: Mutex::new(VecDeque::from([Ok(simulator(1))])),
        renders: Mutex::new(VecDeque::from([Err(Error::InvalidModelOutput(
            "renderer failed".into(),
        ))])),
    };
    let runtime = Orchestrator::new(storage.clone(), model, "style".into());
    assert!(runtime.run_turn(&session.id, "hello", None).await.is_err());
    assert!(storage.history(&session.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn invariant_concurrent_turns_from_same_parent_cannot_both_commit() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let model = ConcurrentModel {
        ready: Arc::new(Barrier::new(2)),
    };
    let first = Orchestrator::new(storage.clone(), model.clone(), "style".into())
        .with_renderer_enabled(false);
    let second =
        Orchestrator::new(storage.clone(), model, "style".into()).with_renderer_enabled(false);
    let (left, right) = tokio::join!(
        first.run_turn(&session.id, "left", Some("concurrent-left")),
        second.run_turn(&session.id, "right", Some("concurrent-right"))
    );
    assert_ne!(left.is_ok(), right.is_ok());
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn invariant_fork_excludes_target_turn_and_inherits_transcript_boundary() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "canon", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeModel::new(vec![simulator(2), simulator(3)]),
        "style".into(),
    )
    .with_renderer_enabled(false);
    let first = runtime
        .run_turn(&session.id, "first", Some("fork-first"))
        .await
        .unwrap();
    let second = runtime
        .run_turn(&session.id, "second", Some("fork-second"))
        .await
        .unwrap();

    let fork = storage
        .fork_before(&session.id, &second.turn_id)
        .await
        .unwrap();
    let context = storage.load_context(&fork.id).await.unwrap();
    assert_eq!(fork.player_character, "嘉祥");
    assert_eq!(fork.last_turn_id.as_deref(), Some(first.turn_id.as_str()));
    assert_eq!(context.transcript.len(), 1);
    assert_eq!(context.current_time, first.end_time);
    assert_eq!(context.character_canon, "canon");
}

#[tokio::test]
async fn invariant_fork_before_first_turn_has_empty_transcript_and_initial_time() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(storage.clone(), FakeModel::successful(), "style".into())
        .with_renderer_enabled(false);
    let first = runtime.run_turn(&session.id, "first", None).await.unwrap();
    let fork = storage
        .fork_before(&session.id, &first.turn_id)
        .await
        .unwrap();
    let context = storage.load_context(&fork.id).await.unwrap();
    assert!(context.transcript.is_empty());
    assert_eq!(context.current_time, "2026-09-03T12:00:00+09:00");
}

#[tokio::test]
async fn invariant_history_search_is_substring_based_and_confined_to_turn_chain() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = Orchestrator::new(storage.clone(), FakeModel::successful(), "style".into())
        .with_renderer_enabled(false);
    let turn = runtime
        .run_turn(&session.id, "嘉祥拿起钥匙。", None)
        .await
        .unwrap();
    assert_eq!(
        storage
            .search_history(&session.id, "钥匙")
            .await
            .unwrap()
            .len(),
        1
    );
    let fork = storage
        .fork_before(&session.id, &turn.turn_id)
        .await
        .unwrap();
    assert!(
        storage
            .search_history(&fork.id, "钥匙")
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn invariant_scene_supplies_context_canon_and_current_time_without_synthetic_turn() {
    let (_directory, storage) = database().await;
    storage.import_scene(bakery_scene()).await.unwrap();
    assert!(storage.import_scene(bakery_scene()).await.is_err());
    let session = storage
        .create_session_from_scene("bakery-noon", "嘉祥")
        .await
        .unwrap();
    let context = storage.load_context(&session.id).await.unwrap();
    assert_eq!(context.current_time, "2026-09-03T12:00:00+09:00");
    assert!(context.scene_context.contains("嘉祥回到店里"));
    assert_eq!(context.character_canon, "巧克力很活泼。");
    assert!(context.transcript.is_empty());
}

#[tokio::test]
async fn invariant_session_requires_and_persists_player_controlled_character() {
    let (_directory, storage) = database().await;
    assert!(
        storage
            .create_session("2026-09-03T12:00:00+09:00", "", "")
            .await
            .is_err()
    );
    let session = storage
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    assert_eq!(
        storage
            .get_session(&session.id)
            .await
            .unwrap()
            .player_character,
        "嘉祥"
    );
}
