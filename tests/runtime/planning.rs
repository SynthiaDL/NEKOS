use super::support::{
    EndpointClient, FakeReviewClient, FakeWriter, background_prompts, database, endpoint_prompts,
    warmup_drama,
};
use crate::common::{PlanningFixture, fixture_runtime};
use nekos::components::context::persistence::load_context;
use nekos::components::error::Error as ComponentError;
use nekos::components::planning::persistence::planning_state;
use nekos::components::sessions::create_session;
use nekos_inference::types::ModelOutput;
use std::{future::Future, sync::Arc};
use tokio::sync::Barrier;

#[tokio::test]
async fn schema_errors_use_the_same_bounded_repair_path() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let planner = EndpointClient {
        malformed: true,
        ..Default::default()
    };
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        endpoint_prompts(&runtime_fixture),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()));
    runtime
        .run_turn(&session.id, "", &uuid::Uuid::now_v7().to_string())
        .await
        .unwrap();
    assert_eq!(planner.calls.lock().unwrap().len(), 8);
    let stages = storage
        .stages(&storage.attempts(&session.id).await.unwrap()[0].id)
        .await
        .unwrap();
    assert!(
        stages
            .iter()
            .any(|s| s.stage == "background_update_validation_error"
                && s.output.contains("schema mismatch"))
    );
}

#[tokio::test]
async fn exhausted_endpoint_repairs_commit_no_world_or_writer_state() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let before = planning_state(&storage, &session.boundary()).await.unwrap();
    let planner = EndpointClient {
        invalid: true,
        persistent_invalid: true,
        ..Default::default()
    };
    let writer = FakeWriter::successful(1);
    let generated = writer.writes.clone();
    let runtime = fixture_runtime(
        storage.clone(),
        writer,
        FakeReviewClient::passing(1),
        endpoint_prompts(&runtime_fixture),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()));
    assert!(
        runtime
            .run_turn(&session.id, "", &uuid::Uuid::now_v7().to_string())
            .await
            .is_err()
    );
    assert_eq!(planner.calls.lock().unwrap().len(), 6);
    assert!(generated.lock().unwrap().is_empty());
    assert_eq!(
        planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
            .await
            .unwrap(),
        before
    );
    assert!(storage.history(&session.id).await.unwrap().is_empty());
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    assert_eq!(attempt.status.as_str(), "failed");
    assert_eq!(
        storage
            .stages(&attempt.id)
            .await
            .unwrap()
            .iter()
            .filter(|s| s.stage == "background_update_invalid")
            .count(),
        3
    );
}

#[tokio::test]
async fn planner_lanes_start_concurrently_and_only_invalid_lane_retries() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let planner = EndpointClient {
        ready: Some(Arc::new(Barrier::new(4))),
        invalid: true,
        ..Default::default()
    };
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        endpoint_prompts(&runtime_fixture),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()));
    tokio::time::timeout(
        std::time::Duration::from_secs(3),
        runtime.run_turn(&session.id, "", "parallel"),
    )
    .await
    .unwrap()
    .unwrap();
    let calls = planner.calls.lock().unwrap();
    let names = planner.call_names.lock().unwrap();
    assert_eq!(calls.len(), 5);
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.contains("protocol_correction"))
            .count(),
        1
    );
    assert_eq!(
        names.iter().filter(|name| name.starts_with("drama_")).count(),
        3
    );
}

