use super::support::{
    CreativeClient, EndpointClient, FakeReviewClient, FakeWriter, database, event_prompts, output,
    warmup_drama,
};
use crate::common::{PlanningFixture, fixture_runtime};
use nekos::components::planning::persistence::planning_state;
use nekos::components::sessions::{create_session, fork_before_validating_planning};
use nekos_inference::Error as InferenceError;
use nekos_inference::types::ModelOutput;
use std::{
    future::Future,
    sync::{Arc, Mutex},
};

#[derive(Clone)]
struct ComedyReviewer {
    planner: EndpointClient,
    calls: Arc<Mutex<Vec<serde_json::Value>>>,
    revise: bool,
    fail: bool,
    invalid_semantics: bool,
}

impl nekos_inference::types::StructuredClient for ComedyReviewer {
    fn model_name(&self) -> &'static str {
        "comedy-review-fixture"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn cache_identity(&self) -> Option<String> {
        Some(format!(
            "comedy-review-{}-{}-{}",
            self.revise, self.fail, self.invalid_semantics
        ))
    }
    fn complete(
        &self,
        r: nekos_inference::types::StructuredRequest,
    ) -> std::pin::Pin<
        Box<
            dyn Future<Output = nekos_inference::Result<ModelOutput<serde_json::Value>>>
                + Send
                + '_,
        >,
    > {
        Box::pin(async move {
            if r.name != "drama_comedy_review" {
                return self.planner.complete(r).await;
            }
            let input: serde_json::Value = serde_json::from_str(&r.input.text())?;
            assert!(input["selected_opening"]["buildup"].is_string());
            assert_eq!(
                r.logical_context
                    .as_ref()
                    .unwrap()
                    .authority
                    .as_ref()
                    .unwrap()
                    .lane,
                "drama_comedy_review"
            );
            self.calls.lock().unwrap().push(input.clone());
            if self.fail {
                return Err(InferenceError::InvalidModelOutput(
                    "review transport failed".into(),
                ));
            }
            if self.invalid_semantics {
                return Ok(output(
                    serde_json::json!({"requires_revision": true, "issues": []}),
                ));
            }
            Ok(output(
                serde_json::json!({"requires_revision":self.revise,"issues":if self.revise {
                vec![serde_json::json!({"actor":input["selected_opening"]["actors"][0],"issue":"原事项状态悬空","required_change":"澄清原事项暂缓或继续，不另起事件"})]
            } else {vec![]} }),
            ))
        })
    }
}

#[derive(Clone, Default)]
struct ComedyReviser {
    creator: CreativeClient,
    revisions: Arc<Mutex<Vec<serde_json::Value>>>,
    invalid_cast: bool,
}

impl nekos_inference::types::StructuredClient for ComedyReviser {
    fn model_name(&self) -> &'static str {
        "comedy-revision-fixture"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn cache_identity(&self) -> Option<String> {
        Some(format!("comedy-revision-{}", self.invalid_cast))
    }
    fn complete(
        &self,
        r: nekos_inference::types::StructuredRequest,
    ) -> std::pin::Pin<
        Box<
            dyn Future<Output = nekos_inference::Result<ModelOutput<serde_json::Value>>>
                + Send
                + '_,
        >,
    > {
        Box::pin(async move {
            if r.name != "drama_comedy_revision" {
                return self.creator.complete(r).await;
            }
            let input: serde_json::Value = serde_json::from_str(&r.input.text())?;
            self.revisions.lock().unwrap().push(input.clone());
            assert!(input.get("candidate_count").is_none());
            assert!(input.get("player_character").is_none());
            assert!(r.instructions.contains("## 候选数量上限（candidate_count）\n1"));
            assert_eq!(input["diagnosis"]["requires_revision"], true);
            let mut opening = input["selected_opening"].clone();
            opening["buildup"] = "原事项暂缓，人物保留新请求并等候回应".into();
            if self.invalid_cast {
                opening["actors"] = serde_json::json!(["离屏陌生人"]);
            }
            Ok(output(serde_json::json!({"candidates":[opening]})))
        })
    }
}

fn enable_comedy_review(
    drama: &mut nekos::components::planning::drama::DramaConfig,
) {
    let ed = drama.event_designer_mut();
    ed.comedy_review_enabled = true;
    ed.comedy_review.instructions =
        include_str!("../../prompts/planning/comedy-review.md").into();
    ed.comedy_revision.instructions =
        include_str!("../../prompts/planning/comedy-revision.md").into();
}

