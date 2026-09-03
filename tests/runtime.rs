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
    runtime_types::{
        CompactionResult, PresentationBeat, RenderedOption, RendererResult, ResolvedTurn,
        SimulatorResult, TimelineEntry, Usage,
    },
    storage::Storage,
};

struct FakeModel {
    simulations: Mutex<VecDeque<Result<SimulatorResult>>>,
    renders: Mutex<VecDeque<Result<RendererResult>>>,
    compactions: Mutex<VecDeque<Result<CompactionResult>>>,
}

#[derive(Clone)]
struct ConcurrentModel {
    simulations_ready: Arc<Barrier>,
}

impl ModelClient for ConcurrentModel {
    fn simulate(
        &self,
        _: &str,
        _: &str,
    ) -> impl Future<Output = Result<ModelOutput<SimulatorResult>>> + Send {
        let barrier = self.simulations_ready.clone();
        async move {
            barrier.wait().await;
            Ok(output(simulator(
                "2026-09-03T08:01:00Z",
                "A concurrent action resolves.",
            )))
        }
    }

    fn render(
        &self,
        _: &str,
        _: &str,
    ) -> impl Future<Output = Result<ModelOutput<RendererResult>>> + Send {
        std::future::ready(Ok(output(renderer("A concurrent action resolves."))))
    }

    fn compact(
        &self,
        _: &str,
        _: &str,
    ) -> impl Future<Output = Result<ModelOutput<CompactionResult>>> + Send {
        std::future::ready(Ok(output(CompactionResult {
            state: "compacted".into(),
        })))
    }
}

impl FakeModel {
    fn successful() -> Self {
        Self {
            simulations: Mutex::new(VecDeque::from([Ok(simulator(
                "2026-09-03T08:01:00Z",
                "The door opens.",
            ))])),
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

fn simulator(end_time: &str, event: &str) -> SimulatorResult {
    SimulatorResult {
        timeline: vec![
            TimelineEntry::Time {
                value: end_time.into(),
            },
            TimelineEntry::Event { text: event.into() },
        ],
        resolved_turn: ResolvedTurn {
            beats: vec![
                PresentationBeat::Narration {
                    meaning: "The door opens.".into(),
                },
                PresentationBeat::Action {
                    actor: "Mika".into(),
                    meaning: "Mika steps into the doorway.".into(),
                },
                PresentationBeat::Dialogue {
                    speaker: "Mika".into(),
                    meaning: "Mika acknowledges the opening door.".into(),
                },
            ],
            options: vec![nekos::runtime_types::UserOption {
                input: "Mika: I'll go first.\n*Mika enters the room.*".into(),
            }],
        },
    }
}

fn renderer(narrative: &str) -> RendererResult {
    RendererResult {
        narrative: narrative.into(),
        options: vec![RenderedOption {
            label: "Step inside".into(),
            input: "Mika: I'll go first.\n*Mika enters the room.*".into(),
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

#[tokio::test]
async fn invariant_successful_turn_atomically_commits_archives_time_and_last_turn() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T08:00:00Z", "Mika is careful.")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeModel::successful(),
        usize::MAX,
        "test style".into(),
    );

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
            .timeline
            .len(),
        2
    );
    let updated = storage.get_session(&session.id).await.unwrap();
    assert_eq!(
        updated.last_turn_id.as_deref(),
        Some(completed.turn_id.as_str())
    );
    assert_eq!(
        storage
            .load_context(&session.id)
            .await
            .unwrap()
            .current_time,
        "2026-09-03T08:01:00Z"
    );
}

#[tokio::test]
async fn invariant_renderer_failure_commits_no_turn_state() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T08:00:00Z", "")
        .await
        .unwrap();
    let model = FakeModel {
        simulations: Mutex::new(VecDeque::from([Ok(simulator(
            "2026-09-03T08:01:00Z",
            "An event",
        ))])),
        renders: Mutex::new(VecDeque::from([Err(Error::Incomplete("cut off".into()))])),
        compactions: Mutex::new(VecDeque::new()),
    };
    let runtime = Orchestrator::new(storage.clone(), model, usize::MAX, "test style".into());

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
            .load_context(&session.id)
            .await
            .unwrap()
            .current_time,
        "2026-09-03T08:00:00Z"
    );
}

#[tokio::test]
async fn invariant_request_id_is_idempotent_and_committed_once() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T08:00:00Z", "")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeModel::successful(),
        usize::MAX,
        "test style".into(),
    );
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
async fn invariant_fork_excludes_target_turn_and_inherits_boundary_state_and_time() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T08:00:00Z", "canon")
        .await
        .unwrap();
    let model = FakeModel {
        simulations: Mutex::new(VecDeque::from([
            Ok(simulator("2026-09-03T08:02:00Z", "First event")),
            Ok(simulator("2026-09-03T08:05:00Z", "Wrong event")),
        ])),
        renders: Mutex::new(VecDeque::from([
            Ok(renderer("First")),
            Ok(renderer("Wrong")),
        ])),
        compactions: Mutex::new(VecDeque::new()),
    };
    let runtime = Orchestrator::new(storage.clone(), model, usize::MAX, "test style".into());
    let first = runtime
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
    assert_eq!(
        fork.parent_session_last_turn_id.as_deref(),
        Some(first.turn_id.as_str())
    );
    let context = storage.load_context(&fork.id).await.unwrap();
    assert_eq!(context.current_time, "2026-09-03T08:02:00Z");
    assert!(context.compacted_state.contains("First event"));
    assert!(!context.compacted_state.contains("Wrong event"));
}

