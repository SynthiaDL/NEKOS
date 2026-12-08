use super::support::{
    CreativeClient, EndpointClient, FakeReviewClient, FakeWriter, database, draft,
    endpoint_prompts, event_prompts, warmup_drama,
};
use crate::common::{PlanningFixture, fixture_runtime};
use nekos::components::error::Error as ComponentError;
use nekos::components::planning::drama::events::{Citation, HookReview, HookStatus};
use nekos::components::planning::persistence::planning_state;
use nekos::components::sessions::{create_session, fork_before_validating_planning};
use nekos_inference::Error as InferenceError;
use std::sync::Arc;

#[tokio::test]
async fn event_preparation_replays_across_writer_failure_and_fork_inherits_slots() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&runtime_fixture, &storage, &session).await;
    let planner = EndpointClient::default();
    let creator = CreativeClient::default();
    let mut config = event_prompts(&runtime_fixture);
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
    // Two committed turns × 5 Batch-1 tasks (4 recognition + TurnTone for facet_comedy); retry replays turn 1 from cache.
    assert_eq!(planner.calls.lock().unwrap().len(), 10);
    let state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap();
    assert!(
        state.drama.as_ref().unwrap().directions[0]
            .opening
            .is_some()
    );
    assert!(state.drama.as_ref().unwrap().creative.hooks.is_empty()); // Proposal did not become a fact.
    let writer_input = received_inputs.lock().unwrap()[0].clone();
    assert!(writer_input.contains("realization"));
    assert!(!writer_input.contains("scale_weight"));
    assert!(!writer_input.contains("relation_weight"));
    assert!(!writer_input.contains("persona_facets\":\"mostly_"));
    assert!(writer_input.contains("开端"));
    assert!(!writer_input.contains("开端4：") || !writer_input.contains("开端3：")); // Only selected candidate.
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
async fn no_comedy_candidates_keeps_installed_direction_and_normal_accounting() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&runtime_fixture, &storage, &session).await;
    let creator = CreativeClient {
        empty: true,
        ..Default::default()
    };
    let mut config = event_prompts(&runtime_fixture);
    crate::typestate::edit_drama(&mut config, |drama| {
        drama.event_designer_mut().facet_comedy.enabled = true;
        drama.event_designer_mut().facet_comedy.probability = 1.0;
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
        .into_state()
        .drama
        .unwrap();
    assert!(state.pressure.abs() < f64::EPSILON);
    assert!(!state.directions.is_empty());
    assert!(state.directions.iter().all(|d| d.opening.is_none()));
    assert_eq!(creator.calls.lock().unwrap().len(), 1);
    let trace = state.creative.opening_trace.unwrap();
    assert_eq!(trace["facet_comedy"]["requested"], true);
    assert!(trace["selected_index"].is_null());
}

#[tokio::test]
async fn creative_timeout_does_not_commit_world_or_consume_draws() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&runtime_fixture, &storage, &session).await;
    let before = planning_state(&storage, &session.boundary()).await.unwrap();
    let mut p = event_prompts(&runtime_fixture);
    crate::typestate::edit_drama(&mut p, |drama| {
        drama.event_designer_mut().comedy.timeout_seconds = 1;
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
async fn prewarmed_setup_establishment_and_priority_payoff_use_final_text() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    use nekos::components::planning::drama::events::*;
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let planner = EndpointClient::default();
    let creator = CreativeClient::default();
    let mut p = endpoint_prompts(&runtime_fixture);
    crate::typestate::edit_drama(&mut p, |drama| {
        *drama.turn_pressure_mut() = 0.0;
    });
    crate::typestate::edit_drama(&mut p, |drama| {
        *drama.minute_cap_mut() = 0.0;
    });
    let writer = FakeWriter::new(vec![
        Ok(draft("巧克力：发现贝壳了，我想做挂件。")),
        Ok(draft("巧克力：我把挂件收好了。")),
        Ok(draft("巧克力：大家看看我的挂件！")),
        Ok(draft("香草：看到了，很好看。")),
    ]);
    let received_inputs = writer.writes.clone();
    let release = Arc::new(tokio::sync::Barrier::new(2));
    let gated_setup = CreativeClient {
        ready: Some(release.clone()),
        ..creator.clone()
    };
    let runtime = Arc::new(
        fixture_runtime(storage.clone(), writer, FakeReviewClient::passing(4), p)
            .unwrap()
            .with_fixture_recognition(Arc::new(planner.clone()))
            .with_fixture_creative(Arc::new(creator.clone()))
            .fixture_client(
                [nekos::components::planning::PlanningTask::Setups],
                Arc::new(gated_setup),
            ),
    );
    let mut selected = runtime.open_foreground(&session.id).unwrap();
    runtime
        .run_turn_in(&mut selected, "", "start", &|_| {}, None)
        .await
        .unwrap();

    // Post-commit idle prewarm scans latest committed turn (turn 1) and does not mutate disk state yet.
    let before_prewarm = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let worker = runtime
        .prewarm_setups(&mut selected, move |id| {
            let _ = tx.send(id.to_owned());
        })
        .await
        .unwrap()
        .expect("setup prewarm worker should start after turn 1");
    let waiting = tokio::sync::Notify::new();
    let progress = |stage| {
        if matches!(stage, nekos::orchestrator::TurnProgress::SetupAdoption) {
            waiting.notify_one();
        }
    };
    let turn = runtime.run_turn_in(&mut selected, "", "setup", &progress, None);
    let release_after_recognition = async {
        waiting.notified().await;
        assert_eq!(
            planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
                .await
                .unwrap(),
            before_prewarm
        );
        release.wait().await;
    };
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        let (result, ()) = tokio::join!(turn, release_after_recognition);
        result.unwrap();
    })
    .await
    .unwrap();
    let prewarm_id = rx.await.unwrap();
    worker.await.unwrap();
    let prewarm_stages = storage.stages(&prewarm_id).await.unwrap();
    assert!(
        prewarm_stages
            .iter()
            .any(|s| s.stage == "drama_setups" && s.input.is_some())
    );
    assert_eq!(creator.calls.lock().unwrap().len(), 1);
    assert_eq!(creator.call_names.lock().unwrap()[0], "drama_setups");
    assert!(creator.calls.lock().unwrap()[0].get("phase").is_none());
    assert_eq!(
        creator.calls.lock().unwrap()[0]["target_turns"],
        serde_json::json!([1])
    );

    let state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .into_state()
        .drama
        .unwrap();
    assert_eq!(state.creative.hooks.len(), 1);
    assert_eq!(state.creative.hooks[0].status, HookStatus::Established);
    assert_eq!(state.creative.hooks[0].evidence, vec![Citation { turn: 1 }]);
    assert_eq!(state.creative.last_setup_turn, Some(1));
    assert_eq!(creator.calls.lock().unwrap().len(), 1);
    assert!(!received_inputs.lock().unwrap()[1].contains("optional_setups"));

    let cite = |turn| Citation { turn };
    let id = state.creative.hooks[0].id.clone();
    planner.facts.lock().unwrap().hooks = vec![HookReview {
        id: id.clone(),
        status: HookStatus::Ready,
        evidence: vec![cite(2)],
    }];
    runtime
        .run_turn_in(&mut selected, "", "payoff", &|_| {}, None)
        .await
        .unwrap();
    assert_eq!(creator.calls.lock().unwrap().len(), 2);
    assert_eq!(creator.call_names.lock().unwrap()[1], "drama_payoff");
    assert!(creator.calls.lock().unwrap()[1].get("phase").is_none());
    assert!(
        creator
            .calls
            .lock()
            .unwrap()
            .iter()
            .all(|input| input.get("facet_comedy").is_none())
    );
    let state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .into_state()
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
    assert!(received_inputs.lock().unwrap()[2].contains("\"payoff\":{\"premise\":"));
    assert!(!received_inputs.lock().unwrap()[2].contains("payoff_opening"));

    planner.facts.lock().unwrap().hooks = vec![HookReview {
        id,
        status: HookStatus::Recovered,
        evidence: vec![cite(2), cite(3)],
    }];
    runtime
        .run_turn_in(&mut selected, "", "record", &|_| {}, None)
        .await
        .unwrap();
    let state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .into_state()
        .drama
        .unwrap();
    assert_eq!(state.creative.hooks[0].status, HookStatus::Recovered);
    assert_eq!(creator.calls.lock().unwrap().len(), 2);
    assert_eq!(planner.calls.lock().unwrap().len(), 16);
}

