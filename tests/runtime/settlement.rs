//! Foreground changes across the parallel Events call and later recognitions.
use super::support::{
    EndpointClient, FakeReviewClient, FakeWriter, PlanningFixture, database, endpoint_prompts,
    fixture_runtime, output, warmup_drama,
};
use nekos::components::planning::{
    PlanningTask,
    drama::events::{Citation, NewGag},
    persistence::planning_state,
};
use nekos::components::sessions::create_session;
use nekos_inference::types::{ModelOutput, StructuredClient, StructuredRequest};
use serde_json::{Value, json};
use std::sync::Arc;

struct SceneChanges;
impl StructuredClient for SceneChanges {
    fn model_name(&self) -> &'static str {
        "scene-changes"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn cache_identity(&self) -> Option<String> {
        Some("endpoint-fixture:scene-changes".into())
    }

    fn complete(
        &self,
        request: StructuredRequest,
    ) -> nekos_inference::BackendFuture<'_, ModelOutput<Value>> {
        Box::pin(async move {
            let input: Value = serde_json::from_str(&request.input.text())?;
            if request.name == PlanningTask::Foreground.label() {
                let turn = input["turns"].as_array().unwrap().last().unwrap();
                let delta = if input["foreground"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("巧克力"))
                {
                    json!({"entered":[], "exited":[{"actor":"巧克力","turn":turn,"basis":"走出房间","location":"门口","action":"离开"}]})
                } else {
                    json!({"entered":[{"actor":"巧克力","turn":turn,"basis":"推门进来"}], "exited":[]})
                };
                return Ok(output(delta));
            }
            assert_eq!(request.name, PlanningTask::Background.label());
            Ok(output(json!({
                "target_time": input["committed_time"], "foreground": input["background"]["foreground"],
                "updates":[], "visible":[], "offscreen_exits":[]
            })))
        })
    }
}

#[derive(Clone, Copy)]
enum Failure {
    Foreground,
    Writer,
}

async fn retry_after_failure(failure: Failure) {
    use nekos::components::error::Error;
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let mut config = endpoint_prompts();
    config.edit_drama(|d| d.event_designer_mut().comedy_escalation.enabled = true);
    let events = Arc::new(EndpointClient::default());
    events.facts.lock().unwrap().new_gag = Some(Box::new(NewGag {
        premise: "临时侦探".into(),
        actors: vec!["巧克力".into()],
        beat_summary: "认领线索".into(),
        evidence: Citation { turn: 3 },
    }));
    let first = fixture_runtime(
        storage.clone(),
        FakeWriter::new(vec![Err(
            Error::InvalidModelOutput("writer failed".into()).into()
        )]),
        FakeReviewClient::passing(1),
        config.clone(),
    )
    .unwrap()
    .with_fixture_recognition(events.clone());
    let first = match failure {
        Failure::Foreground => first.fixture_client(
            [PlanningTask::Foreground],
            // Same preparation identity as SceneChanges on retry.
            Arc::new(EndpointClient {
                model: Some("scene-changes"),
                malformed: true,
                persistent_invalid: true,
                ..Default::default()
            }),
        ),
        Failure::Writer => first,
    };
    let error = first
        .run_turn(&session.id, "继续", "first")
        .await
        .unwrap_err();
    assert_eq!(
        storage.boundary(&session.id).await.unwrap(),
        session.boundary()
    );
    match failure {
        Failure::Foreground => {
            assert!(format!("{error:#}").contains(PlanningTask::Foreground.label()));
            let attempt = storage
                .attempts(&session.id)
                .await
                .unwrap()
                .into_iter()
                .find(|a| a.request_id == "first")
                .unwrap();
            let stages = storage.stages(&attempt.id).await.unwrap();
            let unapplied = stages
                .iter()
                .find(|s| s.stage == "drama_events_unapplied")
                .unwrap();
            assert!(unapplied.usage.total_tokens > 0);
            assert!(unapplied.input.is_some());
            assert_eq!(events.calls.lock().unwrap().len(), 1);
        }
        Failure::Writer => assert!(format!("{error:#}").contains("writer failed"), "{error:#}"),
    }
    // The retry has identical Events input, but the corrected scene excludes the actor.
    events.facts.lock().unwrap().new_gag = None;
    let retry = Arc::new(
        fixture_runtime(
            storage.clone(),
            FakeWriter::successful(1),
            FakeReviewClient::passing(1),
            config,
        )
        .unwrap()
        .with_fixture_recognition(events.clone())
        .fixture_client(
            [PlanningTask::Foreground, PlanningTask::Background],
            Arc::new(SceneChanges),
        ),
    );
    let mut selected = retry.open_foreground(&session.id).unwrap();
    retry
        .prewarm_world_recognition(&mut selected)
        .await
        .unwrap()
        .unwrap()
        .await
        .unwrap();
    retry
        .run_turn_in(&mut selected, "继续", "retry", &|_| {}, None)
        .await
        .unwrap();
    let state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap();
    let trace = state.drama.as_ref().unwrap().last_trace.as_ref().unwrap();
    assert_eq!(trace["motive_draw"]["outcome"], "no_candidates");
    let event_calls = events
        .call_names
        .lock()
        .unwrap()
        .iter()
        .filter(|n| n.as_str() == PlanningTask::Events.label())
        .count();
    assert_eq!(event_calls, 2);
    assert!(
        events
            .calls
            .lock()
            .unwrap()
            .iter()
            .all(|s| !s.contains("protocol_correction"))
    );
}