#[tokio::test]
async fn invariant_fork_before_first_turn_has_empty_history_and_initial_time() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T08:00:00Z", "canon")
        .await
        .unwrap();
    let runtime = Orchestrator::new(
        storage.clone(),
        FakeModel::successful(),
        usize::MAX,
        "test style".into(),
    );
    let first = runtime
        .run_turn(&session.id, "first", Some("fork-first"))
        .await
        .unwrap();

    let fork = storage
        .fork_before(&session.id, &first.turn_id)
        .await
        .unwrap();
    let context = storage.load_context(&fork.id).await.unwrap();
    assert_eq!(context.current_time, "2026-09-03T08:00:00Z");
    assert!(context.session.last_turn_id.is_none());
    assert!(context.session.parent_session_last_turn_id.is_none());
}

#[tokio::test]
async fn invariant_debug_reads_do_not_mutate_history() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T08:00:00Z", "canon")
        .await
        .unwrap();
    let _ = storage.load_context(&session.id).await.unwrap();
    let _ = storage.history(&session.id).await.unwrap();
    let _ = storage.narratives(&session.id).await.unwrap();
    assert!(storage.history(&session.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn invariant_history_search_is_substring_based_and_confined_to_turn_chain() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T08:00:00Z", "canon")
        .await
        .unwrap();
    let model = FakeModel {
        simulations: Mutex::new(VecDeque::from([
            Ok(simulator("2026-09-03T08:01:00Z", "香草把钥匙放在桌上。")),
            Ok(simulator("2026-09-03T08:02:00Z", "桂拿走了钥匙。")),
        ])),
        renders: Mutex::new(VecDeque::from([
            Ok(renderer("First")),
            Ok(renderer("Second")),
        ])),
        compactions: Mutex::new(VecDeque::new()),
    };
    let runtime = Orchestrator::new(storage.clone(), model, usize::MAX, "test style".into());
    runtime
        .run_turn(&session.id, "first", Some("search-one"))
        .await
        .unwrap();
    let second = runtime
        .run_turn(&session.id, "second", Some("search-two"))
        .await
        .unwrap();

    let matches = storage
        .search_simulator_history(&session.id, "钥匙")
        .await
        .unwrap();
    assert_eq!(matches.len(), 2);
    assert!(
        storage
            .search_simulator_history(&session.id, "放在桌上")
            .await
            .unwrap()
            .iter()
            .all(|event| event.text.contains("香草"))
    );

    let fork = storage
        .fork_before(&session.id, &second.turn_id)
        .await
        .unwrap();
    let fork_matches = storage
        .search_simulator_history(&fork.id, "钥匙")
        .await
        .unwrap();
    assert_eq!(fork_matches.len(), 1);
    assert!(fork_matches[0].text.contains("香草"));
}

#[tokio::test]
async fn invariant_empty_timeline_inherits_previous_end_time() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T08:00:00Z", "")
        .await
        .unwrap();
    let mut result = simulator("2026-09-03T08:01:00Z", "unused");
    result.timeline.clear();
    let model = FakeModel {
        simulations: Mutex::new(VecDeque::from([Ok(result)])),
        renders: Mutex::new(VecDeque::from([Ok(renderer("No time passes."))])),
        compactions: Mutex::new(VecDeque::new()),
    };
    let runtime = Orchestrator::new(storage.clone(), model, usize::MAX, "test style".into());

    let turn = runtime
        .run_turn(&session.id, "wait", Some("empty-timeline"))
        .await
        .unwrap();

    assert_eq!(turn.end_time, "2026-09-03T08:00:00Z");
    assert!(
        storage
            .load_context(&session.id)
            .await
            .unwrap()
            .timeline
            .is_empty()
    );
}