#[tokio::test]
async fn prewarm_setups_respects_boundary_dedup_and_active_hook_cap() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&runtime_fixture, &storage, &session).await;
    let planner = EndpointClient::default();
    let creator = CreativeClient::default();
    let mut prompts = endpoint_prompts(&runtime_fixture);
    crate::typestate::edit_drama(&mut prompts, |config| {
        *config.turn_pressure_mut() = 0.0;
        *config.minute_cap_mut() = 0.0;
        config.event_designer_mut().setups.max_active_hooks = 1;
        config.event_designer_mut().setups.history =
            nekos::components::context::HistoryPolicy::compact(20_000, 2).unwrap();
    });
    let runtime = Arc::new(
        fixture_runtime(
            storage.clone(),
            FakeWriter::successful(2),
            FakeReviewClient::passing(2),
            prompts,
        )
        .unwrap()
        .with_fixture_recognition(Arc::new(planner.clone()))
        .with_fixture_creative(Arc::new(creator.clone())),
    );
    let mut selected = runtime.open_foreground(&session.id).unwrap();

    assert_eq!(
        runtime.debug_config().setups.unwrap().history,
        nekos::components::context::HistoryPolicy::compact(20_000, 2).unwrap()
    );

    // First prewarm scans latest committed turn (3); calling again on same boundary is deduped.
    let worker = runtime
        .prewarm_setups(&mut selected, |_| {})
        .await
        .unwrap()
        .expect("first setup prewarm should start");
    tokio::time::timeout(std::time::Duration::from_secs(5), worker)
        .await
        .unwrap()
        .unwrap();
    assert!(
        runtime
            .prewarm_setups(&mut selected, |_| {})
            .await
            .unwrap()
            .is_none(),
        "second prewarm on same boundary must reuse pending result"
    );
    assert_eq!(creator.calls.lock().unwrap().len(), 1);

    // Commit turn 4: adopts the 1 prewarmed hook (reaching max_active_hooks = 1).
    runtime
        .run_turn_in(&mut selected, "", "adopt", &|_| {}, None)
        .await
        .unwrap();
    let state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .into_state()
        .drama
        .unwrap();
    assert_eq!(state.creative.active_hook_count(None), 1);
    assert_eq!(state.creative.last_setup_turn, Some(3));

    // Pool is full (1 >= max_active_hooks = 1) -> prewarm_setups must skip without calling model.
    assert!(
        runtime
            .prewarm_setups(&mut selected, |_| {})
            .await
            .unwrap()
            .is_none(),
        "full hook pool must skip setup prewarm"
    );
    assert_eq!(creator.calls.lock().unwrap().len(), 1);

    // Next turn invalidates the active hook via Events review (active_hook_count returns to 0) -> prewarm resumes for turn 5.
    planner.facts.lock().unwrap().hooks = vec![HookReview {
        id: state.creative.hooks[0].id.clone(),
        status: HookStatus::Invalidated,
        evidence: vec![Citation { turn: 4 }],
    }];
    runtime
        .run_turn_in(&mut selected, "", "expire", &|_| {}, None)
        .await
        .unwrap();
    let (published, prewarm_id) = tokio::sync::oneshot::channel();
    let worker2 = runtime
        .prewarm_setups(&mut selected, move |id| {
            let _ = published.send(id.to_owned());
        })
        .await
        .unwrap()
        .expect("prewarm should resume once pool drops below cap");
    tokio::time::timeout(std::time::Duration::from_secs(5), worker2)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(creator.calls.lock().unwrap().len(), 2);
    assert_eq!(
        creator.calls.lock().unwrap()[1]["target_turns"],
        serde_json::json!([5])
    );
    runtime
        .set_foreground_player(&mut selected, "新主控")
        .await
        .unwrap();
    let obsolete_id = prewarm_id.await.unwrap();
    let obsolete = storage
        .attempts(&session.id)
        .await
        .unwrap()
        .into_iter()
        .find(|attempt| attempt.id == obsolete_id)
        .unwrap();
    assert_eq!(
        obsolete.status,
        nekos_contracts::persistence::AttemptStatus::Cancelled
    );
}

