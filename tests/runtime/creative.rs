use super::support::{
    CreativeClient, EndpointClient, FakeReviewClient, FakeWriter, database, draft,
    endpoint_prompts, event_prompts, warmup_drama,
};
use crate::common::{PlanningFixture, fixture_runtime};
use nekos::components::error::Error as ComponentError;
use nekos::components::planning::persistence::planning_state;
use nekos::components::sessions::{create_session, fork_before_validating_planning};
use nekos::inference::Error as InferenceError;
use std::sync::Arc;
use tokio::sync::Barrier;

#[tokio::test]
async fn event_preparation_replays_across_writer_failure_and_fork_inherits_slots() {
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let planner = EndpointClient::default();
    let creator = CreativeClient::default();
    let mut config = event_prompts();
    // This replay fixture needs a quiet next turn; production cooldown is now zero.
    crate::typestate::edit_drama(&mut config, |drama| {
        drama.intervention_mut().cooldown_turns = 2;
    });
    let initial = planning_state(&storage, &session.boundary()).await.unwrap();
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::new(vec![Err(ComponentError::InvalidModelOutput(
            "writer failed".into(),
        )
        .into())]),
        FakeReviewClient::passing(1),
        config.clone(),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()))
    .with_fixture_creative(Arc::new(creator.clone()));
    assert!(runtime.run_turn(&session.id, "", "fail").await.is_err());
    assert_eq!(
        planning_state(&storage, &session.boundary()).await.unwrap(),
        initial
    );
    assert_eq!(creator.calls.lock().unwrap().len(), 1);
    let writer = FakeWriter::successful(2);
    let received_inputs = writer.writes.clone();
    let runtime = fixture_runtime(
        storage.clone(),
        writer,
        FakeReviewClient::passing(2),
        config,
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()))
    .with_fixture_creative(Arc::new(creator.clone()));
    let first = runtime.run_turn(&session.id, "", "retry").await.unwrap();
    let second = runtime.run_turn(&session.id, "继续", "next").await.unwrap();
    assert_eq!(creator.calls.lock().unwrap().len(), 1);
    assert_eq!(planner.calls.lock().unwrap().len(), 8);
    let state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap();
    assert!(
        state.drama.as_ref().unwrap().directions[0]
            .opening
            .is_some()
    );
    assert!(state.drama.as_ref().unwrap().creative.events.is_empty()); // Proposal did not become a fact.
    let writer_input = received_inputs.lock().unwrap()[0].clone();
    assert!(writer_input.contains("realization"));
    assert!(!writer_input.contains("scale_weight"));
    assert!(!writer_input.contains("relation_weight"));
    assert!(!writer_input.contains("persona_facets\":\"mostly_"));
    assert!(writer_input.contains("开端"));
    assert!(!writer_input.contains("相容细节4") || !writer_input.contains("相容细节3")); // Only selected candidate.
    let fork = fork_before_validating_planning(&storage, &session.id, &second.turn_id)
        .await
        .unwrap();
    let mut boundary = storage.boundary(&session.id).await.unwrap();
    boundary.head = Some(first.turn_id);
    assert_eq!(
        planning_state(&storage, &fork.boundary()).await.unwrap(),
        planning_state(&storage, &boundary).await.unwrap()
    );
}

#[tokio::test]
async fn no_opening_candidates_keeps_base_and_time_pressure() {
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let creator = CreativeClient {
        empty: true,
        ..Default::default()
    };
    let mut config = event_prompts();
    crate::typestate::edit_drama(&mut config, |drama| {
        drama.event_designer_mut().opening_comedy.enabled = true;
        drama.event_designer_mut().opening_comedy.probability = 1.0;
    });
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        config,
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(EndpointClient::default()))
    .with_fixture_creative(Arc::new(creator.clone()));
    runtime.run_turn(&session.id, "", "one").await.unwrap();
    let state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert!((state.pressure - 12.2).abs() < f64::EPSILON);
    assert!(state.directions.is_empty());
    assert!(state.pending_allocation.is_none());
    assert_eq!(creator.calls.lock().unwrap().len(), 1);
    let trace = state.creative.opening_trace.unwrap();
    assert_eq!(trace["opening_comedy"]["requested"], true);
    assert!(trace["selected_index"].is_null());
}