#[tokio::test]
async fn invariant_timeline_order_and_entry_kinds_survive_storage_round_trip() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T08:00:00Z", "")
        .await
        .unwrap();
    let mut result = simulator("2026-09-03T08:01:00Z", "unused");
    result.timeline = vec![
        TimelineEntry::Event {
            text: "The kettle starts heating.".into(),
        },
        TimelineEntry::Time {
            value: "2026-09-03T08:03:00Z".into(),
        },
        TimelineEntry::Event {
            text: "The water boils.".into(),
        },
        TimelineEntry::Time {
            value: "2026-09-03T08:05:00Z".into(),
        },
    ];
    let model = FakeModel {
        simulations: Mutex::new(VecDeque::from([Ok(result)])),
        renders: Mutex::new(VecDeque::from([Ok(renderer("Tea is prepared."))])),
        compactions: Mutex::new(VecDeque::new()),
    };
    let runtime = Orchestrator::new(storage.clone(), model, usize::MAX, "test style".into());

    let turn = runtime
        .run_turn(&session.id, "make tea", Some("timeline-round-trip"))
        .await
        .unwrap();
    let context = storage.load_context(&session.id).await.unwrap();

    assert_eq!(turn.end_time, "2026-09-03T08:05:00Z");
    assert_eq!(context.current_time, turn.end_time);
    assert_eq!(
        context
            .timeline
            .iter()
            .map(|entry| entry.entry.clone())
            .collect::<Vec<_>>(),
        vec![
            TimelineEntry::Event {
                text: "The kettle starts heating.".into(),
            },
            TimelineEntry::Time {
                value: "2026-09-03T08:03:00Z".into(),
            },
            TimelineEntry::Event {
                text: "The water boils.".into(),
            },
            TimelineEntry::Time {
                value: "2026-09-03T08:05:00Z".into(),
            },
        ]
    );
}

#[tokio::test]
async fn invariant_invalid_or_backward_timeline_time_commits_no_turn_state() {
    for (request_id, time) in [
        ("invalid-time", "not-a-time"),
        ("backward-time", "2026-09-03T07:59:00Z"),
    ] {
        let (_directory, storage) = database().await;
        let session = storage
            .create_session("2026-09-03T08:00:00Z", "")
            .await
            .unwrap();
        let model = FakeModel {
            simulations: Mutex::new(VecDeque::from([Ok(simulator(time, "An event"))])),
            renders: Mutex::new(VecDeque::new()),
            compactions: Mutex::new(VecDeque::new()),
        };
        let runtime = Orchestrator::new(storage.clone(), model, usize::MAX, "test style".into());

        assert!(
            runtime
                .run_turn(&session.id, "act", Some(request_id))
                .await
                .is_err()
        );
        assert!(storage.history(&session.id).await.unwrap().is_empty());
        assert!(storage.narratives(&session.id).await.unwrap().is_empty());
        assert_eq!(
            storage
                .load_context(&session.id)
                .await
                .unwrap()
                .current_time,
            "2026-09-03T08:00:00Z"
        );
    }
}

#[tokio::test]
async fn invariant_concurrent_turns_from_same_parent_cannot_both_commit() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T08:00:00Z", "")
        .await
        .unwrap();
    let model = ConcurrentModel {
        simulations_ready: Arc::new(Barrier::new(2)),
    };
    let first_runtime = Orchestrator::new(
        storage.clone(),
        model.clone(),
        usize::MAX,
        "test style".into(),
    );
    let second_runtime = Orchestrator::new(storage.clone(), model, usize::MAX, "test style".into());

    let (first, second) = tokio::join!(
        first_runtime.run_turn(&session.id, "first", Some("concurrent-first")),
        second_runtime.run_turn(&session.id, "second", Some("concurrent-second")),
    );

    assert_ne!(first.is_ok(), second.is_ok());
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
    assert_eq!(storage.narratives(&session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn invariant_compaction_preserves_archives_and_keeps_only_post_boundary_timeline() {
    let (_directory, storage) = database().await;
    let session = storage
        .create_session("2026-09-03T08:00:00Z", "canon")
        .await
        .unwrap();
    let model = FakeModel {
        simulations: Mutex::new(VecDeque::from([
            Ok(simulator("2026-09-03T08:01:00Z", "First event")),
            Ok(simulator("2026-09-03T08:02:00Z", "Second event")),
        ])),
        renders: Mutex::new(VecDeque::from([
            Ok(renderer("First narrative")),
            Ok(renderer("Second narrative")),
        ])),
        compactions: Mutex::new(VecDeque::from([Ok(CompactionResult {
            state: "First event is reflected in current state.".into(),
        })])),
    };
    let runtime = Orchestrator::new(storage.clone(), model, 0, "test style".into());
    let first = runtime
        .run_turn(&session.id, "first", Some("compact-first"))
        .await
        .unwrap();
    runtime
        .run_turn(&session.id, "second", Some("compact-second"))
        .await
        .unwrap();

    let context = storage.load_context(&session.id).await.unwrap();
    assert_eq!(
        context.compacted_through_turn_id.as_deref(),
        Some(first.turn_id.as_str())
    );
    assert_eq!(context.compacted_state_time, "2026-09-03T08:01:00Z");
    assert!(context.compacted_state.contains("First event"));
    assert_eq!(context.timeline.len(), 2);
    assert!(matches!(
        &context.timeline[1].entry,
        TimelineEntry::Event { text } if text == "Second event"
    ));
    assert_eq!(context.current_time, "2026-09-03T08:02:00Z");
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 2);
    assert_eq!(storage.narratives(&session.id).await.unwrap().len(), 2);
}