#[tokio::test]
async fn recognition_repairs_only_its_own_contract_and_preserves_siblings() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let planner = EndpointClient {
        ready: Some(Arc::new(Barrier::new(4))),
        invalid_component: Some("drama_interaction"),
        ..Default::default()
    };
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        endpoint_prompts(&runtime_fixture),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()));
    tokio::time::timeout(
        std::time::Duration::from_secs(3),
        runtime.run_turn(&session.id, "", "recognition-repair"),
    )
    .await
    .unwrap()
    .unwrap();
    {
        let calls = planner.calls.lock().unwrap();
        let names = planner.call_names.lock().unwrap();
        assert_eq!(calls.len(), 5);
        let repairs: Vec<(&str, serde_json::Value)> = names
            .iter()
            .zip(calls.iter())
            .map(|(name, s)| (name.as_str(), serde_json::from_str(s).unwrap()))
            .filter(|(_, v): &(&str, serde_json::Value)| v.get("protocol_correction").is_some())
            .collect();
        assert_eq!(repairs.len(), 1);
        assert_eq!(repairs[0].0, "drama_interaction");
        assert!(repairs[0].1["drama"].get("catalog").is_none());
    }
    let stages = storage
        .stages(&storage.attempts(&session.id).await.unwrap()[0].id)
        .await
        .unwrap();
    assert!(
        stages
            .iter()
            .any(|s| s.stage == "drama_interaction_validation_error")
    );
    assert_eq!(
        stages.iter().filter(|s| s.stage == "drama_persona").count(),
        1
    );
    assert_eq!(
        stages.iter().filter(|s| s.stage == "drama_events").count(),
        1
    );
}

#[tokio::test]
async fn failed_recognition_keeps_sibling_preparations_without_committing_world() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let before = planning_state(&storage, &session.boundary()).await.unwrap();
    let planner = EndpointClient {
        invalid_component: Some("drama_interaction"),
        persistent_invalid: true,
        ..Default::default()
    };
    let writer = FakeWriter::successful(1);
    let received_inputs = writer.writes.clone();
    let runtime = fixture_runtime(
        storage.clone(),
        writer,
        FakeReviewClient::passing(1),
        endpoint_prompts(&runtime_fixture),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()));
    assert!(
        runtime
            .run_turn(&session.id, "", "bad-interaction")
            .await
            .is_err()
    );
    assert_eq!(
        planning_state(&storage, &session.boundary()).await.unwrap(),
        before
    );
    assert!(received_inputs.lock().unwrap().is_empty());
    let stages = storage
        .stages(&storage.attempts(&session.id).await.unwrap()[0].id)
        .await
        .unwrap();
    assert!(stages.iter().any(|s| s.stage == "drama_persona"));
    assert!(stages.iter().any(|s| s.stage == "drama_events"));
    let retry = EndpointClient::default();
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        endpoint_prompts(&runtime_fixture),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(retry.clone()));
    runtime
        .run_turn(&session.id, "", "retry-interaction")
        .await
        .unwrap();
    let calls = retry.calls.lock().unwrap();
    let names = retry.call_names.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(names[0], "drama_interaction");
}

