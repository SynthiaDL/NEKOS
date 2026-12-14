use super::support::{
    CreativeClient, EndpointClient, FakeReviewClient, FakeWriter, database, draft,
    endpoint_prompts, event_prompts, warmup_drama,
};
use crate::support::{PlanningFixture, fixture_runtime};
use nekos::components::error::Error as ComponentError;
use nekos::components::planning::drama::events::Citation;
use nekos::components::planning::persistence::planning_state;
use nekos::components::sessions::{create_session, fork_before_validating_planning};
use nekos_inference::Error as InferenceError;
use std::sync::Arc;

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
    // This replay fixture needs a quiet next turn; set an explicit cooldown.
    config.edit_drama(|drama| {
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
    assert!(creator.calls.lock().unwrap().is_empty());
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
    assert!(creator.calls.lock().unwrap().is_empty());
    // Two committed turns × 5 Batch-1 tasks (4 recognition + TurnAssessment for facet_comedy); retry replays turn 1 from cache.
    assert_eq!(planner.calls.lock().unwrap().len(), 10);
    let state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap();
    assert!(
        state
            .drama
            .as_ref()
            .unwrap()
            .creative
            .comedy_permission
            .is_none()
    );
    assert!(state.drama.as_ref().unwrap().creative.hooks.is_empty()); // Proposal did not become a fact.
    let writer_input = received_inputs.lock().unwrap()[0].clone();
    assert!(writer_input.contains("realization"));
    assert!(!writer_input.contains("scale_weight"));
    assert!(!writer_input.contains("relation_weight"));
    assert!(!writer_input.contains("persona_facets\":\"mostly_"));
    assert!(writer_input.contains("comedy_permission"));
    assert!(!writer_input.contains("punch"));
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
async fn facet_permission_keeps_installed_direction_and_normal_accounting() {
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let creator = CreativeClient::default();
    let mut config = event_prompts();
    config.edit_drama(|drama| {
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
    assert!(state.creative.comedy_permission.is_some());
    assert!(creator.calls.lock().unwrap().is_empty());
    let trace = state.creative.opening_trace.unwrap();
    assert_eq!(trace["facet_comedy"]["requested"], true);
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
    p.edit_drama(|drama| {
        drama.event_designer_mut().comedy_escalation.enabled = true;
        drama.event_designer_mut().comedy_escalation.timeout_seconds = 1;
    });
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        p,
    )
    .unwrap()
    .with_fixture_recognition(gag_planner(3))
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
    use nekos::components::planning::drama::events::*;
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let planner = EndpointClient::default();
    let creator = CreativeClient::default();
    let mut p = endpoint_prompts();
    p.edit_drama(|drama| {
        *drama.turn_pressure_mut() = 0.0;
    });
    p.edit_drama(|drama| {
        *drama.minute_cap_mut() = 0.0;
    });
    let writer = FakeWriter::new(vec![
        Ok(draft("巧克力：发现贝壳了，我想做挂件。")),
        Ok(draft("巧克力：我把挂件收好了。")),
        Ok(draft("巧克力：大家看看我的挂件！")),
        Ok(draft("香草：看到了，很好看。")),
    ]);
    let received_inputs = writer.writes.clone();
    let runtime = Arc::new(
        fixture_runtime(storage.clone(), writer, FakeReviewClient::passing(4), p)
            .unwrap()
            .with_fixture_recognition(Arc::new(planner.clone()))
            .with_fixture_creative(Arc::new(creator.clone())),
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
    planner.facts.lock().unwrap().candidates = vec![HookCandidate {
        detail: "巧克力收好贝壳挂件".into(),
        evidence: Citation { turn: 1 },
        earliest_time: None,
    }];
    let worker = runtime
        .prewarm_world_recognition(&mut selected)
        .await
        .unwrap()
        .unwrap();
    worker.await.unwrap();
    assert_eq!(
        planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
            .await
            .unwrap(),
        before_prewarm
    );
    runtime
        .run_turn_in(&mut selected, "", "setup", &|_| {}, None)
        .await
        .unwrap();
    planner.facts.lock().unwrap().candidates.clear();
    let attempt = storage
        .attempts(&session.id)
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.kind == nekos_contracts::persistence::AttemptKind::Prewarm)
        .unwrap();
    let stages = storage.stages(&attempt.id).await.unwrap();
    let events = stages.iter().find(|s| s.stage == "drama_events").unwrap();
    let input: serde_json::Value = serde_json::from_str(events.input.as_ref().unwrap()).unwrap();
    assert_eq!(input["drama"]["target_turns"], serde_json::json!([1]));
    assert!(stages.iter().any(|s| s.stage == "foreground_recognition"));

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
    assert_eq!(creator.calls.lock().unwrap().len(), 0);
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
    assert!(creator.calls.lock().unwrap().is_empty());
    assert!(creator.call_names.lock().unwrap().is_empty());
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
        state.creative.opening_trace.as_ref().unwrap()["hook_id"],
        id
    );
    assert!(!received_inputs.lock().unwrap()[2].contains("\"cue\""));
    assert_eq!(state.creative.hooks[0].status, HookStatus::Ready); // No uncommitted success.
    assert!(received_inputs.lock().unwrap()[2].contains("\"payoff\":{\"premise\":"));
    assert!(!received_inputs.lock().unwrap()[2].contains("payoff_opening"));

    planner.facts.lock().unwrap().hooks = vec![HookReview {
        id,
        status: HookStatus::Recovered,
        evidence: vec![cite(3)],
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
    assert!(creator.calls.lock().unwrap().is_empty());
    assert_eq!(
        planner
            .call_names
            .lock()
            .unwrap()
            .iter()
            .filter(|s| *s == "drama_events")
            .count(),
        4
    );
}

#[tokio::test]
async fn merged_events_amends_sleeping_hook_and_checks_it_even_at_capacity() {
    use nekos::components::planning::drama::events::{HookAmendment, HookCandidate};
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let planner = EndpointClient::default();
    let mut cfg = endpoint_prompts();
    cfg.edit_drama(|c| {
        *c.turn_pressure_mut() = 0.0;
        *c.minute_cap_mut() = 0.0;
        c.event_designer_mut().setups.max_scheduled_hooks = 1;
    });
    let rt = Arc::new(
        fixture_runtime(
            storage.clone(),
            FakeWriter::successful(4),
            FakeReviewClient::passing(4),
            cfg,
        )
        .unwrap()
        .with_fixture_recognition(Arc::new(planner.clone())),
    );
    let mut selected = rt.open_foreground(&session.id).unwrap();
    rt.run_turn_in(&mut selected, "", "start", &|_| {}, None)
        .await
        .unwrap();
    let candidate = |turn| HookCandidate {
        detail: "明早一起喝茶".into(),
        evidence: Citation { turn },
        earliest_time: Some("2026-09-04T09:00:00+09:00".into()),
    };
    planner.facts.lock().unwrap().candidates = vec![candidate(1)];
    rt.run_turn_in(&mut selected, "", "cold", &|_| {}, None)
        .await
        .unwrap();
    let first = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .into_state()
        .drama
        .unwrap()
        .creative;
    assert_eq!(
        first.scheduled_hook_count(Some("2026-09-03T12:03:00+09:00")),
        1
    );
    let id = first.hooks[0].id.clone();
    {
        let mut f = planner.facts.lock().unwrap();
        f.candidates = vec![HookCandidate {
            detail: "明早做蛋糕".into(),
            ..candidate(2)
        }];
        f.amendments = vec![HookAmendment {
            id: id.clone(),
            replacement: HookCandidate {
                detail: "改到明早喝咖啡".into(),
                ..candidate(2)
            },
        }];
    }
    let worker = rt
        .prewarm_world_recognition(&mut selected)
        .await
        .unwrap()
        .unwrap();
    assert!(
        rt.prewarm_world_recognition(&mut selected)
            .await
            .unwrap()
            .is_none()
    );
    worker.await.unwrap();
    rt.run_turn_in(&mut selected, "", "amend", &|_| {}, None)
        .await
        .unwrap();
    let state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .into_state()
        .drama
        .unwrap()
        .creative;
    assert_eq!(state.hooks.len(), 1);
    assert_eq!(state.hooks[0].id, id);
    assert_eq!(state.hooks[0].detail, "改到明早喝咖啡");
    assert_eq!(
        state.hooks[0].evidence,
        vec![Citation { turn: 1 }, Citation { turn: 2 }]
    );
    assert!(
        planner
            .calls
            .lock()
            .unwrap()
            .iter()
            .all(|s| !s.contains("motive"))
    );
    {
        let mut facts = planner.facts.lock().unwrap();
        facts.candidates.clear();
        facts.amendments[0].replacement = HookCandidate {
            detail: "有空时喝咖啡".into(),
            evidence: Citation { turn: 3 },
            earliest_time: None,
        };
    }
    rt.run_turn_in(&mut selected, "", "release", &|_| {}, None)
        .await
        .unwrap();
    let trace = planner.calls.lock().unwrap();
    let bg: serde_json::Value = trace
        .iter()
        .rev()
        .map(|s| serde_json::from_str::<serde_json::Value>(s).unwrap())
        .find(|v| v.get("background").is_some())
        .unwrap();
    assert_eq!(bg["motive"]["detail"], "有空时喝咖啡");
    assert!(bg["motive"].get("id").is_none());
}

#[tokio::test]
async fn sampled_motive_and_turn_assessment_start_together() {
    use nekos::components::planning::{PlanningTask, drama::events::HookCandidate};
    use nekos_inference::types::{CacheFuture, ModelOutput, StructuredClient, StructuredRequest};
    use serde_json::{Value, json};
    use tokio::sync::Barrier;

    const INPUT: &str = "[嘉祥心想，今晚不去看星星了。]";
    const MOTIVE: &str = "草莓邀请嘉祥有空一起看星星";
    struct Parallel {
        started: Barrier,
        background: EndpointClient,
    }
    impl StructuredClient for Parallel {
        fn model_name(&self) -> &'static str {
            "parallel-motive"
        }
        fn backend_name(&self) -> &'static str {
            "fixture"
        }
        fn complete(&self, r: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
            Box::pin(async move {
                let input: Value = serde_json::from_str(&r.input.text())?;
                let focused = input["current_input"] == INPUT;
                if r.name == PlanningTask::TurnAssessment.label() {
                    assert!(input.get("motive").is_none());
                    assert_eq!(input["dormant_wishes"], json!([]));
                    if focused {
                        self.started.wait().await;
                    }
                    return Ok(super::support::output(json!({
                        "tone_category": "routine_neutral", "interaction_targets": [],
                        "trigger_kind": "none", "evaluations": []
                    })));
                }
                assert_eq!(r.name, PlanningTask::Background.label());
                if focused {
                    assert_eq!(input["motive"]["detail"], MOTIVE);
                    self.started.wait().await;
                } else {
                    assert!(input.get("motive").is_none());
                }
                self.background.complete(r).await
            })
        }
    }
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let planner = EndpointClient::default();
    let mut cfg = endpoint_prompts();
    cfg.edit_drama(|c| {
        c.event_designer_mut().reactive_comedy.enabled = true;
        *c.turn_pressure_mut() = 0.0;
        *c.minute_cap_mut() = 0.0;
    });
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::new(vec![
            Ok(draft("草莓：大哥哥，晚上有空一起看星星吗？")),
            Ok(draft("草莓：那我先回房间啦。")),
            Ok(draft("[嘉祥在客厅翻了页书。]")),
        ]),
        FakeReviewClient::passing(3),
        cfg,
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()))
    .fixture_client(
        [PlanningTask::Background, PlanningTask::TurnAssessment],
        Arc::new(Parallel {
            started: Barrier::new(2),
            background: planner.clone(),
        }),
    );
    runtime.run_turn(&session.id, "", "start").await.unwrap();
    planner.facts.lock().unwrap().candidates = vec![HookCandidate {
        detail: MOTIVE.into(),
        evidence: Citation { turn: 1 },
        earliest_time: None,
    }];
    runtime
        .run_turn(&session.id, "", "establish")
        .await
        .unwrap();
    planner.facts.lock().unwrap().candidates.clear();
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        runtime.run_turn(&session.id, INPUT, "private"),
    )
    .await
    .expect("background and turn assessment must not wait for one another")
    .unwrap();
    let state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .into_state();
    let drama = state.drama.unwrap();
    assert_eq!(drama.creative.hooks.len(), 1);
    assert_eq!(drama.creative.hooks[0].payoff_miss_count, 0);
    assert_eq!(drama.creative.hooks[0].payoff_backoff_until_turn, None);
}

