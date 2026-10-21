use super::support::{
    CreativeClient, EndpointClient, FakeCorrector, FakeWriter, database, endpoint_prompts, output,
    warmup_drama,
};
use crate::common::{PlanningFixture, fixture_runtime};
use nekos::components::error::Error as ComponentError;
use nekos::components::planning::drama::ExitKind;
use nekos::inference::types::ModelOutput;
use nekos::repository::Repository;
use std::{future::Future, sync::Arc};
use tokio::sync::Barrier;

#[tokio::test]
async fn endpoint_replay_commit_fork_and_incremental_markers() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let initial = Repository::new(&storage)
        .world_state(&session)
        .await
        .unwrap();
    let planner = EndpointClient::default();
    let mut config = endpoint_prompts();
    // This replay fixture needs a quiet next turn; production cooldown is now zero.
    crate::typestate::edit_drama(&mut config, |drama| {
        drama.intervention_mut().cooldown_turns = 2;
    });
    let failure = ComponentError::InvalidModelOutput("writer failed".into());
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::new(vec![Err(failure.into())]),
        FakeCorrector::passing(1),
        config.clone(),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()));
    assert!(
        runtime
            .run_turn(&session.id, "", Some("failed"))
            .await
            .is_err()
    );
    assert_eq!(
        Repository::new(&storage)
            .world_state(&session)
            .await
            .unwrap(),
        initial
    );
    assert_eq!(planner.calls.lock().unwrap().len(), 5);
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(2),
        FakeCorrector::passing(2),
        config,
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()));
    let first = runtime
        .run_turn(&session.id, "", Some("first"))
        .await
        .unwrap();
    assert_eq!(planner.calls.lock().unwrap().len(), 5);
    let state = Repository::new(&storage)
        .world_state(&storage.get_session(&session.id).await.unwrap())
        .await
        .unwrap();
    assert!(!state.drama.as_ref().unwrap().directions.is_empty());
    let second = runtime
        .run_turn(&session.id, "继续", Some("second"))
        .await
        .unwrap();
    let next_state = Repository::new(&storage)
        .world_state(&storage.get_session(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert!(next_state.directions.is_empty());
    assert_eq!(next_state.cast_history.len(), 1);
    assert_eq!(next_state.ended[0].exit, ExitKind::Superseded);
    let markers = storage
        .history_from_head(Some(second.turn_id.clone()), Some(first.turn_id.clone()))
        .await
        .unwrap();
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0].id, second.turn_id);
    assert!(
        storage
            .history_from_head(Some(second.turn_id.clone()), Some(second.turn_id.clone()))
            .await
            .unwrap()
            .is_empty()
    );
    let fork = Repository::new(&storage)
        .fork_before_validating_world(&session.id, &second.turn_id)
        .await
        .unwrap();
    assert_eq!(
        Repository::new(&storage).world_state(&fork).await.unwrap(),
        state
    );
    let markers = storage
        .history_from_head(fork.last_turn_id.clone(), None)
        .await
        .unwrap();
    assert_eq!(markers.len(), 4);
    assert_eq!(markers.last().unwrap().id, first.turn_id);
}