#[tokio::test]
async fn creative_timeout_does_not_commit_world_or_consume_draws() {
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let before = planning_state(&storage, &session.boundary()).await.unwrap();
    let mut p = event_prompts();
    crate::typestate::edit_drama(&mut p, |drama| {
        drama.event_designer_mut().opening.timeout_seconds = 1;
    });
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        p,
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(EndpointClient::default()))
    .with_fixture_creative(Arc::new(CreativeClient {
        slow: true,
        ..Default::default()
    }));
    assert!(matches!(
        runtime.run_turn(&session.id, "", "timeout").await,
        Err(ref error) if matches!(error.downcast_ref::<InferenceError>(), Some(InferenceError::RequestTimeout(_)))
    ));
    assert_eq!(
        planning_state(&storage, &session.boundary()).await.unwrap(),
        before
    );
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 3);
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn actual_event_close_setup_establishment_and_priority_payoff_use_final_text() {
    use nekos::components::planning::drama::events::*;
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let planner = EndpointClient::default();
    let creator = CreativeClient::default();
    let mut p = endpoint_prompts();
    crate::typestate::edit_drama(&mut p, |drama| {
        *drama.turn_pressure_mut() = 0.0;
    });
    crate::typestate::edit_drama(&mut p, |drama| {
        *drama.minute_cap_mut() = 0.0;
    });
    let writer = FakeWriter::new(vec![
        Ok(draft("巧克力：发现贝壳了，我想做挂件。")),
        Ok(draft("红豆：挂件做好了。")),
        Ok(draft("巧克力：我把挂件收好了。")),
        Ok(draft("巧克力：大家看看我的挂件！")),
        Ok(draft("香草：看到了，很好看。")),
    ]);
    let received_inputs = writer.writes.clone();
    let runtime = fixture_runtime(storage.clone(), writer, FakeReviewClient::passing(5), p)
        .unwrap()
        .with_fixture_recognition(Arc::new(planner.clone()))
        .with_fixture_creative(Arc::new(creator.clone()));
    runtime.run_turn(&session.id, "", "start").await.unwrap();
    let cite = |turn| Citation { turn };
    let mut actual = ActualEvent {
        id: "shell-event".into(),
        source_direction: None,
        actors: vec!["巧克力".into(), "红豆".into()],
        cause: "发现贝壳".into(),
        matter: "做挂件".into(),
        changes: vec![],
        unresolved: vec!["制作挂件".into()],
        player_dependency: None,
        status: EventStatus::Active,
        evidence: vec![cite(1)],
    };
    planner.facts.lock().unwrap().events = vec![actual.clone()];
    runtime.run_turn(&session.id, "", "finish").await.unwrap();
    actual.status = EventStatus::Completed;
    actual.unresolved.clear();
    actual.changes.push("挂件做好".into());
    actual.evidence.push(cite(2));
    planner.facts.lock().unwrap().events.clear();
    planner.facts.lock().unwrap().event_updates = vec![actual.into()];
    runtime.run_turn(&session.id, "", "setup").await.unwrap();
    let state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert_eq!(state.creative.hooks[0].status, HookStatus::Proposed);
    assert!(state.creative.events[0].source_direction.is_none()); // Spontaneous Writer event.
    assert_eq!(creator.calls.lock().unwrap().len(), 1);
    assert!(received_inputs.lock().unwrap()[2].contains("optional_setups"));
    let id = state.creative.hooks[0].id.clone();
    planner.facts.lock().unwrap().events.clear();
    planner.facts.lock().unwrap().event_updates.clear();
    planner.facts.lock().unwrap().hooks = vec![HookReview {
        id: id.clone(),
        status: HookStatus::Ready,
        evidence: vec![cite(3)],
        reason: "挂件已收好，可以展示".into(),
    }];
    runtime.run_turn(&session.id, "", "payoff").await.unwrap();
    assert_eq!(creator.calls.lock().unwrap().len(), 2);
    assert_eq!(creator.calls.lock().unwrap()[1]["phase"], "payoff");
    assert!(
        creator
            .calls
            .lock()
            .unwrap()
            .iter()
            .all(|input| input.get("opening_comedy").is_none())
    );
    let state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert!(state.directions.is_empty()); // Priority payoff is not a facet allocation.
    assert_eq!(
        state.creative.selected_payoff.as_ref().map(|p| &p.hook_id),
        Some(&id)
    );
    assert_eq!(
        state
            .creative
            .selected_payoff
            .as_ref()
            .unwrap()
            .opening
            .selection_actors,
        vec!["巧克力"]
    );
    assert_eq!(state.creative.hooks[0].status, HookStatus::Ready); // No uncommitted success.
    assert!(received_inputs.lock().unwrap()[3].contains("payoff_opening"));
    planner.facts.lock().unwrap().hooks = vec![HookReview {
        id,
        status: HookStatus::Recovered,
        evidence: vec![cite(3), cite(4)],
        reason: "已经实际展示".into(),
    }];
    runtime.run_turn(&session.id, "", "record").await.unwrap();
    let state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert_eq!(state.creative.hooks[0].status, HookStatus::Recovered);
    assert_eq!(creator.calls.lock().unwrap().len(), 2);
    assert_eq!(planner.calls.lock().unwrap().len(), 20);
}