#[tokio::test]
async fn interrupted_setup_repair_retains_completed_call_usage() {
    use nekos::components::planning::PlanningTask;
    use nekos_contracts::persistence::{AttemptKind, AttemptStatus};
    use nekos_inference::types::{CacheFuture, ModelOutput, StructuredClient, StructuredRequest};

    struct StalledRepair(tokio::sync::Notify);
    impl StructuredClient for StalledRepair {
        fn model_name(&self) -> &'static str {
            "setup"
        }
        fn backend_name(&self) -> &'static str {
            "fixture"
        }
        fn complete(
            &self,
            request: StructuredRequest,
        ) -> CacheFuture<'_, ModelOutput<serde_json::Value>> {
            Box::pin(async move {
                let input: serde_json::Value = serde_json::from_str(&request.input.text())?;
                if input.get("protocol_correction").is_some() {
                    self.0.notify_one();
                    return std::future::pending().await;
                }
                Ok(super::support::output(serde_json::json!({})))
            })
        }
    }
    let fixture = crate::common::RuntimeFixture::new();
    for cancel in [true, false] {
        let (_dir, storage) = database().await;
        let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
            .await
            .unwrap();
        let session = warmup_drama(&fixture, &storage, &session).await;
        let mut config = endpoint_prompts(&fixture);
        crate::typestate::edit_drama(&mut config, |drama| {
            drama.event_designer_mut().setups.timeout_seconds = if cancel { 60 } else { 1 };
        });
        let client = Arc::new(StalledRepair(tokio::sync::Notify::new()));
        let runtime = Arc::new(
            fixture_runtime(
                storage.clone(),
                FakeWriter::successful(0),
                FakeReviewClient::passing(0),
                config,
            )
            .unwrap()
            .with_fixture_recognition(Arc::new(EndpointClient::default()))
            .fixture_client([PlanningTask::Setups], client.clone()),
        );
        let mut selected = runtime.open_foreground(&session.id).unwrap();
        let worker = runtime
            .prewarm_setups(&mut selected, |_| panic!("unexpected setup"))
            .await
            .unwrap()
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), client.0.notified())
            .await
            .unwrap();
        let waiting = tokio::sync::Notify::new();
        let progress = |stage| {
            if matches!(stage, nekos::orchestrator::TurnProgress::SetupAdoption) {
                waiting.notify_one();
            }
        };
        let (send, recv) = tokio::sync::oneshot::channel();
        let turn = runtime.run_turn_in(&mut selected, "", "interrupt-setup", &progress, Some(recv));
        let error = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            let interrupt = async {
                waiting.notified().await;
                if cancel {
                    send.send(()).unwrap();
                } else {
                    std::future::pending::<()>().await;
                }
            };
            tokio::pin!(turn);
            tokio::select! {
                result = &mut turn => result,
                () = interrupt => turn.await,
            }
        })
        .await
        .unwrap()
        .err()
        .expect("interrupted setup must fail the turn");
        if cancel {
            assert!(
                error
                    .downcast_ref::<nekos::orchestrator::TurnCancelled>()
                    .is_some()
            );
        } else {
            assert!(format!("{error:#}").contains("exceeded"), "{error:#}");
        }
        assert_eq!(
            storage.boundary(&session.id).await.unwrap(),
            session.boundary()
        );
        tokio::time::timeout(std::time::Duration::from_secs(5), worker)
            .await
            .unwrap()
            .unwrap();
        let attempt = storage
            .attempts(&session.id)
            .await
            .unwrap()
            .into_iter()
            .find(|a| a.kind == AttemptKind::Prewarm)
            .unwrap();
        if cancel {
            assert_eq!(attempt.status, AttemptStatus::Cancelled);
        } else {
            assert!(
                matches!(attempt.status, AttemptStatus::Failed { ref error } if error.contains("exceeded"))
            );
        }
        let stages = storage.stages(&attempt.id).await.unwrap();
        assert!(
            stages
                .iter()
                .any(|s| s.stage == "drama_setups_invalid" && s.input.is_some())
        );
        assert!(
            stages
                .iter()
                .any(|s| s.stage == "drama_setups_validation_error")
        );
        assert_eq!(stages.iter().map(|s| s.usage.total_tokens).sum::<u64>(), 15);
    }
}