#[tokio::test]
#[allow(clippy::similar_names)]
async fn endpoint_repairs_atomically_and_audits_from_jump_endpoint() {
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let planner = EndpointClient {
        invalid: true,
        ..Default::default()
    };
    let writer = FakeWriter::successful(1);
    let writes = writer.writes.clone();
    let runtime = fixture_runtime(
        storage.clone(),
        writer,
        FakeCorrector::passing(1),
        endpoint_prompts(),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()));
    let turn = runtime.run_turn(&session.id, "跳时", None).await.unwrap();
    assert_eq!(planner.calls.lock().unwrap().len(), 5);
    assert_eq!(
        nekos::components::turns::time::timestamp(&turn.end_time).unwrap(),
        nekos::components::turns::time::timestamp("2026-09-03T14:01:00+09:00").unwrap()
    );
    assert!(writes.lock().unwrap()[0].contains("narrative_start_time"));
    let stages = storage
        .stages(&storage.attempts(&session.id).await.unwrap()[0].id)
        .await
        .unwrap();
    assert!(
        stages
            .iter()
            .any(|s| s.stage == "background_update_invalid")
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn topology_adjustments_replay_after_failure_and_fork_with_world_boundary() {
    let (dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let before = Repository::new(&storage)
        .world_state(&session)
        .await
        .unwrap();
    let planner = EndpointClient {
        repeat_topology: true,
        ..Default::default()
    };
    // Backfill identifies the existing committed comparison turns; no new facts are invented.
    // Warmup saved empty recognitions, so make a branch-compatible initial recognition fixture.
    let mut prepared = before.clone();
    let committed = Repository::new(&storage)
        .load_context(&session.id)
        .await
        .unwrap()
        .transcript;
    let topology = prepared.drama.as_mut().unwrap();
    let through = topology.topology.recognized_through_turn;
    topology.topology.turns = committed
        .iter()
        .filter(|t| usize::try_from(t.turn.turn_sequence).unwrap() <= through)
        .map(|t| nekos::components::planning::drama::topology::Turn {
            turn: usize::try_from(t.turn.turn_sequence).unwrap(),
            scenes: vec![],
            structures: vec![nekos::components::planning::drama::topology::Structure {
                interaction: nekos::components::planning::drama::topology::StructureKind::IndependentEnvironment,
                participants: vec!["巧克力".into()],
                initiators: vec!["巧克力".into()],
                matter: t.narrative.clone(),
            }],
        })
        .collect();
    // Exercise real storage/prepare/replay, using the actual snapshot table at this boundary.
    let db = tokio_rusqlite::rusqlite::Connection::open(dir.path().join("world.sqlite3")).unwrap();
    db.execute(
        "UPDATE commit_documents SET payload_json=?1 WHERE turn_id=?2 AND kind='nekos.world'",
        tokio_rusqlite::rusqlite::params![
            serde_json::to_string(&prepared).unwrap(),
            session.last_turn_id
        ],
    )
    .unwrap();
    let config = endpoint_prompts();
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::new(vec![Err(ComponentError::InvalidModelOutput(
            "writer failed".into(),
        )
        .into())]),
        FakeCorrector::passing(1),
        config.clone(),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()));
    assert!(
        runtime
            .run_turn(&session.id, "", Some("topology-fail"))
            .await
            .is_err()
    );
    assert_eq!(
        Repository::new(&storage)
            .world_state(&session)
            .await
            .unwrap(),
        prepared
    );
    let writer = FakeWriter::successful(2);
    let received_inputs = writer.writes.clone();
    let runtime = fixture_runtime(storage.clone(), writer, FakeCorrector::passing(2), config)
        .unwrap()
        .with_fixture_recognition(Arc::new(planner.clone()));
    let first = runtime
        .run_turn(&session.id, "", Some("topology-retry"))
        .await
        .unwrap();
    assert_eq!(planner.calls.lock().unwrap().len(), 5);
    assert!(received_inputs.lock().unwrap()[0].contains("topology_adjustments"));
    let boundary = Repository::new(&storage)
        .world_state(&storage.get_session(&session.id).await.unwrap())
        .await
        .unwrap();
    assert_eq!(
        boundary.background.foreground,
        prepared.background.foreground
    );
    assert_eq!(
        boundary.drama.as_ref().unwrap().topology.adjustments.len(),
        1
    );
    let second = runtime
        .run_turn(&session.id, "", Some("topology-next"))
        .await
        .unwrap();
    let fork = Repository::new(&storage)
        .fork_before_validating_world(&session.id, &second.turn_id)
        .await
        .unwrap();
    assert_eq!(
        Repository::new(&storage).world_state(&fork).await.unwrap(),
        boundary
    );
    assert_eq!(fork.last_turn_id.as_deref(), Some(first.turn_id.as_str()));
}

#[derive(Clone)]
struct CouplingClient {
    strong: Arc<std::sync::atomic::AtomicBool>,
    barrier: Arc<Barrier>,
    creative: CreativeClient,
}