#[tokio::test]
async fn designer_setups_and_opening_run_concurrently() {
    use nekos::components::planning::drama::events::ActualEvent;
    use nekos::components::planning::drama::events::Citation;
    use nekos::components::planning::drama::events::EventStatus;
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let planner = EndpointClient::default();
    planner.facts.lock().unwrap().events = vec![ActualEvent {
        id: "closed-shell".into(),
        source_direction: None,
        actors: vec!["巧克力".into()],
        cause: "发现贝壳".into(),
        matter: "收好贝壳".into(),
        changes: vec!["挂件收好了".into()],
        unresolved: vec![],
        player_dependency: None,
        status: EventStatus::Completed,
        evidence: vec![Citation { turn: 3 }],
    }];
    let creator = CreativeClient {
        ready: Some(Arc::new(Barrier::new(2))),
        ..Default::default()
    };
    // Concurrency must not depend on drawing a player counterpart outside the current scene.
    let mut prompts = event_prompts();
    crate::typestate::edit_drama(&mut prompts, |config| {
        config.facets_mut().truncate(1);
        config.facets_mut()[0].characters = vec!["巧克力".into()];
        config.facets_mut()[0].profiles =
            vec![nekos::components::planning::drama::realization::Profile {
                scale: nekos::components::planning::drama::realization::Scale::MultiBeat,
                scale_weight: 1,
                relation_weight: 1,
                required: false,
                relation: nekos::components::planning::drama::realization::Relation::Participation,
                target: nekos::components::planning::drama::realization::Target::SceneNpc,
            }];
        config.characterizations_mut().candidates.clear();
    });
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        prompts,
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner))
    .with_fixture_creative(Arc::new(creator.clone()));
    tokio::time::timeout(
        std::time::Duration::from_secs(3),
        runtime.run_turn(&session.id, "", "parallel-designer"),
    )
    .await
    .unwrap_or_else(|e| {
        panic!(
            "concurrent designer calls timed out: {e}; started={:?}",
            creator.calls.lock().unwrap()
        )
    })
    .unwrap();
    let calls = creator.calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert!(calls.iter().any(|c| c["phase"] == "setups"));
    assert!(calls.iter().any(|c| c["phase"] == "opening"));
    assert!(
        calls
            .iter()
            .find(|c| c["phase"] == "setups")
            .unwrap()
            .get("opening_comedy")
            .is_none()
    );
    assert!(calls.iter().find(|c| c["phase"] == "opening").unwrap()["opening_comedy"].is_object());
}

#[tokio::test]
async fn comedy_policy_change_invalidates_preparation_without_changing_candidate_draw() {
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let creator = CreativeClient::default();
    let planner = EndpointClient::default();
    let mut config = event_prompts();
    crate::typestate::edit_drama(&mut config, |drama| {
        drama.event_designer_mut().opening_comedy.enabled = true;
        drama.event_designer_mut().opening_comedy.probability = 0.0;
    });
    let first_writer = FakeWriter::new(vec![Err(ComponentError::InvalidModelOutput(
        "writer failed".into(),
    )
    .into())]);
    let first_inputs = first_writer.writes.clone();
    let runtime = fixture_runtime(
        storage.clone(),
        first_writer,
        FakeReviewClient::passing(1),
        config.clone(),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()))
    .with_fixture_creative(Arc::new(creator.clone()));
    let before = planning_state(&storage, &session.boundary()).await.unwrap();
    assert!(
        runtime
            .run_turn(&session.id, "", "ordinary-failed")
            .await
            .is_err()
    );
    assert_eq!(
        planning_state(&storage, &session.boundary()).await.unwrap(),
        before
    );
    crate::typestate::edit_drama(&mut config, |drama| {
        drama.event_designer_mut().opening_comedy.probability = 1.0;
    });
    let writer = FakeWriter::successful(1);
    let inputs = writer.writes.clone();
    let runtime = fixture_runtime(
        storage.clone(),
        writer,
        FakeReviewClient::passing(1),
        config,
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner))
    .with_fixture_creative(Arc::new(creator.clone()));
    runtime
        .run_turn(&session.id, "", "comedy-retry")
        .await
        .unwrap();
    let calls = creator.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 2); // Old ordinary candidate batch must not be replayed.
    assert_eq!(calls[0]["opening_comedy"]["requested"], false);
    assert_eq!(calls[1]["opening_comedy"]["requested"], true);
    assert_eq!(
        calls[0]["opening_comedy"]["roll"],
        calls[1]["opening_comedy"]["roll"]
    );
    // Fixture returns the same candidates; only the creative request mode changed.
    let before_writer = first_inputs.lock().unwrap()[0].clone();
    let after_writer = inputs.lock().unwrap()[0].clone();
    for n in 0..5 {
        let marker = format!("相容细节{n}");
        assert_eq!(
            before_writer.contains(&marker),
            after_writer.contains(&marker)
        );
    }
    let committed = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap();
    assert_eq!(
        committed.drama.unwrap().creative.opening_trace.unwrap()["opening_comedy"],
        calls[1]["opening_comedy"]
    );
}