#[tokio::test]
async fn preparations_are_not_persisted_without_client_identity() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    struct UncachedEndpoint(EndpointClient);
    impl nekos_inference::types::StructuredClient for UncachedEndpoint {
        fn model_name(&self) -> &'static str {
            "uncached-fixture"
        }
        fn backend_name(&self) -> &'static str {
            "fixture"
        }
        fn complete(
            &self,
            request: nekos_inference::types::StructuredRequest,
        ) -> std::pin::Pin<
            Box<
                dyn Future<Output = nekos_inference::Result<ModelOutput<serde_json::Value>>>
                    + Send
                    + '_,
            >,
        > {
            self.0.complete(request)
        }
    }
    let (directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let client = Arc::new(UncachedEndpoint(EndpointClient::default()));
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::new(vec![Err(ComponentError::InvalidModelOutput(
            "writer failed".into(),
        )
        .into())]),
        FakeReviewClient::passing(1),
        endpoint_prompts(&runtime_fixture),
    )
    .unwrap()
    .with_fixture_recognition(client.clone());
    assert!(runtime.run_turn(&session.id, "", "failed").await.is_err());
    let runtime = fixture_runtime(
        storage,
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        endpoint_prompts(&runtime_fixture),
    )
    .unwrap()
    .with_fixture_recognition(client.clone());
    runtime.run_turn(&session.id, "", "retry").await.unwrap();
    assert_eq!(client.0.calls.lock().unwrap().len(), 8);
    let db =
        tokio_rusqlite::rusqlite::Connection::open(directory.path().join("world.sqlite3")).unwrap();
    assert_eq!(
        db.query_row::<i64, _, _>("SELECT count(*) FROM prepared_results", [], |r| r.get(0))
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn split_persona_tasks_are_parallel_and_failed_persona_reuse_other_results() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&runtime_fixture, &storage, &session).await;
    let before = planning_state(&storage, &session.boundary()).await.unwrap();
    let mut config = endpoint_prompts(&runtime_fixture);
    crate::typestate::edit_drama(&mut config, |drama| {
        drama.characterizations_mut().enabled = true;
        *drama.turn_pressure_mut() = 0.0;
        *drama.minute_cap_mut() = 0.0;
    });
    // Background + interaction + events + appearance task.
    let barrier = Arc::new(Barrier::new(4));
    let planner = EndpointClient {
        model: Some("split-planning"),
        ready: Some(barrier.clone()),
        ..Default::default()
    };
    let assessment = EndpointClient {
        model: Some("split-events"),
        ready: Some(barrier.clone()),
        ..Default::default()
    };
    let persona = EndpointClient {
        model: Some("split-persona"),
        ready: Some(barrier),
        invalid_component: Some("drama_persona"),
        persistent_invalid: true,
        ..Default::default()
    };
    let writer = FakeWriter::successful(1);
    let captured_inputs = writer.writes.clone();
    let runtime = fixture_runtime(
        storage.clone(),
        writer,
        FakeReviewClient::passing(1),
        config.clone(),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()))
    .with_fixture_assessment(Arc::new(assessment.clone()))
    .with_fixture_persona(Arc::new(persona.clone()));
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            runtime.run_turn(&session.id, "", "split-failure")
        )
        .await
        .unwrap()
        .is_err()
    );
    assert_eq!(
        planning_state(&storage, &session.boundary()).await.unwrap(),
        before
    );
    assert!(captured_inputs.lock().unwrap().is_empty());
    let calls: Vec<serde_json::Value> = persona
        .calls
        .lock()
        .unwrap()
        .iter()
        .map(|v| serde_json::from_str(v).unwrap())
        .collect();
    let names = persona.call_names.lock().unwrap().clone();
    assert_eq!(
        names
            .iter()
            .filter(|name| name.as_str() == "drama_persona")
            .count(),
        3
    );
    assert_eq!(
        names
            .iter()
            .filter(|name| name.as_str() == "drama_characterizations")
            .count(),
        0
    );
    for (name, call) in names.iter().zip(&calls) {
        assert!(call.get("current_input").is_none());
        assert!(call.get("characters").is_none());
        assert!(call.get("player_character").is_none());
        assert!(call["drama"].get("catalog").is_none());
        assert_eq!(
            call["drama"].get("metric_window").is_some(),
            name == "drama_persona"
        );
        assert_eq!(
            call["drama"].get("characterization_candidates").is_some(),
            name == "drama_characterizations"
        );
    }
    let retry = EndpointClient {
        model: Some("split-persona"),
        ..Default::default()
    };
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        config,
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(EndpointClient {
        model: Some("split-planning"),
        ..Default::default()
    }))
    .with_fixture_assessment(Arc::new(EndpointClient {
        model: Some("split-events"),
        ..Default::default()
    }))
    .with_fixture_persona(Arc::new(retry.clone()));
    runtime
        .run_turn(&session.id, "", "split-retry")
        .await
        .unwrap();
    {
        let calls = retry.calls.lock().unwrap();
        let names = retry.call_names.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(names[0], "drama_persona");
    }
    let attempts = storage.attempts(&session.id).await.unwrap();
    let attempt = attempts
        .iter()
        .find(|a| a.request_id == "split-retry")
        .unwrap();
    let stages = storage.stages(&attempt.id).await.unwrap();
    assert!(!stages.iter().any(|s| s.stage == "drama_characterizations"));
    let persona_stage = stages.iter().find(|s| s.stage == "drama_persona").unwrap();
    assert_eq!(persona_stage.model, "split-persona");
    for name in [
        "background_update_replay",
        "drama_interaction_replay",
        "drama_events_replay",
    ] {
        let stage = stages.iter().find(|s| s.stage == name).unwrap();
        assert_eq!(stage.model, "prepared_cache");
        assert_eq!(stage.usage, nekos_contracts::Usage::ZERO);
    }
    assert!(!stages.iter().any(|s| s.stage.starts_with("drama_metrics")));
}

