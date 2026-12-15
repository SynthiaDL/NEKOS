use super::support::{
    EndpointClient, FakeReviewClient, FakeWriter, database, draft, event_prompts, output,
    warmup_drama,
};
use crate::support::{PlanningFixture, fixture_runtime};
use nekos::components::error::Error as ComponentError;
use nekos::components::planning::PlanningTask;
use nekos::components::planning::drama::events::{
    EnvironmentReview, EnvironmentTier, EnvironmentTriggerKind,
};
use nekos::components::planning::persistence::planning_state;
use nekos::components::planning::proposals::catalog;
use nekos::components::sessions::create_session;
use nekos_contracts::persistence::AttemptStatus;
use nekos_inference::types::{ModelOutput, StructuredClient, StructuredRequest};
use serde_json::{Value, json};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use tokio::sync::Barrier;

#[derive(Clone)]
struct EnvironmentAssessmentClient {
    trigger_kind: &'static str,
    calls: Arc<Mutex<usize>>,
}

impl EnvironmentAssessmentClient {
    fn first_only(trigger_kind: &'static str) -> Self {
        Self {
            trigger_kind,
            calls: Arc::new(Mutex::new(0)),
        }
    }
}

impl StructuredClient for EnvironmentAssessmentClient {
    fn cache_identity(&self) -> Option<String> {
        Some("environment-assessment-fixture".into())
    }
    fn model_name(&self) -> &'static str {
        "environment-assessment-fixture"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete(
        &self,
        request: StructuredRequest,
    ) -> Pin<Box<dyn Future<Output = nekos_inference::Result<ModelOutput<Value>>> + Send + '_>>
    {
        Box::pin(async move {
            assert_eq!(request.name, PlanningTask::TurnAssessment.label());
            let input: Value = serde_json::from_str(&request.input.text())?;
            assert_eq!(input["dormant_wishes"], json!([]));
            let mut count = self.calls.lock().unwrap();
            *count += 1;
            let kind = if *count > 1 {
                "none"
            } else {
                self.trigger_kind
            };
            let verdict = json!({
                "tone_category": "routine_neutral", "interaction_targets": [],
                "trigger_kind": kind, "evaluations": []
            });
            Ok(output(verdict))
        })
    }
}

fn opportunity(text: &str) -> Value {
    let world = text
        .lines()
        .filter_map(|s| serde_json::from_str::<Value>(s).ok())
        .find(|v| v.get("environment_opportunity").is_some())
        .expect("writer opportunity");
    assert!(world.get("environment_proposal").is_none());
    world["environment_opportunity"].clone()
}

#[tokio::test]
async fn writer_creates_environment_and_events_records_only_the_committed_condition() {
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let mut config = super::support::environment_prompts();
    config.edit_drama(|drama| {
        let env = &mut drama.event_designer_mut().environment;
        env.offbeat_probability = 1.0;
        env.cooldown_turns = 2;
    });
    let endpoint = super::support::environment_endpoint();
    let writer = FakeWriter::new(vec![
        Ok(draft("[一只鸽子在店门口敲玻璃。]")),
        Ok(draft("红豆：又来啦？")),
    ]);
    let captured = writer.writes.clone();
    let runtime = Arc::new(
        fixture_runtime(
            storage.clone(),
            writer,
            FakeReviewClient::passing(2),
            config,
        )
        .unwrap()
        .with_fixture_recognition(endpoint.clone()),
    );
    let mut selected = runtime.open_foreground(&session.id).unwrap();
    runtime
        .run_turn_in(&mut selected, "推门", "entry", &|_| {}, None)
        .await
        .unwrap();
    let view = opportunity(&captured.lock().unwrap()[0]);
    assert_eq!(
        view,
        json!({"trigger_kind":"entry","creative_goal":"FIXTURE_RARE_CONDITION",
        "recent_conditions":[],"contract":"FIXTURE_ENVIRONMENT_WRITER_CONTRACT"})
    );
    let head = storage.boundary(&session.id).await.unwrap();
    let before = planning_state(&storage, &head).await.unwrap();
    let drama = before.drama.as_ref().unwrap();
    assert!(catalog(drama, 4).is_empty());
    assert!(drama.creative.selected_environment.is_none());
    assert!(drama.creative.recent_realized_environments.is_empty());
    assert_eq!(drama.creative.environment_cooldown_remaining, 0);
    let pending = drama.creative.pending_environment_review.as_ref().unwrap();
    assert_eq!(pending.turn, 4);
    assert_eq!(pending.trigger_kind, EnvironmentTriggerKind::Entry);
    assert_eq!(pending.departure_tier, EnvironmentTier::Offbeat);
    endpoint.facts.lock().unwrap().environment_review = Some(EnvironmentReview {
        turn: 4,
        condition: Some("鸽子敲玻璃".into()),
    });
    let worker = runtime
        .prewarm_world_recognition(&mut selected)
        .await
        .unwrap()
        .unwrap();
    worker.await.unwrap();
    assert_eq!(planning_state(&storage, &head).await.unwrap(), before);
    runtime
        .run_turn_in(&mut selected, "接着看", "next", &|_| {}, None)
        .await
        .unwrap();
    let view = opportunity(&captured.lock().unwrap()[1]);
    assert_eq!(view["recent_conditions"], json!(["鸽子敲玻璃"]));
    let after = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap();
    let state = &after.drama.as_ref().unwrap().creative;
    assert_eq!(state.environment_cooldown_remaining, 2);
    assert_eq!(state.recent_realized_environments.len(), 1);
    assert_eq!(
        state.recent_realized_environments[0].condition,
        "鸽子敲玻璃"
    );
    assert_eq!(state.recent_realized_environments[0].turn, 4);
    assert_eq!(state.pending_environment_review.as_ref().unwrap().turn, 5);
    let calls = endpoint.calls.lock().unwrap();
    let pending_inputs: Vec<_> = calls
        .iter()
        .filter_map(|s| serde_json::from_str::<Value>(s).ok())
        .filter_map(|v| {
            v.pointer("/drama/state/creative/pending_environment_beat")
                .cloned()
        })
        .collect();
    assert_eq!(
        pending_inputs,
        vec![json!({"turn":4,"trigger_kind":"entry"})]
    );
}