#[tokio::test]
async fn comedy_review_passes_or_skips_empty_pool_without_revision() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    for empty in [false, true] {
        let (_dir, storage) = database().await;
        let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
            .await
            .unwrap();
        let session = warmup_drama(&runtime_fixture, &storage, &session).await;
        let reviewer = ComedyReviewer {
            planner: EndpointClient::default(),
            calls: Arc::default(),
            revise: false,
            fail: false,
            invalid_semantics: false,
        };
        let creator = ComedyReviser {
            creator: CreativeClient {
                empty,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut config = event_prompts(&runtime_fixture);
        crate::typestate::edit_drama(&mut config, |drama| {
            enable_comedy_review(drama);
            for f in drama.facets_mut() {
                f.comedy_eligible = true;
            }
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
        .with_fixture_recognition(Arc::new(EndpointClient::default()))
        .with_fixture_assessment(Arc::new(reviewer.clone()))
        .with_fixture_creative(Arc::new(creator.clone()));
        runtime.run_turn(&session.id, "", "pass").await.unwrap();
        assert_eq!(reviewer.calls.lock().unwrap().len(), usize::from(!empty));
        assert!(creator.revisions.lock().unwrap().is_empty());
        if !empty {
            assert!(inputs.lock().unwrap()[0].contains("开端"));
        }
    }
}

#[tokio::test]
async fn mixed_scales_share_one_generation_and_review_or_skip_together() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    use nekos::components::planning::drama::realization::{Profile, Relation, Scale, Target};
    use nekos::components::planning::drama::{CastSizeWeights, Impact};
    for probability in [0.0, 1.0] {
        let (_dir, storage) = database().await;
        let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
            .await
            .unwrap();
        let session = warmup_drama(&runtime_fixture, &storage, &session).await;
        let reviewer = ComedyReviewer {
            planner: EndpointClient::default(),
            calls: Arc::default(),
            revise: false,
            fail: false,
            invalid_semantics: false,
        };
        let creator = CreativeClient::default();
        let mut config = event_prompts(&runtime_fixture);
        crate::typestate::edit_drama(&mut config, |drama| {
            enable_comedy_review(drama);
            drama.event_designer_mut().facet_comedy.probability = probability;
            *drama.cast_size_weights_mut() = CastSizeWeights {
                single: 0,
                pair: 1,
                trio: 0,
            };
            drama.characterizations_mut().candidates.clear();
            let template = drama.facets()[0].clone();
            *drama.facets_mut() = [("巧克力", Scale::SingleBeat), ("香草", Scale::MultiBeat)]
                .into_iter()
                .map(|(actor, scale)| {
                    let mut facet = template.clone();
                    facet.id = format!("test-{actor}");
                    facet.characters = vec![actor.into()];
                    facet.impact = Impact::SingleOrMultiBeat;
                    facet.profiles = vec![Profile {
                        scale,
                        scale_weight: 1,
                        relation_weight: 1,
                        required: true,
                        relation: Relation::Interaction,
                        target: Target::Player,
                    }];
                    facet
                })
                .collect();
        });
        let writer = FakeWriter::successful(1);
        let inputs = writer.writes.clone();
        let runtime = fixture_runtime(
            storage.clone(),
            writer,
            FakeReviewClient::passing(1),
            config.clone(),
        )
        .unwrap()
        .with_fixture_recognition(Arc::new(EndpointClient::default()))
        .with_fixture_assessment(Arc::new(reviewer.clone()))
        .with_fixture_creative(Arc::new(creator.clone()));
        let committed = runtime
            .run_turn(&session.id, "", "mixed-scales")
            .await
            .unwrap();
        let state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
            .await
            .unwrap()
            .into_state()
            .drama
            .unwrap();
        assert_eq!(state.directions.len(), 1);
        assert_eq!(state.directions[0].core.selections.len(), 2);
        assert!(inputs.lock().unwrap()[0].contains("single_beat"));
        assert!(inputs.lock().unwrap()[0].contains("multi_beat"));
        let calls = creator.calls.lock().unwrap().clone();
        let reviews = reviewer.calls.lock().unwrap().clone();
        if probability == 0.0 {
            assert!(calls.is_empty());
            assert!(reviews.is_empty());
            assert!(state.directions[0].opening.is_none());
        } else {
            assert_eq!(calls.len(), 1);
            assert_eq!(reviews.len(), 1);
            assert_eq!(calls[0]["task"]["selections"].as_array().unwrap().len(), 2);
            assert_eq!(calls[0]["task"], reviews[0]["task"]);
            assert!(calls[0].get("facet_comedy").is_none());
            assert!(reviews[0].get("facet_comedy").is_none());
            let opening = state.directions[0].opening.as_ref().unwrap();
            assert_eq!(opening.selection_actors.len(), 2);
            assert!(opening.actors.iter().any(|a| a == "嘉祥"));
            // Same parent and configured seed, but a threshold between the two fixed rolls:
            // exactly one facet gets a hook; both directions must still reach Writer.
            let rolls = state
                .creative
                .opening_trace
                .as_ref()
                .unwrap()["facet_comedy"]["facets"]
                .as_array()
                .unwrap();
            let threshold = rolls[0]["roll"]
                .as_f64()
                .unwrap()
                .midpoint(rolls[1]["roll"].as_f64().unwrap());
            crate::typestate::edit_drama(&mut config, |drama| {
                drama.event_designer_mut().facet_comedy.probability = threshold;
            });
            let fork = fork_before_validating_planning(&storage, &session.id, &committed.turn_id)
                .await
                .unwrap();
            let partial_creator = CreativeClient::default();
            let partial = fixture_runtime(
                storage.clone(),
                FakeWriter::successful(1),
                FakeReviewClient::passing(1),
                config,
            )
            .unwrap()
            .with_fixture_recognition(Arc::new(EndpointClient::default()))
            .with_fixture_assessment(Arc::new(reviewer.clone()))
            .with_fixture_creative(Arc::new(partial_creator.clone()));
            partial.run_turn(&fork.id, "", "partial-hit").await.unwrap();
            let partial_state =
                planning_state(&storage, &storage.boundary(&fork.id).await.unwrap())
                    .await
                    .unwrap()
                    .into_state()
                    .drama
                    .unwrap();
            assert_eq!(partial_state.directions[0].core.selections.len(), 2);
            let partial_calls = partial_creator.calls.lock().unwrap();
            assert_eq!(partial_calls.len(), 1);
            assert_eq!(
                partial_calls[0]["task"]["selections"]
                    .as_array()
                    .unwrap()
                    .len(),
                1
            );
            let drama_contracts: nekos::components::planning::drama::brief::DramaWriterContracts =
                serde_json::from_str(include_str!(
                    "../../prompts/planning/drama-writer-contracts.json"
                ))
                .unwrap();
            let brief =
                serde_json::to_value(partial_state.writer_projection(4, &drama_contracts)).unwrap();
            let actors = brief["directions_by_actor"].as_array().unwrap();
            assert_eq!(actors.len(), 2);
            assert!(actors.iter().all(|a| a.get("opening").is_none()));
            assert_eq!(brief["direction_openings"].as_array().unwrap().len(), 1);
        }
    }
}

#[tokio::test]
async fn selected_comedy_review_and_revision_replay_after_writer_failure() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&runtime_fixture, &storage, &session).await;
    let before = planning_state(&storage, &session.boundary()).await.unwrap();
    let reviewer = ComedyReviewer {
        planner: EndpointClient::default(),
        calls: Arc::default(),
        revise: true,
        fail: false,
        invalid_semantics: false,
    };
    let creator = ComedyReviser::default();
    let mut config = event_prompts(&runtime_fixture);
    crate::typestate::edit_drama(&mut config, |drama| {
        enable_comedy_review(drama);
        drama.event_designer_mut().facet_comedy.enabled = true;
        drama.event_designer_mut().facet_comedy.probability = 1.0;
        for f in drama.facets_mut() {
            f.comedy_eligible = true;
        }
    });
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::new(vec![Err(InferenceError::InvalidModelOutput(
            "writer failed".into(),
        )
        .into())]),
        FakeReviewClient::passing(1),
        config.clone(),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(EndpointClient::default()))
    .with_fixture_assessment(Arc::new(reviewer.clone()))
    .with_fixture_creative(Arc::new(creator.clone()));
    assert!(runtime.run_turn(&session.id, "", "fail").await.is_err());
    assert_eq!(
        planning_state(&storage, &session.boundary()).await.unwrap(),
        before
    );
    let writer = FakeWriter::successful(1);
    let inputs = writer.writes.clone();
    let runtime = fixture_runtime(
        storage.clone(),
        writer,
        FakeReviewClient::passing(1),
        config,
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(EndpointClient::default()))
    .with_fixture_assessment(Arc::new(reviewer.clone()))
    .with_fixture_creative(Arc::new(creator.clone()));
    runtime.run_turn(&session.id, "", "retry").await.unwrap();
    assert_eq!(creator.creator.calls.lock().unwrap().len(), 1);
    assert_eq!(reviewer.calls.lock().unwrap().len(), 1);
    assert_eq!(creator.revisions.lock().unwrap().len(), 1);
    assert_eq!(
        reviewer.calls.lock().unwrap()[0]["selected_opening"],
        creator.revisions.lock().unwrap()[0]["selected_opening"]
    );
    assert!(creator.creator.calls.lock().unwrap()[0].get("facet_comedy").is_none());
    assert!(reviewer.calls.lock().unwrap()[0].get("facet_comedy").is_none());
    assert!(creator.revisions.lock().unwrap()[0].get("facet_comedy").is_none());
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
    assert!(inputs.lock().unwrap()[0].contains("原事项暂缓"));
    assert!(!inputs.lock().unwrap()[0].contains("原事项状态悬空"));
    let attempts = storage.attempts(&session.id).await.unwrap();
    let failed = attempts.iter().find(|a| a.request_id == "fail").unwrap();
    let stages = storage.stages(&failed.id).await.unwrap();
    assert!(
        stages
            .iter()
            .any(|s| s.stage == "drama_comedy_review" && s.model == "comedy-review-fixture")
    );
    assert!(
        stages
            .iter()
            .any(|s| s.stage == "drama_comedy_revision" && s.model == "comedy-revision-fixture")
    );
    let retry = attempts.iter().find(|a| a.request_id == "retry").unwrap();
    assert!(
        storage
            .stages(&retry.id)
            .await
            .unwrap()
            .iter()
            .any(|s| s.stage == "drama_comedy_revision_replay")
    );
}

