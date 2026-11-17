use super::support::{EndpointClient, FakeReviewClient, FakeWriter, database, endpoint_prompts};
use crate::common::{PlanningFixture, fixture_runtime};
use nekos::components::sessions::create_session;
use std::sync::Arc;
use tokio::sync::Barrier;

#[tokio::test]
async fn background_override_routes_repairs_independently_from_drama() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let background = EndpointClient {
        invalid: true,
        ..EndpointClient::default()
    };
    let recognition = EndpointClient::default();
    let runtime = fixture_runtime(
        storage,
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        endpoint_prompts(&runtime_fixture),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(recognition.clone()))
    .with_fixture_background(Arc::new(background.clone()));
    runtime
        .run_turn(&session.id, "继续", "split-planner")
        .await
        .unwrap();
    let background_calls = background.calls.lock().unwrap();
    assert_eq!(background_calls.len(), 2);
    assert!(
        background_calls
            .iter()
            .all(|s| serde_json::from_str::<serde_json::Value>(s).unwrap()["phase"] == "update")
    );
    assert!(background_calls[1].contains("protocol_correction"));
    let recognition_calls = recognition.calls.lock().unwrap();
    assert_eq!(recognition_calls.len(), 3);
    assert!(recognition_calls.iter().all(|call| {
        serde_json::from_str::<serde_json::Value>(call).unwrap()["phase"]
            .as_str()
            .unwrap()
            .starts_with("drama_")
    }));
}

#[tokio::test]
async fn assessment_override_routes_persona_events_and_repairs_to_selected_model() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let ready = Arc::new(Barrier::new(4));
    let interaction = EndpointClient {
        model: Some("interaction-model"),
        ready: Some(ready.clone()),
        ..Default::default()
    };
    let assessment = EndpointClient {
        model: Some("assessment-model"),
        ready: Some(ready),
        invalid_component: Some("drama_persona"),
        ..Default::default()
    };
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        endpoint_prompts(&runtime_fixture),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(interaction.clone()))
    .with_fixture_assessment(Arc::new(assessment.clone()));
    tokio::time::timeout(
        std::time::Duration::from_secs(3),
        runtime.run_turn(&session.id, "继续", "assessment-routing"),
    )
    .await
    .unwrap()
    .unwrap();
    let phases = |client: &EndpointClient| -> Vec<serde_json::Value> {
        client
            .calls
            .lock()
            .unwrap()
            .iter()
            .map(|call| serde_json::from_str::<serde_json::Value>(call).unwrap())
            .collect()
    };
    let calls = phases(&interaction);
    assert_eq!(calls.len(), 2);
    assert!(
        calls
            .iter()
            .all(|call| matches!(call["phase"].as_str(), Some("update" | "drama_interaction")))
    );
    let calls = phases(&assessment);
    assert_eq!(calls.len(), 3);
    assert!(calls.iter().all(|call| matches!(
        call["phase"].as_str(),
        Some("drama_persona" | "drama_events")
    )));
    assert!(
        calls
            .iter()
            .any(|call| call["phase"] == "drama_persona"
                && call.get("protocol_correction").is_some())
    );
    let stages = storage
        .stages(&storage.attempts(&session.id).await.unwrap()[0].id)
        .await
        .unwrap();
    let mut recorded: Vec<_> = stages
        .iter()
        .filter(|s| {
            matches!(
                s.stage.as_str(),
                "drama_persona"
                    | "drama_events"
                    | "drama_persona_invalid"
                    | "drama_persona_validation_error"
            )
        })
        .map(|s| (s.stage.as_str(), s.model.as_str()))
        .collect();
    recorded.sort_unstable();
    assert_eq!(
        recorded,
        [
            ("drama_events", "assessment-model"),
            ("drama_persona", "assessment-model"),
            ("drama_persona_invalid", "assessment-model"),
            ("drama_persona_validation_error", "validator"),
        ]
    );
}

#[tokio::test]
async fn persona_override_routes_only_persona_and_its_repairs() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let ready = Arc::new(Barrier::new(4));
    let interaction = EndpointClient {
        model: Some("interaction-model"),
        ready: Some(ready.clone()),
        ..Default::default()
    };
    let assessment = EndpointClient {
        model: Some("assessment-model"),
        ready: Some(ready.clone()),
        ..Default::default()
    };
    let persona = EndpointClient {
        model: Some("persona-model"),
        ready: Some(ready),
        invalid_component: Some("drama_persona"),
        ..Default::default()
    };
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        endpoint_prompts(&runtime_fixture),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(interaction.clone()))
    .with_fixture_assessment(Arc::new(assessment.clone()))
    .with_fixture_persona(Arc::new(persona.clone()));
    tokio::time::timeout(
        std::time::Duration::from_secs(3),
        runtime.run_turn(&session.id, "继续", "persona-routing"),
    )
    .await
    .unwrap()
    .unwrap();
    let phases = |client: &EndpointClient| -> Vec<serde_json::Value> {
        client
            .calls
            .lock()
            .unwrap()
            .iter()
            .map(|call| serde_json::from_str::<serde_json::Value>(call).unwrap())
            .collect()
    };
    let calls = phases(&interaction);
    assert_eq!(calls.len(), 2);
    assert!(
        calls
            .iter()
            .all(|call| matches!(call["phase"].as_str(), Some("update" | "drama_interaction")))
    );
    let calls = phases(&assessment);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["phase"], "drama_events");
    let calls = phases(&persona);
    assert_eq!(calls.len(), 2);
    assert!(calls.iter().all(|call| call["phase"] == "drama_persona"));
    assert!(
        calls
            .iter()
            .any(|call| call.get("protocol_correction").is_some())
    );
    let stages = storage
        .stages(&storage.attempts(&session.id).await.unwrap()[0].id)
        .await
        .unwrap();
    let mut recorded: Vec<_> = stages
        .iter()
        .filter(|s| {
            matches!(
                s.stage.as_str(),
                "drama_persona"
                    | "drama_events"
                    | "drama_persona_invalid"
                    | "drama_persona_validation_error"
            )
        })
        .map(|s| (s.stage.as_str(), s.model.as_str()))
        .collect();
    recorded.sort_unstable();
    assert_eq!(
        recorded,
        [
            ("drama_events", "assessment-model"),
            ("drama_persona", "persona-model"),
            ("drama_persona_invalid", "persona-model"),
            ("drama_persona_validation_error", "validator"),
        ]
    );
}