#[tokio::test]
async fn checked_drama_configuration_cannot_be_rebound_to_another_roster() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let mut prompts = endpoint_prompts(&runtime_fixture);
    prompts.planner.as_mut().unwrap().characters.pop();
    let result = fixture_runtime(
        storage,
        FakeWriter::successful(0),
        FakeReviewClient::passing(0),
        prompts,
    );
    let error = result
        .err()
        .expect("the checked roster must match its consumer");
    assert!(
        error
            .to_string()
            .contains("different planner character roster")
    );
}

#[tokio::test]
async fn background_only_workflow_commits_without_drama_clients() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let background = EndpointClient::default();
    let prompts = background_prompts(&runtime_fixture);
    assert!(prompts.planner.is_some());
    assert!(prompts.drama_designer.is_none());
    let writer = FakeWriter::successful(1);
    let runtime = fixture_runtime(
        storage.clone(),
        writer.clone(),
        FakeReviewClient::passing(1),
        prompts,
    )
    .unwrap()
    .with_fixture_background(Arc::new(background.clone()));
    let completed = runtime
        .run_turn(&session.id, "跳时", "background-only")
        .await
        .unwrap();
    let current = storage.get_session(&session.id).await.unwrap();
    assert_eq!(
        current.last_turn_id.as_deref(),
        Some(completed.turn_id.as_str())
    );
    let context = load_context(&storage, &current.id).await.unwrap();
    assert_eq!(context.transcript.len(), 1);
    assert_eq!(context.transcript[0].turn.user_input, "跳时");
    let world = planning_state(&storage, &current.boundary()).await.unwrap();
    assert!(world.drama.is_none());
    assert_eq!(writer.writes.lock().unwrap().len(), 1);
    let calls = background.calls.lock().unwrap();
    let names = background.call_names.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(names[0], "background_update");
    let input: serde_json::Value = serde_json::from_str(&calls[0]).unwrap();
    assert!(input.get("phase").is_none());
    assert!(input.get("directions").is_none());
}

struct RecognitionBackend(EndpointClient);
impl nekos_inference::SingleSessionTransport for RecognitionBackend {
    fn generate_session<'a>(
        &'a self,
        request: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        _: &'a nekos_inference::LogicalContext,
        handle: Option<&'a str>,
        _: nekos_inference::SessionSyncInput<'a>,
        events: &'a mut dyn nekos_inference::SessionEvents,
    ) -> nekos_inference::BackendFuture<'a, nekos_inference::BackendResponse> {
        use nekos_inference::types::StructuredClient;
        Box::pin(async move {
            let handle = handle.map_or_else(|| uuid::Uuid::now_v7().to_string(), str::to_owned);
            events.initialized(&handle).await?;
            Ok(nekos_inference::BackendResponse {
                sealed_prefix_count: None,
                physical_input_tokens: None,
                response: None,
                handle: Some(handle),
                output: self.0.complete(request.request().clone()).await?,
            })
        })
    }
    fn prewarm_session<'a>(
        &'a self,
        _: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        _: &'a nekos_inference::LogicalContext,
        _: nekos_inference::SessionSyncInput<'a>,
        _: &'a mut dyn nekos_inference::SessionEvents,
    ) -> nekos_inference::BackendFuture<'a, nekos_inference::BackendResponse> {
        Box::pin(async { unreachable!("recognition fixture does not prewarm history") })
    }
}
impl nekos_inference::Backend for RecognitionBackend {
    fn cache_strategy(&self) -> nekos_inference::CacheStrategy<'_> {
        nekos_inference::CacheStrategy::SingleSessionOnly(self)
    }
    fn name(&self) -> &'static str {
        "codex-app-server"
    }
    fn model(&self) -> &'static str {
        "prewarm-fixture"
    }
    fn identity(&self) -> String {
        self.model().to_owned()
    }
    fn policy(&self) -> nekos_inference::SessionPolicy {
        nekos_inference::SessionPolicy::new(
            nekos_inference::ContextLimitPolicy::new(256_000, 0.8, 0.9).unwrap(),
        )
    }
}