#[tokio::test]
async fn joint_assessment_repairs_once_without_replaying_the_background() {
    use nekos::components::planning::PlanningTask;
    use serde_json::{Value, json};

    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let mut config = event_prompts();
    config.edit_drama(|drama| {
        let designer = drama.event_designer_mut();
        designer.environment.enabled = true;
        designer.reactive_comedy.enabled = true;
        designer.wish.enabled = true;
        *drama.turn_pressure_mut() = 0.0;
        *drama.minute_cap_mut() = 0.0;
    });
    let planner = Arc::new(EndpointClient {
        invalid_component: Some(PlanningTask::TurnAssessment.label()),
        ..Default::default()
    });
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        config,
    )
    .unwrap()
    .with_fixture_recognition(planner.clone());
    runtime
        .run_turn(&session.id, "一起吃早餐吧", "assessment-repair")
        .await
        .unwrap();
    let attempts = storage.attempts(&session.id).await.unwrap();
    assert_eq!(attempts.len(), 1);
    let stages = storage.stages(&attempts[0].id).await.unwrap();
    let count = |label: &str| stages.iter().filter(|s| s.stage == label).count();
    assert_eq!(count("background_update"), 1);
    assert_eq!(count("drama_turn_assessment_invalid"), 1);
    assert_eq!(count("drama_turn_assessment_validation_error"), 1);
    assert_eq!(count("drama_turn_assessment"), 1);
    let calls = planner.calls.lock().unwrap();
    let names = planner.call_names.lock().unwrap();
    let mut inputs: Vec<Value> = names
        .iter()
        .zip(calls.iter())
        .filter(|(name, _)| name.as_str() == PlanningTask::TurnAssessment.label())
        .map(|(_, raw)| serde_json::from_str(raw).unwrap())
        .collect();
    assert_eq!(inputs.len(), 2);
    assert_eq!(inputs[0]["dormant_wishes"], json!([]));
    assert_eq!(inputs[0]["current_input"], "一起吃早餐吧");
    let correction = inputs[1]
        .as_object_mut()
        .unwrap()
        .remove("protocol_correction")
        .unwrap();
    assert_eq!(
        correction["rejected_output"]["evaluations"][0]["id"],
        "not-offered"
    );
    assert!(
        correction["error"]
            .as_str()
            .unwrap()
            .contains("evaluations")
    );
    assert_eq!(inputs[0], inputs[1]);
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
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let client = Arc::new(StalledRepair(tokio::sync::Notify::new()));
    let runtime = Arc::new(
        fixture_runtime(
            storage.clone(),
            FakeWriter::successful(0),
            FakeReviewClient::passing(0),
            endpoint_prompts(),
        )
        .unwrap()
        .with_fixture_recognition(Arc::new(EndpointClient::default()))
        .fixture_client([PlanningTask::Events], client.clone()),
    );
    let mut selected = runtime.open_foreground(&session.id).unwrap();
    let worker = runtime
        .prewarm_world_recognition(&mut selected)
        .await
        .unwrap()
        .unwrap();
    worker.await.unwrap();
    let (send, recv) = tokio::sync::oneshot::channel();
    let error = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        let turn = runtime.run_turn_in(&mut selected, "", "interrupt-events", &|_| {}, Some(recv));
        let cancel = async {
            client.0.notified().await;
            send.send(()).unwrap();
        };
        tokio::join!(turn, cancel).0
    })
    .await
    .unwrap()
    .err()
    .unwrap();
    assert!(
        error
            .downcast_ref::<nekos::orchestrator::TurnCancelled>()
            .is_some()
    );
    assert_eq!(
        storage.boundary(&session.id).await.unwrap(),
        session.boundary()
    );
    let attempt = storage
        .attempts(&session.id)
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.kind == AttemptKind::Prewarm)
        .unwrap();
    assert_eq!(attempt.status, AttemptStatus::Cancelled);
    let stages = storage.stages(&attempt.id).await.unwrap();
    assert!(
        stages
            .iter()
            .any(|s| s.stage == "drama_events" && s.input.is_some() && s.usage.total_tokens == 15)
    );
}