impl nekos::inference::types::StructuredClient for CouplingClient {
    fn model_name(&self) -> &'static str {
        "gemini-coupling-fixture"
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
        Box::pin(async move {
            if request.name == "activity_coupling" {
                self.barrier.wait().await;
                let input: serde_json::Value = serde_json::from_str(&request.input.text())?;
                assert!(input.get("current_input").is_some());
                assert!(input.get("drama").is_none());
                assert!(input["committed_turns"].as_array().unwrap().len() <= 8);
                return Ok(output(serde_json::json!({
                    "current_step":"协调共同操作", "strong_coupling":self.strong.load(std::sync::atomic::Ordering::SeqCst)
                })));
            }
            self.creative.complete(request).await
        })
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // One end-to-end strong/weak coupling transition.
async fn coupling_runs_parallel_before_casting_skips_designer_and_releases_next_turn() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    // Background, four recognition tasks (metrics ready), and the Gemini gate start together.
    let barrier = Arc::new(Barrier::new(6));
    let planner = EndpointClient {
        ready: Some(barrier.clone()),
        ..Default::default()
    };
    planner.facts.lock().unwrap().events =
        vec![nekos::components::planning::drama::events::ActualEvent {
            id: "closed-shell".into(),
            source_direction: None,
            actors: vec!["巧克力".into()],
            cause: "发现贝壳".into(),
            matter: "收好贝壳".into(),
            changes: vec!["挂件收好了".into()],
            unresolved: vec![],
            player_dependency: None,
            status: nekos::components::planning::drama::events::EventStatus::Completed,
            evidence: vec![nekos::components::planning::drama::events::Citation { turn: 3 }],
        }];
    let strong = Arc::new(AtomicBool::new(true));
    let creator = CreativeClient::default();
    let client = CouplingClient {
        strong: strong.clone(),
        barrier,
        creative: creator.clone(),
    };
    let mut config = endpoint_prompts();
    let production = crate::common::load_config(std::path::Path::new("runtime.toml"))
        .unwrap()
        .drama_designer
        .unwrap()
        .into_unchecked();
    crate::typestate::edit_drama(&mut config, |drama| {
        *drama.facets_mut() = production.facets().clone();
    });
    crate::typestate::edit_drama(&mut config, |drama| {
        drama.intervention_mut().activity_coupling =
            production.intervention().activity_coupling.clone();
    });
    let allowed = config
        .drama_designer
        .as_ref()
        .unwrap()
        .intervention()
        .activity_coupling
        .verbal_facets
        .clone();
    let writer = FakeWriter::successful(2);
    let inputs = writer.writes.clone();
    let runtime = fixture_runtime(storage.clone(), writer, FakeCorrector::passing(2), config)
        .unwrap()
        .with_fixture_recognition(Arc::new(planner.clone()))
        .with_fixture_creative(Arc::new(client));
    let _first = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        runtime.run_turn(&session.id, "共同操作", Some("strong")),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(creator.calls.lock().unwrap().is_empty()); // Includes deferred setups, not only opening.
    let current = storage.get_session(&session.id).await.unwrap();
    let state = Repository::new(&storage)
        .world_state(&current)
        .await
        .unwrap()
        .drama
        .unwrap();
    assert!(state.strongly_coupled());
    assert!(state.pending_allocation.is_none());
    assert!(!state.cast_history.is_empty());
    for direction in &state.directions {
        for selection in &direction.core.selections {
            assert!(allowed.contains(&selection.facet.id));
            assert_eq!(
                selection.realization.scale,
                nekos::components::planning::drama::realization::Scale::SingleBeat
            );
        }
        assert!(direction.opening.is_none());
    }
    assert_eq!(state.creative.closed_unattempted().len(), 1);
    assert!(inputs.lock().unwrap()[0].contains("\"strong_coupling\":true"));
    let attempt = storage
        .attempts(&session.id)
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.request_id == "strong")
        .unwrap();
    let stages = storage.stages(&attempt.id).await.unwrap();
    assert!(
        stages
            .iter()
            .any(|s| s.stage == "activity_coupling" && s.model == "gemini-coupling-fixture")
    );
    assert!(!stages.iter().any(|s| matches!(
        s.stage.as_str(),
        "drama_opening" | "drama_setups" | "drama_payoff"
    )));
    strong.store(false, Ordering::SeqCst);
    // Facts were already recognized on the first beat.
    *planner.facts.lock().unwrap() =
        nekos::components::planning::drama::events::FactReview::default();
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        runtime.run_turn(&session.id, "共同操作结束", Some("weak")),
    )
    .await
    .unwrap()
    .unwrap();
    let current = storage.get_session(&session.id).await.unwrap();
    assert!(
        !Repository::new(&storage)
            .world_state(&current)
            .await
            .unwrap()
            .drama
            .unwrap()
            .strongly_coupled()
    );
    assert!(
        creator
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|c| c["phase"] == "setups")
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn characterization_checks_only_drawn_candidates_and_replays_after_writer_failure() {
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
    let characters = config.planner.as_ref().unwrap().characters.clone();
    let total = crate::typestate::edit_drama(&mut config, |drama| {
        drama.characterizations_mut().enabled = true;
        // Require a named counterpart so every drawn selection has one candidate.
        // Optional solo realizations are covered in tests/characterization.rs.
        drama.characterizations_mut().candidates.clear();
        let mut candidates = Vec::new();
        for facet in drama.facets_mut() {
            for profile in &mut facet.profiles {
                profile.required = true;
            }
            for actor in &facet.characters {
                for partner in characters
                    .iter()
                    .chain(std::iter::once(&session.player_character))
                {
                    if partner == actor {
                        continue;
                    }
                    candidates.push(nekos::components::planning::characterization::Candidate {
                        id: format!("{actor}:{}:{partner}", facet.id),
                        actor: actor.clone(),
                        facet_id: facet.id.clone(),
                        counterpart: partner.clone(),
                        characterization: "自然表达当前侧面".into(),
                        prerequisite: "当事人在场".into(),
                        weight: 1,
                    });
                }
            }
        }
        drama.characterizations_mut().candidates = candidates;
        drama.characterizations().candidates.len()
    });
    let planner = EndpointClient::default();
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::new(vec![Err(ComponentError::InvalidModelOutput(
            "writer failed".into(),
        )
        .into())]),
        FakeCorrector::passing(1),
        config.clone(),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()));
    assert!(
        runtime
            .run_turn(&session.id, "", Some("characterization-fail"))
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
    let calls: Vec<serde_json::Value> = planner
        .calls
        .lock()
        .unwrap()
        .iter()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    let checks: Vec<_> = calls
        .iter()
        .filter(|c| c["phase"] == "drama_characterizations")
        .collect();
    assert_eq!(checks.len(), 1);
    let candidates = checks[0]["drama"]["characterization_candidates"]
        .as_array()
        .unwrap();
    assert!(!candidates.is_empty() && candidates.len() < total);
    assert!(checks[0].get("current_input").is_none());
    let calls_before = calls.len();
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        config,
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(planner.clone()));
    runtime
        .run_turn(&session.id, "", Some("characterization-retry"))
        .await
        .unwrap();
    assert_eq!(planner.calls.lock().unwrap().len(), calls_before);
    let state = Repository::new(&storage)
        .world_state(&storage.get_session(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    let assigned = state.last_trace.as_ref().unwrap()["characterizations"]
        .as_array()
        .unwrap();
    assert_eq!(assigned.len(), candidates.len());
    for choice in assigned {
        let candidate = candidates
            .iter()
            .find(|c| c["id"] == choice["chosen"])
            .unwrap();
        assert_eq!(candidate["actor"], choice["actor"]);
        assert_eq!(candidate["facet_id"], choice["facet_id"]);
        assert_eq!(candidate["counterpart"], choice["counterpart"]);
        assert!(
            state
                .directions
                .iter()
                .flat_map(|d| &d.core.selections)
                .any(|s| s
                    .characterization
                    .as_ref()
                    .is_some_and(|c| c.id == choice["chosen"].as_str().unwrap()))
        );
    }
}