#[tokio::test]
async fn skipped_mid_scene_keeps_pressure_and_writer_retry_reuses_assessment() {
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let before = planning_state(&storage, &session.boundary()).await.unwrap();
    let mut cfg = event_prompts();
    cfg.edit_drama(|drama| {
        let env = &mut drama.event_designer_mut().environment;
        env.enabled = true;
        env.turn_pressure = 4.0;
        env.minute_cap = 0.0;
        env.offbeat_probability = 0.0;
        env.probability_divisor = 4.0;
    });
    let gate = Arc::new(EnvironmentAssessmentClient::first_only("mid_scene"));
    let endpoint = Arc::new(EndpointClient::default());
    let writer = FakeWriter::new(vec![Err(ComponentError::InvalidModelOutput(
        "writer failed".into(),
    )
    .into())]);
    let captured = writer.writes.clone();
    let first = fixture_runtime(
        storage.clone(),
        writer,
        FakeReviewClient::passing(1),
        cfg.clone(),
    )
    .unwrap()
    .with_fixture_recognition(endpoint.clone())
    .fixture_client([PlanningTask::TurnAssessment], gate.clone());
    assert!(first.run_turn(&session.id, "继续", "retry").await.is_err());
    assert_eq!(
        planning_state(&storage, &session.boundary()).await.unwrap(),
        before
    );
    let initial = opportunity(&captured.lock().unwrap()[0]);
    assert_eq!(initial["creative_goal"], "FIXTURE_DAILY_CONDITION");
    let writer = FakeWriter::successful(2);
    let inputs = writer.writes.clone();
    let runtime = fixture_runtime(storage.clone(), writer, FakeReviewClient::passing(2), cfg)
        .unwrap()
        .with_fixture_recognition(endpoint)
        .fixture_client([PlanningTask::TurnAssessment], gate.clone());
    runtime
        .run_turn(&session.id, "继续", "retry")
        .await
        .unwrap();
    assert_eq!(*gate.calls.lock().unwrap(), 1);
    assert_eq!(opportunity(&inputs.lock().unwrap()[0]), initial);
    let t = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap();
    assert!((t.drama.as_ref().unwrap().creative.environment_pressure - 4.0).abs() < f64::EPSILON);
    runtime
        .run_turn(&session.id, "回应", "settle")
        .await
        .unwrap();
    assert!(!inputs.lock().unwrap()[1].contains("environment_opportunity"));
    let t = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap();
    let creative = &t.drama.as_ref().unwrap().creative;
    assert!(creative.pending_environment_review.is_none());
    assert!(creative.recent_realized_environments.is_empty());
    assert_eq!(creative.environment_cooldown_remaining, 0);
    assert!((creative.environment_pressure - 4.0).abs() < f64::EPSILON);
}

#[tokio::test]
async fn wrong_environment_turn_cannot_advance_or_replace_committed_state() {
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let endpoint = super::support::environment_endpoint();
    let writer = FakeWriter::successful(2);
    let inputs = writer.writes.clone();
    let runtime = fixture_runtime(
        storage.clone(),
        writer,
        FakeReviewClient::passing(2),
        super::support::environment_prompts(),
    )
    .unwrap()
    .with_fixture_recognition(endpoint.clone());
    runtime.run_turn(&session.id, "进门", "env").await.unwrap();
    let head = storage.boundary(&session.id).await.unwrap();
    let before = planning_state(&storage, &head).await.unwrap();
    endpoint.facts.lock().unwrap().environment_review = Some(EnvironmentReview {
        turn: 3,
        condition: Some("旧事".into()),
    });
    let error = runtime
        .run_turn(&session.id, "继续", "wrong-turn")
        .await
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("environment_review"),
        "{error:?}"
    );
    assert_eq!(storage.boundary(&session.id).await.unwrap(), head);
    assert_eq!(planning_state(&storage, &head).await.unwrap(), before);
    assert_eq!(inputs.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn environment_turn_cancellation_persists_cancelled_attempt_without_committing() {
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let before = planning_state(&storage, &session.boundary()).await.unwrap();
    let writer = FakeWriter::concurrent(Arc::new(Barrier::new(2)));
    let runtime = fixture_runtime(
        storage.clone(),
        writer,
        FakeReviewClient::passing(1),
        super::support::environment_prompts(),
    )
    .unwrap()
    .with_fixture_recognition(super::support::environment_endpoint());
    let (tx, rx) = tokio::sync::oneshot::channel();
    let started = Arc::new(tokio::sync::Notify::new());
    let signal = started.clone();
    let sid = session.id.clone();
    let handle = tokio::spawn(async move {
        let progress = move |event| {
            if event == nekos::orchestrator::TurnProgress::DraftGeneration {
                signal.notify_one();
            }
        };
        runtime
            .run_turn_cancellable(&sid, "推门", "env-cancel", &progress, Some(rx))
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), started.notified())
        .await
        .unwrap();
    tx.send(()).unwrap();
    assert!(handle.await.unwrap().is_err());
    assert_eq!(
        planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
            .await
            .unwrap(),
        before
    );
    assert_eq!(
        storage
            .attempts(&session.id)
            .await
            .unwrap()
            .last()
            .unwrap()
            .status,
        AttemptStatus::Cancelled
    );
}