#[tokio::test]
async fn comedy_policy_change_invalidates_no_hit_preparation() {
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let creator = CreativeClient::default();
    let planner = EndpointClient::default();
    let mut config = event_prompts();
    config.edit_drama(|drama| {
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
    config.edit_drama(|drama| {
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
    assert!(calls.is_empty());
    let before_writer = first_inputs.lock().unwrap()[0].clone();
    let after_writer = inputs.lock().unwrap()[0].clone();
    assert!(!before_writer.contains("comedy_permission"));
    assert!(before_writer.contains("realization"));
    assert!(after_writer.contains("comedy_permission"));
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
    use nekos::components::planning::drama::events::ComedyPermission;

    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let mut config = event_prompts();
    config.edit_drama(|drama| {
        *drama.turn_pressure_mut() = 0.0;
        *drama.minute_cap_mut() = 0.0;
        drama.event_designer_mut().facet_comedy.enabled = false;
        drama.event_designer_mut().reactive_comedy.enabled = true;
        drama.event_designer_mut().reactive_comedy.probability = 1.0;
    });
    let planner = Arc::new(EndpointClient {
        turn_tone: Some("riffable"),
        interaction_targets: vec!["巧克力".into()],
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
    .with_fixture_recognition(planner)
    .with_fixture_creative(creator.clone());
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
    assert!(creator.calls.lock().unwrap().is_empty());
    assert_eq!(
        state_t0.last_trace.as_ref().unwrap()["turn_tone"]["interaction_targets"],
        serde_json::json!(["巧克力"])
    );
    assert_eq!(
        state_t0.creative.comedy_permission,
        Some(ComedyPermission::Reactive {
            interaction_targets: vec!["巧克力".into()]
        })
    );
    assert!(state_t0.creative.selected_comedy_beat.is_none());
    assert!(state_t0.creative.running_gag.is_none());
    let mut config_t1 = config.clone();
    config_t1.edit_drama(|drama| {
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
    .with_fixture_recognition(planner_t1)
    .with_fixture_creative(creator);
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
    assert!(state_t1.creative.comedy_permission.is_none());
}

#[tokio::test]
async fn running_gag_and_comedy_escalation_round_trip_across_sqlite_turns() {
    use nekos::components::planning::drama::events::RunningGagStatus;

    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let mut config = event_prompts();
    config.edit_drama(|drama| {
        drama.event_designer_mut().facet_comedy.enabled = true;
        drama.event_designer_mut().facet_comedy.probability = 1.0;
        drama.event_designer_mut().reactive_comedy.enabled = false;
        drama.event_designer_mut().comedy_escalation.enabled = true;
    });
    let planner = Arc::new(EndpointClient::default());
    let runtime = escalation_runtime(storage.clone(), planner.clone(), 2, config.clone());
    // Only the permission is stored until the committed prose is checked.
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
    assert!(state_t0.creative.running_gag.is_none());
    assert!(state_t0.creative.comedy_permission.is_some());
    planner.facts.lock().unwrap().new_gag = Some(Box::new(new_gag(4)));
    let gag_id = "gag-narrative-turn-4";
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
    assert_eq!(escalation_beat.gag_id, gag_id);
    assert!(escalation_beat.is_closing());

    // Turn T+2: loads Turn T+1 (with Escalation beat) from SQLite, confirms Beat 2, archives Resolved.
    planner.facts.lock().unwrap().new_gag = None;
    let runtime_t2 = escalation_runtime(storage.clone(), planner, 1, config);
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
    turns: usize,
    config: crate::support::TurnFixture,
) -> nekos::orchestrator::Orchestrator<
    FakeWriter,
    FakeReviewClient,
    crate::support::TestPlanningClient,
> {
    use nekos::components::planning::designer::EscalationDecision;

    let creator = Arc::new(CreativeClient {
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
    .with_fixture_creative(creator)
}

fn new_gag(turn: usize) -> nekos::components::planning::drama::events::NewGag {
    nekos::components::planning::drama::events::NewGag {
        premise: "把小物当成重要线索".into(),
        beat_summary: "巧克力指认小物".into(),
        actors: vec!["巧克力".into()],
        evidence: Citation { turn },
    }
}
pub(super) fn gag_planner(turn: usize) -> Arc<EndpointClient> {
    let planner = EndpointClient::default();
    planner.facts.lock().unwrap().new_gag = Some(Box::new(new_gag(turn)));
    Arc::new(planner)
}

#[tokio::test]
async fn natural_first_beat_prewarm_then_escalation_and_disable_release_the_slot() {
    use nekos::components::planning::designer::EscalationDecision;
    use nekos::components::planning::drama::events::{RunningGagOrigin, RunningGagStatus};
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let mut settings = endpoint_prompts();
    settings.edit_drama(|drama| {
        *drama.turn_pressure_mut() = 0.0;
        *drama.minute_cap_mut() = 0.0;
        drama.event_designer_mut().comedy_escalation.enabled = true;
        drama.event_designer_mut().reactive_comedy.enabled = true;
    });
    let writer = FakeWriter::new(vec![
        Ok(draft("巧克力：发现线索啦！有谁来一起查案喵？")),
        Ok(draft("巧克力：线索又多了一条！")),
    ]);
    let inputs = writer.writes.clone();
    let endpoint = Arc::new(EndpointClient::default());
    let creator = Arc::new(CreativeClient {
        escalation_decision: Some(EscalationDecision::Escalate),
        ..Default::default()
    });
    let runtime = Arc::new(
        fixture_runtime(
            storage.clone(),
            writer,
            FakeReviewClient::passing(2),
            settings.clone(),
        )
        .unwrap()
        .with_fixture_recognition(endpoint.clone())
        .with_fixture_creative(creator.clone()),
    );
    let mut selected = runtime.open_foreground(&session.id).unwrap();
    runtime
        .run_turn_in(&mut selected, "看看桌子", "start", &|_| {}, None)
        .await
        .unwrap();
    assert!(!inputs.lock().unwrap()[0].contains("comedy_permission"));
    assert!(creator.calls.lock().unwrap().is_empty());
    endpoint.facts.lock().unwrap().new_gag = Some(Box::new(new_gag(1)));
    let worker = runtime
        .prewarm_world_recognition(&mut selected)
        .await
        .unwrap()
        .unwrap();
    worker.await.unwrap();
    let state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap();
    assert!(state.drama.as_ref().unwrap().creative.running_gag.is_none());
    runtime
        .run_turn_in(&mut selected, "还有什么线索", "continue", &|_| {}, None)
        .await
        .unwrap();
    let state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap();
    let gag = state
        .drama
        .as_ref()
        .unwrap()
        .creative
        .running_gag
        .as_ref()
        .unwrap();
    assert_eq!(gag.origin, RunningGagOrigin::Narrative);
    assert_eq!(gag.current_beat, 1);
    assert!(gag.pending_beat_review);
    assert_eq!(
        creator.call_names.lock().unwrap().as_slice(),
        ["drama_comedy_escalation"]
    );
    assert_eq!(creator.calls.lock().unwrap()[0]["task"]["next_beat"], 2);
    assert_eq!(
        endpoint
            .call_names
            .lock()
            .unwrap()
            .iter()
            .filter(|n| n.as_str() == "drama_turn_assessment")
            .count(),
        1
    );
    drop(selected);
    settings.edit_drama(|drama| drama.event_designer_mut().comedy_escalation.enabled = false);
    let next = Arc::new(EndpointClient::default());
    let resumed = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        settings,
    )
    .unwrap()
    .with_fixture_recognition(next.clone())
    .with_fixture_creative(creator.clone());
    resumed
        .run_turn(&session.id, "换个话题", "disabled")
        .await
        .unwrap();
    let after = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap();
    let creative = &after.drama.as_ref().unwrap().creative;
    assert!(creative.running_gag.is_none());
    assert_eq!(
        creative.ended_running_gags[0].status,
        RunningGagStatus::Dropped
    );
    assert_eq!(creative.ended_running_gags[0].current_beat, 2);
    assert!(
        next.call_names
            .lock()
            .unwrap()
            .iter()
            .any(|n| n == "drama_turn_assessment")
    );
    assert_eq!(creator.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn transition_or_drop_ends_a_discovered_gag_and_prevents_same_turn_rediscovery() {
    use nekos::components::planning::designer::EscalationDecision;
    use nekos::components::planning::drama::events::RunningGagStatus;
    for input in ["跳时", "到此为止"] {
        let (_dir, storage) = database().await;
        let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
            .await
            .unwrap();
        let session = warmup_drama(&storage, &session).await;
        let mut config = endpoint_prompts();
        config.edit_drama(|drama| drama.event_designer_mut().comedy_escalation.enabled = true);
        let creator = Arc::new(CreativeClient {
            escalation_decision: Some(EscalationDecision::Drop),
            ..Default::default()
        });
        let endpoint = gag_planner(3);
        let runtime = fixture_runtime(
            storage.clone(),
            FakeWriter::successful(2),
            FakeReviewClient::passing(2),
            config,
        )
        .unwrap()
        .with_fixture_recognition(endpoint.clone())
        .with_fixture_creative(creator.clone());
        runtime.run_turn(&session.id, input, "end").await.unwrap();
        let before = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
            .await
            .unwrap();
        let creative = &before.drama.as_ref().unwrap().creative;
        assert!(creative.running_gag.is_none() && creative.gag_discovery_blocked);
        assert_eq!(
            creative.ended_running_gags[0].status,
            RunningGagStatus::Dropped
        );
        assert_eq!(
            creator.calls.lock().unwrap().len(),
            usize::from(input != "跳时")
        );
        endpoint.facts.lock().unwrap().new_gag = Some(Box::new(new_gag(4)));
        let error = runtime
            .run_turn(&session.id, "继续", "reopen")
            .await
            .unwrap_err();
        assert!(format!("{error:#}").contains("new_gag"), "{error:#}");
        assert_eq!(
            planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
                .await
                .unwrap(),
            before
        );
    }
}
