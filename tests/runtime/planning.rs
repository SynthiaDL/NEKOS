use super::support::{
    EndpointClient, FakeCorrector, FakeWriter, background_prompts, database, endpoint_prompts,
    warmup_drama,
};
use crate::common::{PlanningFixture, fixture_runtime};
use nekos::components::error::Error as ComponentError;
use nekos::{inference::types::ModelOutput, repository::Repository};
use std::{future::Future, sync::Arc};
use tokio::sync::Barrier;

#[tokio::test]
async fn schema_errors_use_the_same_bounded_repair_path() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let planner = EndpointClient {
        malformed: true,
        ..Default::default()
    };
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        endpoint_prompts(),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()));
    runtime.run_turn(&session.id, "", None).await.unwrap();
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
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let before = Repository::new(&storage)
        .world_state(&session)
        .await
        .unwrap();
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
        FakeCorrector::passing(1),
        endpoint_prompts(),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()));
    assert!(runtime.run_turn(&session.id, "", None).await.is_err());
    assert_eq!(planner.calls.lock().unwrap().len(), 6);
    assert!(generated.lock().unwrap().is_empty());
    assert_eq!(
        Repository::new(&storage)
            .world_state(&storage.get_session(&session.id).await.unwrap())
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
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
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
        FakeCorrector::passing(1),
        endpoint_prompts(),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()));
    tokio::time::timeout(
        std::time::Duration::from_secs(3),
        runtime.run_turn(&session.id, "", Some("parallel")),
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
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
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
        FakeCorrector::passing(1),
        endpoint_prompts(),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()));
    tokio::time::timeout(
        std::time::Duration::from_secs(3),
        runtime.run_turn(&session.id, "", Some("recognition-repair")),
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
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let before = Repository::new(&storage)
        .world_state(&session)
        .await
        .unwrap();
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
        FakeCorrector::passing(1),
        endpoint_prompts(),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()));
    assert!(
        runtime
            .run_turn(&session.id, "", Some("bad-interaction"))
            .await
            .is_err()
    );
    assert_eq!(
        Repository::new(&storage)
            .world_state(&session)
            .await
            .unwrap(),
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
        FakeCorrector::passing(1),
        endpoint_prompts(),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(retry.clone()));
    runtime
        .run_turn(&session.id, "", Some("retry-interaction"))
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
    struct UncachedEndpoint(EndpointClient);
    impl nekos::inference::types::StructuredClient for UncachedEndpoint {
        fn model_name(&self) -> &'static str {
            "uncached-fixture"
        }
        fn backend_name(&self) -> &'static str {
            "fixture"
        }
        fn complete<'a>(
            &'a self,
            request: &'a nekos::inference::types::StructuredRequest,
        ) -> std::pin::Pin<
            Box<
                dyn Future<Output = nekos::inference::Result<ModelOutput<serde_json::Value>>>
                    + Send
                    + 'a,
            >,
        > {
            self.0.complete(request)
        }
    }
    let (directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let client = Arc::new(UncachedEndpoint(EndpointClient::default()));
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::new(vec![Err(ComponentError::InvalidModelOutput(
            "writer failed".into(),
        )
        .into())]),
        FakeCorrector::passing(1),
        endpoint_prompts(),
    )
    .unwrap()
    .with_fixture_recognition(client.clone());
    assert!(
        runtime
            .run_turn(&session.id, "", Some("failed"))
            .await
            .is_err()
    );
    let runtime = fixture_runtime(
        storage,
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        endpoint_prompts(),
    )
    .unwrap()
    .with_fixture_recognition(client.clone());
    runtime
        .run_turn(&session.id, "", Some("retry"))
        .await
        .unwrap();
    assert_eq!(client.0.calls.lock().unwrap().len(), 8);
    let db =
        tokio_rusqlite::rusqlite::Connection::open(directory.path().join("world.sqlite3")).unwrap();
    assert_eq!(
        db.query_row::<i64, _, _>("SELECT count(*) FROM activity_planner_steps", [], |r| r
            .get(0))
            .unwrap(),
        0
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn split_persona_tasks_are_parallel_and_failed_metrics_reuse_other_results() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let before = Repository::new(&storage)
        .world_state(&session)
        .await
        .unwrap();
    let mut config = endpoint_prompts();
    crate::typestate::edit_drama(&mut config, |drama| {
        drama.characterizations_mut().enabled = true;
        *drama.turn_pressure_mut() = 0.0;
        *drama.minute_cap_mut() = 0.0;
        drama.intervention_mut().persona_pressure = 0.0;
    });
    // Background + interaction + events + appearance and repetition tasks.
    let barrier = Arc::new(Barrier::new(5));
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
        invalid_component: Some("drama_metrics"),
        persistent_invalid: true,
        ..Default::default()
    };
    let writer = FakeWriter::successful(1);
    let captured_inputs = writer.writes.clone();
    let runtime = fixture_runtime(
        storage.clone(),
        writer,
        FakeCorrector::passing(1),
        config.clone(),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()))
    .with_fixture_assessment(Arc::new(assessment.clone()))
    .with_fixture_persona(Arc::new(persona.clone()));
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            runtime.run_turn(&session.id, "", Some("split-failure"))
        )
        .await
        .unwrap()
        .is_err()
    );
    assert_eq!(
        Repository::new(&storage)
            .world_state(&session)
            .await
            .unwrap(),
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
            .filter(|v| v["phase"] == "drama_metrics")
            .count(),
        3
    );
    assert_eq!(
        calls
            .iter()
            .filter(|v| v["phase"] == "drama_persona")
            .count(),
        1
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
        FakeCorrector::passing(1),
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
        .run_turn(&session.id, "", Some("split-retry"))
        .await
        .unwrap();
    {
        let calls = retry.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&calls[0]).unwrap()["phase"],
            "drama_metrics"
        );
    }
    let attempts = storage.attempts(&session.id).await.unwrap();
    let attempt = attempts
        .iter()
        .find(|a| a.request_id == "split-retry")
        .unwrap();
    let stages = storage.stages(&attempt.id).await.unwrap();
    assert!(!stages.iter().any(|s| s.stage == "drama_characterizations"));
    for name in ["drama_persona", "drama_metrics"] {
        let stage_name = if name == "drama_persona" {
            "drama_persona_replay"
        } else {
            name
        };
        let stage = stages.iter().find(|s| s.stage == stage_name).unwrap();
        if name == "drama_persona" {
            assert_eq!(stage.model, "prepared_cache");
            assert_eq!(stage.backend, "local");
            assert_eq!(stage.usage, nekos::contracts::Usage::ZERO);
        } else {
            assert_eq!(stage.model, "split-persona");
        }
        let value: serde_json::Value = serde_json::from_str(&stage.output).unwrap();
        let expected = match name {
            "drama_persona" => vec!["appearances", "eligibility"],
            "drama_metrics" => vec!["metrics"],
            _ => vec!["characterizations"],
        };
        let actual: std::collections::BTreeSet<_> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(actual, expected.into_iter().collect());
    }
}