#[tokio::test]
async fn partial_prewarm_is_adopted_once_or_discarded_with_its_usage() {
    use nekos::components::planning::PlanningTask;
    use nekos_contracts::persistence::{AttemptKind, AttemptStatus};
    #[derive(Clone, Copy, PartialEq)]
    enum Outcome {
        Commit,
        Discard,
        SwitchSession,
        Cancel,
    }
    for outcome in [
        Outcome::Commit,
        Outcome::Discard,
        Outcome::SwitchSession,
        Outcome::Cancel,
    ] {
        let adopt = outcome == Outcome::Commit;
        let fixture = crate::common::RuntimeFixture::new();
        let (directory, storage) = database().await;
        let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
            .await
            .unwrap();
        let fast = EndpointClient::default();
        // Events can only return after Background starts in the adopting turn.
        let slow = EndpointClient {
            ready: Some(Arc::new(Barrier::new(2))),
            ..Default::default()
        };
        let runtime = Arc::new(
            fixture_runtime(
                storage.clone(),
                FakeWriter::successful(1),
                FakeReviewClient::passing(1),
                endpoint_prompts(&fixture),
            )
            .unwrap()
            .with_fixture_recognition(Arc::new(nekos_inference::InferenceClient::new(
                Arc::new(RecognitionBackend(fast.clone())),
                storage.clone(),
            )))
            .fixture_client(
                [PlanningTask::Events, PlanningTask::Background],
                Arc::new(slow.clone()),
            ),
        );
        let mut selected = runtime.open_foreground(&session.id).unwrap();
        let worker = runtime
            .prewarm_world_recognition(&mut selected)
            .await
            .unwrap()
            .unwrap();
        let prewarm_id = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                if let Some(a) = storage.attempts(&session.id).await.unwrap().first()
                    && storage.stages(&a.id).await.unwrap().len() == 2
                {
                    assert_eq!(a.kind, AttemptKind::Prewarm);
                    break a.id.clone();
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(
            runtime
                .prewarm_world_recognition(&mut selected)
                .await
                .unwrap()
                .is_none()
        );
        if adopt {
            tokio::time::timeout(
                std::time::Duration::from_secs(10),
                runtime.run_turn_in(&mut selected, "继续", "adopt", &|_| {}, None),
            )
            .await
            .unwrap()
            .unwrap();
            let turn = storage
                .attempts(&session.id)
                .await
                .unwrap()
                .into_iter()
                .find(|a| a.kind == AttemptKind::Turn)
                .unwrap();
            let db =
                tokio_rusqlite::rusqlite::Connection::open(directory.path().join("world.sqlite3"))
                    .unwrap();
            let json: String = db
                .query_row(
                    "SELECT usage_json FROM turns WHERE request_id = 'adopt'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            let usage: Vec<nekos_contracts::Usage> = serde_json::from_str(&json).unwrap();
            let expected_tokens: u64 = storage
                .stages(&prewarm_id)
                .await
                .unwrap()
                .iter()
                .chain(storage.stages(&turn.id).await.unwrap().iter())
                .map(|stage| stage.usage.total_tokens)
                .sum();
            assert_eq!(
                usage.iter().map(|u| u.total_tokens).sum::<u64>(),
                expected_tokens
            );
            let replay: Vec<_> = storage
                .stages(&turn.id)
                .await
                .unwrap()
                .into_iter()
                .filter(|s| s.model == "prewarm")
                .collect();
            assert_eq!(replay.len(), 3);
            assert!(
                replay
                    .iter()
                    .all(|s| s.usage == nekos_contracts::Usage::ZERO)
            );
        } else if matches!(outcome, Outcome::Cancel | Outcome::SwitchSession) {
            let target = if outcome == Outcome::SwitchSession {
                create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
                    .await
                    .unwrap()
                    .id
            } else {
                session.id.clone()
            };
            if selected.session_id() != target {
                selected = runtime.open_foreground(&target).unwrap();
            }
            let (signal, cancel) = tokio::sync::oneshot::channel();
            signal.send(()).unwrap();
            let error = tokio::time::timeout(
                std::time::Duration::from_secs(10),
                runtime.run_turn_in(
                    &mut selected,
                    "继续",
                    "cancel-adoption",
                    &|_| {},
                    Some(cancel),
                ),
            )
            .await
            .unwrap()
            .unwrap_err();
            assert!(error.is::<nekos::orchestrator::TurnCancelled>());
            let attempts = storage.attempts(&target).await.unwrap();
            assert!(
                attempts
                    .iter()
                    .any(|a| a.kind == AttemptKind::Turn && a.status == AttemptStatus::Cancelled)
            );
        } else {
            selected.close().await;
        }
        tokio::time::timeout(std::time::Duration::from_secs(5), worker)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(fast.calls.lock().unwrap().len(), 2);
        assert_eq!(slow.calls.lock().unwrap().len(), if adopt { 2 } else { 0 });
        let conversations = storage
            .backend_conversations_for_session(&session.id)
            .await
            .unwrap();
        assert_eq!(conversations.len(), 2);
        let head = storage.boundary(&session.id).await.unwrap().head;
        for conversation in conversations {
            if adopt {
                assert_eq!(
                    conversation.state,
                    nekos_inference::ConversationState::Clean
                );
                assert_eq!(conversation.authority.parent_turn_id, head);
                assert!(conversation.authority.attempt_id.is_none());
            } else {
                assert_eq!(
                    conversation.state,
                    nekos_inference::ConversationState::Stale
                );
            }
        }
        let stages = storage.stages(&prewarm_id).await.unwrap();
        assert_eq!(stages.len(), if adopt { 3 } else { 2 });
        assert!(
            stages.iter().all(|s| s.input.is_some()
                && s.usage.cached_input_tokens == 5
                && s.duration_ms == 7)
        );
        assert_eq!(
            storage
                .get_attempt(&prewarm_id)
                .await
                .unwrap()
                .unwrap()
                .status,
            if adopt {
                AttemptStatus::Completed
            } else {
                AttemptStatus::Cancelled
            }
        );
    }
}

#[tokio::test]
async fn recognition_retries_only_a_timeout_already_published_at_submission() {
    use nekos_inference::types::{CacheFuture, StructuredClient, StructuredRequest};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Case {
        Recovers,
        TimesOutAgain,
        LateTimeout,
        OtherError,
        ContextLimit,
    }

    struct RecoveringEvents {
        case: Case,
        started: tokio::sync::Notify,
        release: tokio::sync::Notify,
        calls: AtomicUsize,
        healthy: EndpointClient,
    }
    impl StructuredClient for RecoveringEvents {
        fn backend_name(&self) -> &'static str {
            "fixture"
        }
        fn model_name(&self) -> &'static str {
            "recovering-events"
        }
        fn complete(
            &self,
            req: StructuredRequest,
        ) -> CacheFuture<'_, ModelOutput<serde_json::Value>> {
            if self.calls.fetch_add(1, Ordering::SeqCst) == 0 || self.case == Case::TimesOutAgain {
                let error = match self.case {
                    Case::OtherError => nekos_inference::Error::Incomplete("idle failure".into()),
                    Case::ContextLimit => super::support::rejected_context(&req.input.text(), 93),
                    _ => nekos_inference::Error::RequestTimeout("recognition timeout".into()),
                };
                return Box::pin(async move {
                    if self.case == Case::LateTimeout {
                        self.started.notify_one();
                        self.release.notified().await;
                    }
                    Err(error)
                });
            }
            self.healthy.complete(req)
        }
    }
    for case in [
        Case::Recovers,
        Case::TimesOutAgain,
        Case::LateTimeout,
        Case::OtherError,
        Case::ContextLimit,
    ] {
        let fixture = crate::common::RuntimeFixture::new();
        let storage = nekos_storage::Storage::open_in_memory().await.unwrap();
        let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
            .await
            .unwrap();
        let events = Arc::new(RecoveringEvents {
            case,
            started: Default::default(),
            release: Default::default(),
            calls: 0.into(),
            healthy: EndpointClient::default(),
        });
        let siblings = Arc::new(EndpointClient::default());
        let rt = Arc::new(
            fixture_runtime(
                storage.clone(),
                FakeWriter::successful(1),
                FakeReviewClient::passing(1),
                endpoint_prompts(&fixture),
            )
            .unwrap()
            .with_fixture_recognition(siblings.clone())
            .fixture_client(
                [nekos::components::planning::PlanningTask::Events],
                events.clone(),
            ),
        );
        let mut selected = rt.open_foreground(&session.id).unwrap();
        let worker = rt
            .prewarm_world_recognition(&mut selected)
            .await
            .unwrap()
            .unwrap();
        let turn = if case == Case::LateTimeout {
            events.started.notified().await;
            let submitted_at = std::time::Instant::now();
            events.release.notify_one();
            // Simulate the option lookup finishing after the timeout has been delivered.
            worker.await.unwrap();
            rt.run_submitted_turn_in(&mut selected, "继续", "r", &|_| {}, None, submitted_at)
                .await
        } else {
            worker.await.unwrap();
            rt.run_turn_in(&mut selected, "继续", "r", &|_| {}, None)
                .await
        };
        let attempts = storage.attempts(&session.id).await.unwrap();
        let idle = attempts
            .iter()
            .find(|a| a.kind == nekos_contracts::persistence::AttemptKind::Prewarm)
            .unwrap();
        assert!(matches!(
            &idle.status,
            nekos_contracts::persistence::AttemptStatus::Failed { error }
                if error.contains("drama_events")
        ));
        let retried = matches!(case, Case::Recovers | Case::TimesOutAgain);
        assert_eq!(
            events.calls.load(Ordering::SeqCst),
            if retried { 2 } else { 1 },
            "{case:?}"
        );
        assert_eq!(
            siblings
                .call_names
                .lock()
                .unwrap()
                .iter()
                .filter(|n| *n == "drama_persona")
                .count(),
            1
        );
        let foreground = attempts
            .iter()
            .find(|a| a.kind == nekos_contracts::persistence::AttemptKind::Turn)
            .unwrap();
        let stages = storage.stages(&foreground.id).await.unwrap();
        assert_eq!(
            stages
                .iter()
                .filter(|s| s.stage == "recognition_prewarm_timeout_retry")
                .count(),
            usize::from(retried)
        );
        let head = storage.get_session(&session.id).await.unwrap().last_turn_id;
        if case == Case::Recovers {
            assert_eq!(head.as_deref(), Some(turn.unwrap().turn.turn_id.as_str()));
            assert!(
                stages
                    .iter()
                    .any(|s| s.stage == "drama_events" && s.model == "recovering-events")
            );
            assert!(
                stages
                    .iter()
                    .any(|s| s.stage == "drama_persona_prewarm_replay"
                        && s.usage == nekos_contracts::Usage::ZERO)
            );
        } else {
            let error = turn.unwrap_err();
            assert!(head.is_none());
            let err = error.downcast_ref::<nekos_inference::Error>().unwrap();
            assert!(matches!(
                (case, err),
                (Case::ContextLimit, nekos_inference::Error::ContextLimit(_))
                    | (Case::OtherError, nekos_inference::Error::Incomplete(_))
                    | (
                        Case::LateTimeout | Case::TimesOutAgain,
                        nekos_inference::Error::RequestTimeout(_)
                    )
            ));
        }
        selected.close().await;
    }
}