#[tokio::test]
async fn comedy_policy_change_invalidates_no_hit_preparation() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&runtime_fixture, &storage, &session).await;
    let creator = CreativeClient::default();
    let planner = EndpointClient::default();
    let mut config = event_prompts(&runtime_fixture);
    crate::typestate::edit_drama(&mut config, |drama| {
        drama.event_designer_mut().facet_comedy.enabled = true;
        drama.event_designer_mut().facet_comedy.probability = 0.0;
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
    assert!(creator.calls.lock().unwrap().is_empty());
    crate::typestate::edit_drama(&mut config, |drama| {
        drama.event_designer_mut().facet_comedy.probability = 1.0;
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
    assert_eq!(calls.len(), 1); // A no-hit preparation cannot suppress the new hit.
    assert!(calls[0].get("facet_comedy").is_none());
    let before_writer = first_inputs.lock().unwrap()[0].clone();
    let after_writer = inputs.lock().unwrap()[0].clone();
    assert!(!before_writer.contains("direction_openings"));
    assert!(before_writer.contains("realization"));
    assert!(after_writer.contains("direction_openings"));
    let committed = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap();
    assert_eq!(
        committed
            .into_state()
            .drama
            .unwrap()
            .creative
            .opening_trace
            .unwrap()["facet_comedy"]["requested"],
        true
    );
}

#[tokio::test]
async fn reactive_comedy_persists_and_reconciles_across_sqlite_turns() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    use nekos::components::planning::PlanningTask;
    use nekos::components::planning::drama::events::StandaloneComedyKind;

    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&runtime_fixture, &storage, &session).await;
    let mut config = event_prompts(&runtime_fixture);
    crate::typestate::edit_drama(&mut config, |drama| {
        *drama.turn_pressure_mut() = 0.0;
        *drama.minute_cap_mut() = 0.0;
        drama.event_designer_mut().facet_comedy.enabled = false;
        drama.event_designer_mut().reactive_comedy.enabled = true;
        drama.event_designer_mut().reactive_comedy.probability = 1.0;
    });
    let planner = Arc::new(EndpointClient {
        turn_tone: Some("riffable"),
        ..Default::default()
    });
    let creator = Arc::new(CreativeClient::default());
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(2),
        FakeReviewClient::passing(2),
        config.clone(),
    )
    .unwrap()
    .with_fixture_recognition(planner.clone())
    .fixture_client([PlanningTask::TurnTone], planner)
    .with_fixture_creative(creator.clone())
    .fixture_client([PlanningTask::ReactiveComedy], creator.clone());

    // Turn T: triggers TurnTone(Riffable) + single-beat ReactiveComedy, commits SelectedComedyBeat::Reactive.
    runtime
        .run_turn(&session.id, "点一份热冰沙", "reactive-t0")
        .await
        .unwrap();
    let state_t0 = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .into_state()
        .drama
        .unwrap();
    let beat = state_t0
        .creative
        .selected_comedy_beat
        .as_ref()
        .expect("Turn T must commit selected_comedy_beat");
    assert_eq!(beat.kind, StandaloneComedyKind::Reactive);
    assert!(beat.is_closing());
    assert!(state_t0.creative.pending_reactive_review);

    // Turn T+1: loads Turn T from SQLite, reconciles reactive_performed=Some(true), clears beat.
    let mut config_t1 = config.clone();
    crate::typestate::edit_drama(&mut config_t1, |drama| {
        drama.event_designer_mut().reactive_comedy.probability = 0.0;
    });
    let planner_t1 = Arc::new(EndpointClient {
        turn_tone: Some("riffable"),
        ..Default::default()
    });
    let runtime_t1 = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(2),
        FakeReviewClient::passing(2),
        config_t1,
    )
    .unwrap()
    .with_fixture_recognition(planner_t1.clone())
    .fixture_client([PlanningTask::TurnTone], planner_t1)
    .with_fixture_creative(creator.clone())
    .fixture_client([PlanningTask::ReactiveComedy], creator);
    runtime_t1
        .run_turn(&session.id, "", "reactive-t1")
        .await
        .unwrap();
    let state_t1 = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .into_state()
        .drama
        .unwrap();
    assert!(state_t1.creative.selected_comedy_beat.is_none());
    assert!(!state_t1.creative.pending_reactive_review);
}

