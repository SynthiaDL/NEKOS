use super::support::{EndpointClient, FakeReviewClient, FakeWriter, database, endpoint_prompts};
use crate::common::{PlanningFixture, fixture_runtime};
use nekos::components::sessions::create_session;
use std::sync::Arc;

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
    let background_names = background.call_names.lock().unwrap();
    assert_eq!(background_calls.len(), 2);
    assert!(background_names.iter().all(|name| name == "background_update"));
    assert!(background_calls[1].contains("protocol_correction"));
    let recognition_names = recognition.call_names.lock().unwrap();
    assert_eq!(recognition_names.len(), 3);
    assert!(recognition_names.iter().all(|name| name.starts_with("drama_")));
}

#[tokio::test]
async fn assessment_override_routes_persona_events_and_repairs_to_selected_model() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let interaction = EndpointClient {
        model: Some("interaction-model"),
        ..Default::default()
    };
    let assessment = EndpointClient {
        model: Some("assessment-model"),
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
    runtime
        .run_turn(&session.id, "继续", "assessment-routing")
        .await
        .unwrap();
    let recorded_calls = |client: &EndpointClient| -> Vec<(String, serde_json::Value)> {
        let names = client.call_names.lock().unwrap();
        client
            .calls
            .lock()
            .unwrap()
            .iter()
            .zip(names.iter())
            .map(|(call, name)| (name.clone(), serde_json::from_str(call).unwrap()))
            .collect()
    };
    let calls = recorded_calls(&interaction);
    assert_eq!(calls.len(), 2);
    assert!(
        calls
            .iter()
            .all(|(name, _)| matches!(name.as_str(), "background_update" | "drama_interaction"))
    );
    let calls = recorded_calls(&assessment);
    assert_eq!(calls.len(), 3);
    assert!(
        calls
            .iter()
            .all(|(name, _)| matches!(name.as_str(), "drama_persona" | "drama_events"))
    );
    assert!(
        calls
            .iter()
            .any(|(name, call)| name == "drama_persona"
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
    let interaction = EndpointClient {
        model: Some("interaction-model"),
        ..Default::default()
    };
    let assessment = EndpointClient {
        model: Some("assessment-model"),
        ..Default::default()
    };
    let persona = EndpointClient {
        model: Some("persona-model"),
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
    runtime
        .run_turn(&session.id, "继续", "persona-routing")
        .await
        .unwrap();
    let recorded_calls = |client: &EndpointClient| -> Vec<(String, serde_json::Value)> {
        let names = client.call_names.lock().unwrap();
        client
            .calls
            .lock()
            .unwrap()
            .iter()
            .zip(names.iter())
            .map(|(call, name)| (name.clone(), serde_json::from_str(call).unwrap()))
            .collect()
    };
    let calls = recorded_calls(&interaction);
    assert_eq!(calls.len(), 2);
    assert!(
        calls
            .iter()
            .all(|(name, _)| matches!(name.as_str(), "background_update" | "drama_interaction"))
    );
    let calls = recorded_calls(&assessment);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "drama_events");
    let calls = recorded_calls(&persona);
    assert_eq!(calls.len(), 2);
    assert!(calls.iter().all(|(name, _)| name == "drama_persona"));
    assert!(
        calls
            .iter()
            .any(|(_, call)| call.get("protocol_correction").is_some())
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
