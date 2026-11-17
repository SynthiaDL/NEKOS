use super::support::{
    EndpointClient, FakeReviewClient, FakeWriter, background_prompts, database, endpoint_prompts,
    warmup_drama,
};
use crate::common::{PlanningFixture, fixture_runtime};
use nekos::components::context::persistence::load_context;
use nekos::components::error::Error as ComponentError;
use nekos::components::planning::persistence::planning_state;
use nekos::components::sessions::create_session;
use nekos::inference::types::ModelOutput;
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
    assert_eq!(calls.len(), 5);
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.contains("protocol_correction"))
            .count(),
        1
    );
    assert_eq!(
        calls
            .iter()
            .filter(|c| {
                serde_json::from_str::<serde_json::Value>(c).unwrap()["phase"]
                    .as_str()
                    .is_some_and(|p| p.starts_with("drama_"))
            })
            .count(),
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
        assert_eq!(calls.len(), 5);
        let repairs: Vec<serde_json::Value> = calls
            .iter()
            .map(|s| serde_json::from_str(s).unwrap())
            .filter(|v: &serde_json::Value| v.get("protocol_correction").is_some())
            .collect();
        assert_eq!(repairs.len(), 1);
        assert_eq!(repairs[0]["phase"], "drama_interaction");
        assert!(repairs[0]["drama"].get("catalog").is_none());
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
    assert_eq!(calls.len(), 1);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&calls[0]).unwrap()["phase"],
        "drama_interaction"
    );
}

#[tokio::test]
async fn preparations_are_not_persisted_without_client_identity() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    struct UncachedEndpoint(EndpointClient);
    impl nekos::inference::types::StructuredClient for UncachedEndpoint {
        fn model_name(&self) -> &'static str {
            "uncached-fixture"
        }
        fn backend_name(&self) -> &'static str {
            "fixture"
        }
        fn complete(
            &self,
            request: nekos::inference::types::StructuredRequest,
        ) -> std::pin::Pin<
            Box<
                dyn Future<Output = nekos::inference::Result<ModelOutput<serde_json::Value>>>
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
    assert_eq!(
        calls
            .iter()
            .filter(|v| v["phase"] == "drama_persona")
            .count(),
        3
    );
    assert_eq!(
        calls
            .iter()
            .filter(|v| v["phase"] == "drama_characterizations")
            .count(),
        0
    );
    for call in &calls {
        assert!(call.get("current_input").is_none());
        assert_eq!(
            call["drama"].get("catalog").is_some(),
            call["phase"] == "drama_persona"
        );
        assert_eq!(
            call["drama"].get("characterization_candidates").is_some(),
            call["phase"] == "drama_characterizations"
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
        assert_eq!(calls.len(), 1);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&calls[0]).unwrap()["phase"],
            "drama_persona"
        );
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
        assert_eq!(stage.usage, nekos::contracts::Usage::ZERO);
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
    assert_eq!(calls.len(), 1);
    let input: serde_json::Value = serde_json::from_str(&calls[0]).unwrap();
    assert_eq!(input["phase"], "update");
    assert!(input["drama"]["state"]["directions"].is_null());
}