#[tokio::test]
async fn running_gag_and_comedy_escalation_round_trip_across_sqlite_turns() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    use nekos::components::planning::drama::events::{RunningGagStatus, StandaloneComedyKind};

    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&runtime_fixture, &storage, &session).await;
    let mut config = event_prompts(&runtime_fixture);
    crate::typestate::edit_drama(&mut config, |drama| {
        drama.event_designer_mut().facet_comedy.enabled = true;
        drama.event_designer_mut().facet_comedy.probability = 1.0;
        drama.event_designer_mut().reactive_comedy.enabled = false;
        drama.event_designer_mut().comedy_escalation.enabled = true;
    });
    let planner = Arc::new(EndpointClient::default());
    let runtime = escalation_runtime(
        storage.clone(),
        planner.clone(),
        Some("把小物当成重要线索"),
        2,
        config.clone(),
    );
    // Turn T: proposes a RunningGag via facet_comedy.
    runtime
        .run_turn(&session.id, "看看桌上的小物", "gag-t0")
        .await
        .unwrap();
    let state_t0 = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .into_state()
        .drama
        .unwrap();
    let proposed = state_t0.creative.running_gag.as_ref().unwrap();
    assert_eq!(proposed.status, RunningGagStatus::Proposed);
    assert!(proposed.pending_beat_review);
    let gag_id = proposed.id.clone();

    // Turn T+1: loads Turn T from SQLite, confirms Beat 1 (Active), runs ComedyEscalation (Resolve).
    runtime
        .run_turn(&session.id, "继续看小物", "gag-t1")
        .await
        .unwrap();
    let state_t1 = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .into_state()
        .drama
        .unwrap();
    let active = state_t1.creative.running_gag.as_ref().unwrap();
    assert_eq!(active.id, gag_id);
    assert_eq!(active.status, RunningGagStatus::Active);
    assert_eq!(active.current_beat, 1);
    assert!(active.pending_beat_review && active.pending_resolution);
    let escalation_beat = state_t1.creative.selected_comedy_beat.as_ref().unwrap();
    assert_eq!(
        escalation_beat.kind,
        StandaloneComedyKind::Escalation {
            gag_id: gag_id.clone()
        }
    );
    assert!(escalation_beat.is_closing());

    // Turn T+2: loads Turn T+1 (with Escalation beat) from SQLite, confirms Beat 2, archives Resolved.
    let runtime_t2 = escalation_runtime(storage.clone(), planner, None, 1, config);
    runtime_t2
        .run_turn(&session.id, "把小物收起来", "gag-t2")
        .await
        .unwrap();
    let state_t2 = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .into_state()
        .drama
        .unwrap();
    assert!(state_t2.creative.selected_comedy_beat.is_none());
    assert!(state_t2.creative.running_gag.is_none());
    assert_eq!(state_t2.creative.ended_running_gags.len(), 1);
    assert_eq!(state_t2.creative.ended_running_gags[0].id, gag_id);
    assert_eq!(
        state_t2.creative.ended_running_gags[0].status,
        RunningGagStatus::Resolved
    );
    assert_eq!(state_t2.creative.ended_running_gags[0].current_beat, 2);
}