#[tokio::test]
async fn comedy_review_failure_or_invalid_revision_never_commits_or_reaches_writer() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    for (fail_review, invalid_review_semantics) in [(false, false), (true, false), (false, true)] {
        let (_dir, storage) = database().await;
        let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
            .await
            .unwrap();
        let session = warmup_drama(&runtime_fixture, &storage, &session).await;
        let before = planning_state(&storage, &session.boundary()).await.unwrap();
        let reviewer = ComedyReviewer {
            planner: EndpointClient::default(),
            calls: Arc::default(),
            revise: true,
            fail: fail_review,
            invalid_semantics: invalid_review_semantics,
        };
        let creator = ComedyReviser {
            invalid_cast: true,
            ..Default::default()
        };
        let mut config = event_prompts(&runtime_fixture);
        crate::typestate::edit_drama(&mut config, |drama| {
            enable_comedy_review(drama);
            for f in drama.facets_mut() {
                f.comedy_eligible = true;
            }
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
        .with_fixture_recognition(Arc::new(EndpointClient::default()))
        .with_fixture_assessment(Arc::new(reviewer.clone()))
        .with_fixture_creative(Arc::new(creator.clone()));
        assert!(
            runtime
                .run_turn(&session.id, "", "fail-review")
                .await
                .is_err()
        );
        assert_eq!(
            planning_state(&storage, &session.boundary()).await.unwrap(),
            before
        );
        assert!(inputs.lock().unwrap().is_empty());
        assert_eq!(
            reviewer.calls.lock().unwrap().len(),
            if invalid_review_semantics { 3 } else { 1 }
        );
        assert_eq!(
            creator.revisions.lock().unwrap().len(),
            if fail_review || invalid_review_semantics {
                0
            } else {
                3
            }
        );
        let failed = storage
            .attempts(&session.id)
            .await
            .unwrap()
            .into_iter()
            .find(|a| a.request_id == "fail-review")
            .unwrap();
        let stages = storage.stages(&failed.id).await.unwrap();
        if invalid_review_semantics {
            assert_eq!(
                stages
                    .iter()
                    .filter(|s| s.stage == "drama_comedy_review_invalid")
                    .count(),
                3,
                "protocol-correction events must be persisted before review_comedy propagates error"
            );
        } else if !fail_review {
            assert_eq!(
                stages
                    .iter()
                    .filter(|s| s.stage == "drama_comedy_revision_invalid")
                    .count(),
                3,
                "protocol-correction events must be persisted before revision error propagates"
            );
        }
    }
}