#[tokio::test]
async fn checked_drama_configuration_cannot_be_rebound_to_another_roster() {
    let (_dir, storage) = database().await;
    let mut prompts = endpoint_prompts();
    prompts.planner.as_mut().unwrap().characters.pop();
    let result = fixture_runtime(
        storage,
        FakeWriter::successful(0),
        FakeCorrector::passing(0),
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
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "海滩", "嘉祥")
        .await
        .unwrap();
    let background = EndpointClient::default();
    let prompts = background_prompts();
    assert!(prompts.planner.is_some());
    assert!(prompts.drama_designer.is_none());
    let writer = FakeWriter::successful(1);
    let runtime = fixture_runtime(
        storage.clone(),
        writer.clone(),
        FakeCorrector::passing(1),
        prompts,
    )
    .unwrap()
    .with_fixture_background(Arc::new(background.clone()));
    let completed = runtime
        .run_turn(&session.id, "跳时", Some("background-only"))
        .await
        .unwrap();
    let current = storage.get_session(&session.id).await.unwrap();
    assert_eq!(
        current.last_turn_id.as_deref(),
        Some(completed.turn_id.as_str())
    );
    let context = Repository::new(&storage)
        .load_context(&current.id)
        .await
        .unwrap();
    assert_eq!(context.transcript.len(), 1);
    assert_eq!(context.transcript[0].turn.user_input, "跳时");
    let world = Repository::new(&storage)
        .world_state(&current)
        .await
        .unwrap();
    assert!(world.drama.is_none());
    assert_eq!(writer.writes.lock().unwrap().len(), 1);
    let calls = background.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    let input: serde_json::Value = serde_json::from_str(&calls[0]).unwrap();
    assert_eq!(input["phase"], "update");
    assert!(input["drama"]["state"]["directions"].is_null());
}