#[tokio::test]
async fn failed_foreground_records_but_never_accepts_parallel_events() {
    retry_after_failure(Failure::Foreground).await;
}

#[tokio::test]
async fn events_replay_depends_on_the_foreground_preparation() {
    retry_after_failure(Failure::Writer).await;
}

#[tokio::test]
async fn scene_recognitions_follow_exits_and_entries_on_cold_and_prewarmed_turns() {
    for warm in [false, true] {
        let (_dir, storage) = database().await;
        let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
            .await
            .unwrap();
        let session = warmup_drama(&storage, &session).await;
        let mut config = endpoint_prompts();
        config.planner.as_mut().unwrap().relationships.enabled = true;
        config.edit_drama(|d| {
            *d.turn_pressure_mut() = 0.0;
            *d.minute_cap_mut() = 0.0;
        });
        let runtime = Arc::new(
            fixture_runtime(
                storage.clone(),
                FakeWriter::successful(2),
                FakeReviewClient::passing(2),
                config,
            )
            .unwrap()
            .with_fixture_recognition(Arc::new(EndpointClient::default()))
            .fixture_client(
                [PlanningTask::Foreground, PlanningTask::Background],
                Arc::new(SceneChanges),
            ),
        );
        let mut selected = runtime.open_foreground(&session.id).unwrap();
        for (request_id, present) in [("exit", false), ("enter", true)] {
            if warm {
                runtime
                    .prewarm_world_recognition(&mut selected)
                    .await
                    .unwrap()
                    .unwrap()
                    .await
                    .unwrap();
            }
            runtime
                .run_turn_in(&mut selected, "继续", request_id, &|_| {}, None)
                .await
                .unwrap();
            let state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
                .await
                .unwrap();
            assert_eq!(
                state.background.foreground.iter().any(|a| a == "巧克力"),
                present
            );
            let attempt = storage
                .attempts(&session.id)
                .await
                .unwrap()
                .into_iter()
                .find(|a| a.request_id == request_id)
                .unwrap();
            let stages = storage.stages(&attempt.id).await.unwrap();
            for task in [
                PlanningTask::Persona,
                PlanningTask::Interaction,
                PlanningTask::Relationships,
            ] {
                let recognition = stages.iter().find(|s| s.stage == task.label()).unwrap();
                let input: Value =
                    serde_json::from_str(recognition.input.as_ref().unwrap()).unwrap();
                assert_eq!(
                    input["foreground"],
                    json!(state.background.foreground),
                    "{task:?}"
                );
            }
        }
    }
}
