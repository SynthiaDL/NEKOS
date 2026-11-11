use super::support::{
    CreativeClient, EndpointClient, FakeReviewClient, FakeWriter, database, event_prompts, output,
    warmup_drama,
};
use crate::common::{PlanningFixture, fixture_runtime};
use nekos::components::planning::persistence::planning_state;
use nekos::components::sessions::create_session;
use nekos::inference::Error as InferenceError;
use nekos::inference::types::ModelOutput;
use std::{
    future::Future,
    sync::{Arc, Mutex},
};

#[derive(Clone)]
struct OpeningReviewer {
    planner: EndpointClient,
    calls: Arc<Mutex<Vec<serde_json::Value>>>,
    revise: bool,
    fail: bool,
    invalid_semantics: bool,
}

impl nekos::inference::types::StructuredClient for OpeningReviewer {
    fn model_name(&self) -> &'static str {
        "opening-review-fixture"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn cache_identity(&self) -> Option<String> {
        Some(format!(
            "opening-review-{}-{}-{}",
            self.revise, self.fail, self.invalid_semantics
        ))
    }
    fn complete(
        &self,
        r: nekos::inference::types::StructuredRequest,
    ) -> std::pin::Pin<
        Box<
            dyn Future<Output = nekos::inference::Result<ModelOutput<serde_json::Value>>>
                + Send
                + '_,
        >,
    > {
        Box::pin(async move {
            if r.name != "drama_opening_review" {
                return self.planner.complete(r).await;
            }
            let input: serde_json::Value = serde_json::from_str(&r.input.text())?;
            assert!(input["selected_opening"]["beginning"].is_string());
            assert_eq!(
                r.logical_context
                    .as_ref()
                    .unwrap()
                    .authority
                    .as_ref()
                    .unwrap()
                    .lane,
                "drama_opening_review"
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
struct OpeningReviser {
    creator: CreativeClient,
    revisions: Arc<Mutex<Vec<serde_json::Value>>>,
    invalid_cast: bool,
}

impl nekos::inference::types::StructuredClient for OpeningReviser {
    fn model_name(&self) -> &'static str {
        "opening-revision-fixture"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn cache_identity(&self) -> Option<String> {
        Some(format!("opening-revision-{}", self.invalid_cast))
    }
    fn complete(
        &self,
        r: nekos::inference::types::StructuredRequest,
    ) -> std::pin::Pin<
        Box<
            dyn Future<Output = nekos::inference::Result<ModelOutput<serde_json::Value>>>
                + Send
                + '_,
        >,
    > {
        Box::pin(async move {
            if r.name != "drama_opening_revision" {
                return self.creator.complete(r).await;
            }
            let input: serde_json::Value = serde_json::from_str(&r.input.text())?;
            self.revisions.lock().unwrap().push(input.clone());
            assert_eq!(input["candidate_count"], 1);
            assert_eq!(input["diagnosis"]["requires_revision"], true);
            let mut opening = input["selected_opening"].clone();
            opening["beginning"] = "原事项暂缓，人物保留新请求并等候回应".into();
            if self.invalid_cast {
                opening["actors"] = serde_json::json!(["离屏陌生人"]);
            }
            Ok(output(serde_json::json!({"candidates":[opening]})))
        })
    }
}

#[tokio::test]
async fn opening_review_passes_or_skips_empty_pool_without_revision() {
    for empty in [false, true] {
        let (_dir, storage) = database().await;
        let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
            .await
            .unwrap();
        let session = warmup_drama(&storage, &session).await;
        let reviewer = OpeningReviewer {
            planner: EndpointClient::default(),
            calls: Arc::default(),
            revise: false,
            fail: false,
            invalid_semantics: false,
        };
        let creator = OpeningReviser {
            creator: CreativeClient {
                empty,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut config = event_prompts();
        crate::typestate::edit_drama(&mut config, |drama| {
            drama.event_designer_mut().opening_review_enabled = true;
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
async fn selected_opening_review_and_revision_replay_after_writer_failure() {
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&storage, &session).await;
    let before = planning_state(&storage, &session.boundary()).await.unwrap();
    let reviewer = OpeningReviewer {
        planner: EndpointClient::default(),
        calls: Arc::default(),
        revise: true,
        fail: false,
        invalid_semantics: false,
    };
    let creator = OpeningReviser::default();
    let mut config = event_prompts();
    crate::typestate::edit_drama(&mut config, |drama| {
        drama.event_designer_mut().opening_review_enabled = true;
        drama.event_designer_mut().opening_comedy.enabled = true;
        drama.event_designer_mut().opening_comedy.probability = 1.0;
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
    let comedy = creator.creator.calls.lock().unwrap()[0]["opening_comedy"].clone();
    assert_eq!(comedy["requested"], true);
    assert_eq!(reviewer.calls.lock().unwrap()[0]["opening_comedy"], comedy);
    assert_eq!(
        creator.revisions.lock().unwrap()[0]["opening_comedy"],
        comedy
    );
    let committed = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap();
    assert_eq!(
        committed.drama.unwrap().creative.opening_trace.unwrap()["opening_comedy"],
        comedy
    );
    assert!(inputs.lock().unwrap()[0].contains("原事项暂缓"));
    assert!(!inputs.lock().unwrap()[0].contains("原事项状态悬空"));
    let attempts = storage.attempts(&session.id).await.unwrap();
    let failed = attempts.iter().find(|a| a.request_id == "fail").unwrap();
    let stages = storage.stages(&failed.id).await.unwrap();
    assert!(
        stages
            .iter()
            .any(|s| s.stage == "drama_opening_review" && s.model == "opening-review-fixture")
    );
    assert!(
        stages
            .iter()
            .any(|s| s.stage == "drama_opening_revision" && s.model == "opening-revision-fixture")
    );
    let retry = attempts.iter().find(|a| a.request_id == "retry").unwrap();
    assert!(
        storage
            .stages(&retry.id)
            .await
            .unwrap()
            .iter()
            .any(|s| s.stage == "drama_opening_revision_replay")
    );
}

#[tokio::test]
async fn opening_review_failure_or_invalid_revision_never_commits_or_reaches_writer() {
    for (fail_review, invalid_review_semantics) in [(false, false), (true, false), (false, true)] {
        let (_dir, storage) = database().await;
        let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
            .await
            .unwrap();
        let session = warmup_drama(&storage, &session).await;
        let before = planning_state(&storage, &session.boundary()).await.unwrap();
        let reviewer = OpeningReviewer {
            planner: EndpointClient::default(),
            calls: Arc::default(),
            revise: true,
            fail: fail_review,
            invalid_semantics: invalid_review_semantics,
        };
        let creator = OpeningReviser {
            invalid_cast: true,
            ..Default::default()
        };
        let mut config = event_prompts();
        crate::typestate::edit_drama(&mut config, |drama| {
            drama.event_designer_mut().opening_review_enabled = true;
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
                    .filter(|s| s.stage == "drama_opening_review_invalid")
                    .count(),
                3,
                "protocol-correction events must be persisted before review_opening propagates error"
            );
        } else if !fail_review {
            assert_eq!(
                stages
                    .iter()
                    .filter(|s| s.stage == "drama_opening_revision_invalid")
                    .count(),
                3,
                "protocol-correction events must be persisted before revision error propagates"
            );
        }
    }
}