fn escalation_runtime(
    storage: nekos_storage::Storage,
    planner: Arc<EndpointClient>,
    gag_premise: Option<&'static str>,
    turns: usize,
    config: crate::common::StartupFixture,
) -> nekos::orchestrator::Orchestrator<
    FakeWriter,
    FakeReviewClient,
    crate::common::TestPlanningClient,
> {
    use nekos::components::planning::PlanningTask;
    use nekos::components::planning::designer::EscalationDecision;

    let creator = Arc::new(CreativeClient {
        gag_premise,
        escalation_decision: Some(EscalationDecision::Resolve),
        ..Default::default()
    });
    fixture_runtime(
        storage,
        FakeWriter::successful(turns),
        FakeReviewClient::passing(turns),
        config,
    )
    .unwrap()
    .with_fixture_recognition(planner)
    .with_fixture_creative(creator.clone())
    .fixture_client([PlanningTask::ComedyEscalation], creator)
}

#[tokio::test]
async fn prewarm_setups_invalidates_backend_session_after_empty_result_and_reuses_after_non_empty() {
    use nekos_contracts::Usage;
    use nekos_inference::{
        Backend, BackendFuture, BackendResponse, CacheStrategy, ConversationState,
        InferenceClient, LogicalContext, SessionEvents, SessionPolicy, SessionSyncInput,
        SingleSessionTransport,
        types::{ContextLimitPolicy, Invocation, ModelMetrics, ModelOutput, OptionsChecked},
    };
    use std::collections::VecDeque;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct SetupSessionBackend {
        responses: Mutex<VecDeque<serde_json::Value>>,
        incoming_handles: Mutex<Vec<Option<String>>>,
        closed_handles: Mutex<Vec<String>>,
        next_handle: AtomicUsize,
    }

    impl SingleSessionTransport for SetupSessionBackend {
        fn generate_session<'a>(
            &'a self,
            _request: &'a Invocation<OptionsChecked>,
            _context: &'a LogicalContext,
            handle: Option<&'a str>,
            _sync: SessionSyncInput<'a>,
            events: &'a mut dyn SessionEvents,
        ) -> BackendFuture<'a, BackendResponse> {
            Box::pin(async move {
                self.incoming_handles
                    .lock()
                    .unwrap()
                    .push(handle.map(ToOwned::to_owned));
                let active_handle = if let Some(existing) = handle {
                    existing.to_owned()
                } else {
                    let id = format!(
                        "setup-handle-{}",
                        self.next_handle.fetch_add(1, Ordering::SeqCst) + 1
                    );
                    events.initialized(&id).await?;
                    id
                };
                let value = self
                    .responses
                    .lock()
                    .unwrap()
                    .pop_front()
                    .expect("queued setup response");
                Ok(BackendResponse {
                    physical_input_tokens: Some(1_000),
                    output: ModelOutput {
                        value,
                        usage: Usage {
                            input_tokens: 1_000,
                            cached_input_tokens: if handle.is_some() { 900 } else { 0 },
                            cache_write_input_tokens: 0,
                            output_tokens: 100,
                            visible_output_tokens: 20,
                            reasoning_tokens: 80,
                            total_tokens: 1_100,
                        },
                        metrics: ModelMetrics {
                            session_reused: Some(handle.is_some()),
                            ..ModelMetrics::default()
                        },
                        input: None,
                        context: (),
                    },
                    response: None,
                    handle: Some(active_handle),
                })
            })
        }

        fn prewarm_session<'a>(
            &'a self,
            _request: &'a Invocation<OptionsChecked>,
            _context: &'a LogicalContext,
            _sync: SessionSyncInput<'a>,
            _events: &'a mut dyn SessionEvents,
        ) -> BackendFuture<'a, BackendResponse> {
            Box::pin(async { unreachable!("setups does not prewarm session separately") })
        }
    }

    impl Backend for SetupSessionBackend {
        fn cache_strategy(&self) -> CacheStrategy<'_> {
            CacheStrategy::SingleSessionOnly(self)
        }
        fn name(&self) -> &'static str {
            "antigravity"
        }
        fn model(&self) -> &'static str {
            "gemini-4-hydrogen-low"
        }
        fn identity(&self) -> String {
            "setup-session-fake".into()
        }
        fn policy(&self) -> SessionPolicy {
            SessionPolicy::new(ContextLimitPolicy::new(256_000, 0.85, 0.95).unwrap())
        }
        fn close<'a>(&'a self, handle: &'a str) -> BackendFuture<'a, ()> {
            let owned = handle.to_owned();
            Box::pin(async move {
                self.closed_handles.lock().unwrap().push(owned);
                Ok(())
            })
        }
    }

    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let planner = EndpointClient::default();
    let creator = CreativeClient::default();
    let mut prompts = endpoint_prompts(&runtime_fixture);
    crate::typestate::edit_drama(&mut prompts, |drama| {
        *drama.turn_pressure_mut() = 0.0;
        *drama.minute_cap_mut() = 0.0;
        drama.event_designer_mut().setups.max_active_hooks = 5;
        drama.event_designer_mut().setups.history =
            nekos::components::context::HistoryPolicy::compact(65_000, 8).unwrap();
    });

    let hook_payload = |detail: &str, turn: usize| {
        serde_json::json!({
            "candidates": [{
                "detail": detail,
                "evidence": { "turn": turn },
                "earliest_time": null,
            }]
        })
    };
    let setup_backend = Arc::new(SetupSessionBackend {
        responses: Mutex::new(VecDeque::from([
            hook_payload("桌边留着一枚亮晶晶的贝壳", 1),
            serde_json::json!({ "candidates": [] }),
            hook_payload("茶壶盖上挂着一圈水汽", 3),
        ])),
        incoming_handles: Mutex::new(Vec::new()),
        closed_handles: Mutex::new(Vec::new()),
        next_handle: AtomicUsize::new(0),
    });
    let setup_client = Arc::new(InferenceClient::new(setup_backend.clone(), storage.clone()));

    let runtime = Arc::new(
        fixture_runtime(
            storage.clone(),
            FakeWriter::successful(4),
            FakeReviewClient::passing(4),
            prompts,
        )
        .unwrap()
        .with_fixture_recognition(Arc::new(planner.clone()))
        .with_fixture_creative(Arc::new(creator.clone()))
        .fixture_client(
            [nekos::components::planning::PlanningTask::Setups],
            setup_client,
        ),
    );
    let mut selected = runtime.open_foreground(&session.id).unwrap();

    // Turn 1 commits; prewarm 1 returns a non-empty hook -> Turn 2 commits and keeps conversation Clean.
    runtime
        .run_turn_in(&mut selected, "", "t1", &|_| {}, None)
        .await
        .unwrap();
    let w1 = runtime
        .prewarm_setups(&mut selected, |_| {})
        .await
        .unwrap()
        .expect("setup prewarm 1");
    runtime
        .run_turn_in(&mut selected, "", "t2", &|_| {}, None)
        .await
        .unwrap();
    w1.await.unwrap();

    let convs_after_t2 = storage
        .backend_conversations_for_session(&session.id)
        .await
        .unwrap();
    let setup_conv = convs_after_t2
        .iter()
        .find(|c| c.authority.lane == "drama_setups")
        .expect("drama_setups conversation row");
    assert_eq!(setup_conv.state, ConversationState::Clean);
    assert_eq!(setup_conv.handle.as_deref(), Some("setup-handle-1"));
    assert!(setup_backend.closed_handles.lock().unwrap().is_empty());

    // Prewarm 2 reuses setup-handle-1 and returns empty `candidates: []` -> Turn 3 commit invalidates it.
    let w2 = runtime
        .prewarm_setups(&mut selected, |_| {})
        .await
        .unwrap()
        .expect("setup prewarm 2");
    runtime
        .run_turn_in(&mut selected, "", "t3", &|_| {}, None)
        .await
        .unwrap();
    w2.await.unwrap();

    let convs_after_t3 = storage
        .backend_conversations_for_session(&session.id)
        .await
        .unwrap();
    let setup_conv = convs_after_t3
        .iter()
        .find(|c| c.authority.lane == "drama_setups")
        .expect("drama_setups conversation row after empty");
    assert_eq!(
        setup_conv.state,
        ConversationState::Stale,
        "empty setup result must invalidate the physical conversation"
    );
    assert_eq!(
        setup_backend.closed_handles.lock().unwrap().as_slice(),
        &["setup-handle-1"]
    );

    // Prewarm 3 must cold-rebuild a fresh handle (`setup-handle-2`) instead of reusing the empty-polluted one.
    let w3 = runtime
        .prewarm_setups(&mut selected, |_| {})
        .await
        .unwrap()
        .expect("setup prewarm 3");
    runtime
        .run_turn_in(&mut selected, "", "t4", &|_| {}, None)
        .await
        .unwrap();
    w3.await.unwrap();

    let convs_after_t4 = storage
        .backend_conversations_for_session(&session.id)
        .await
        .unwrap();
    let setup_conv = convs_after_t4
        .iter()
        .find(|c| c.authority.lane == "drama_setups")
        .expect("drama_setups conversation row after recovery");
    assert_eq!(setup_conv.state, ConversationState::Clean);
    assert_eq!(setup_conv.handle.as_deref(), Some("setup-handle-2"));
    assert_eq!(
        setup_backend.incoming_handles.lock().unwrap().as_slice(),
        &[None, Some("setup-handle-1".into()), None]
    );
}