#[tokio::test]
async fn adopted_context_rejection_has_one_billable_owner() {
    use nekos::components::planning::PlanningTask;
    use nekos_contracts::persistence::AttemptKind;
    use nekos_inference::types::{CacheFuture, StructuredClient, StructuredRequest};
    use tokio::sync::Notify;
    #[derive(Default)]
    struct Endpoints {
        events_started: Notify,
        foreground_started: Notify,
        release: Notify,
        healthy: EndpointClient,
    }
    impl StructuredClient for Endpoints {
        fn backend_name(&self) -> &'static str {
            "fixture"
        }
        fn model_name(&self) -> &'static str {
            "prewarm-context"
        }
        fn complete(
            &self,
            request: StructuredRequest,
        ) -> CacheFuture<'_, ModelOutput<serde_json::Value>> {
            Box::pin(async move {
                if request.name == "background_update" {
                    self.foreground_started.notify_one();
                    self.healthy.complete(request).await
                } else {
                    self.events_started.notify_one();
                    self.release.notified().await;
                    Err(super::support::rejected_context(&request.input.text(), 93))
                }
            })
        }
    }
    let fixture = crate::common::RuntimeFixture::new();
    let storage = nekos_storage::Storage::open_in_memory().await.unwrap();
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let endpoints = Arc::new(Endpoints::default());
    let rt = Arc::new(
        fixture_runtime(
            storage.clone(),
            FakeWriter::successful(1),
            FakeReviewClient::passing(1),
            endpoint_prompts(&fixture),
        )
        .unwrap()
        .with_fixture_recognition(Arc::new(EndpointClient::default()))
        .fixture_client(
            [PlanningTask::Events, PlanningTask::Background],
            endpoints.clone(),
        ),
    );
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        let mut selected = rt.open_foreground(&session.id).unwrap();
        let worker = rt
            .prewarm_world_recognition(&mut selected)
            .await
            .unwrap()
            .unwrap();
        endpoints.events_started.notified().await;
        let turn = rt.run_turn_in(&mut selected, "继续", "adopt-context", &|_| {}, None);
        tokio::pin!(turn);
        tokio::select! {
            res = &mut turn => panic!("foreground ended before pending recognition: {res:?}"),
            () = endpoints.foreground_started.notified() => {}
        }
        endpoints.release.notify_one();
        assert!(nekos::orchestrator::find_context_limit_error(&turn.await.unwrap_err()).is_some());
        worker.await.unwrap();
    })
    .await
    .unwrap();
    let attempts = storage.attempts(&session.id).await.unwrap();
    assert_eq!(attempts.len(), 2);
    for attempt in attempts {
        let stages = storage.stages(&attempt.id).await.unwrap();
        assert_eq!(
            stages
                .iter()
                .filter(|s| s.stage == "context_limit_exceeded")
                .count(),
            1
        );
        assert_eq!(
            stages.iter().filter(|s| s.usage.input_tokens == 93).count(),
            usize::from(attempt.kind == AttemptKind::Prewarm)
        );
    }
}
