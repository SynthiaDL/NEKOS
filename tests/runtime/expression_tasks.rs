use super::support::{
    FakeReviewClient, FakeWriter, database, draft, isolated_turn_prompts, output,
};
use crate::common::TestPlanningClient;
use nekos::{
    components::{
        context::HistorySelection, expression_tasks::config::*, review::types::VerificationResult,
        sessions::create_session,
    },
    orchestrator::{Clients, Orchestrator},
};
use nekos_inference::types::{CacheFuture, ModelOutput, StructuredClient, StructuredRequest};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
#[derive(Clone, Default)]
struct Classifier {
    failure: Option<&'static str>,
    calls: Arc<Mutex<Vec<Value>>>,
}
impl StructuredClient for Classifier {
    fn model_name(&self) -> &'static str {
        "classifier"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn cache_identity(&self) -> Option<String> {
        Some("classifier-v1".into())
    }
    fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
        Box::pin(async move {
            let input: Value = serde_json::from_str(&request.input.text())?;
            self.calls.lock().unwrap().push(input.clone());
            if let Some(message) = self.failure {
                return Err(nekos_inference::Error::RequestTimeout(message.into()));
            }
            let rules:Vec<_>=input["classify"].as_object().unwrap().iter().map(|(id,actors)| {
                let results:Vec<_>=actors.as_array().unwrap().iter().map(|actor| {
                    let text=input["data"]["speech"][actor.as_str().unwrap()].as_str().unwrap();
                    json!({"actor":actor,"turn":"current","present":text.contains("调度"),"evidence":if text.contains("调度") {"调度"} else {""}})
                }).collect();
                json!({"rule_id":id,"results":results})
            }).collect();
            Ok(output(json!({"rules":rules})))
        })
    }
}
fn task(id: &str) -> TaskConfig {
    TaskConfig {
        id: id.into(),
        enabled: true,
        writer_model: "fake-writer".into(),
        instructions: "classification".into(),
        context: ContextConfig {
            scene: false,
            recent_turns: 1,
            include_target_narrative: true,
            world: WorldMode::None,
        },
        ruleset: RuleSet {
            version: 2,
            speakers: vec!["红豆".into()],
            aliases: BTreeMap::new(),
            rules: vec![Rule {
                id: "new-configured-rule".into(),
                enabled: true,
                actors: vec!["红豆".into()],
                definition: "fixture".into(),
                repair: "保留互动，改掉调度说法".into(),
                decision: DecisionConfig::Always,
            }],
        },
    }
}
fn runtime(
    runtime_fixture: &crate::common::RuntimeFixture,
    storage: nekos_storage::Storage,
    writer: FakeWriter,
    audits: FakeReviewClient,
    classifier: &Classifier,
    tasks: Vec<TaskConfig>,
) -> Orchestrator<FakeWriter, FakeReviewClient, TestPlanningClient> {
    let mut p = isolated_turn_prompts(runtime_fixture);
    p.options.enabled = false;
    p.review.expression_tasks = tasks;
    let bindings = Clients {
        draft: writer.clone(),
        revision: writer,
        audits: p
            .review
            .audits
            .iter()
            .map(|a| (a.id.clone(), audits.clone()))
            .collect(),
        verification: audits.clone(),
        revision_continuity: audits,
        expression_tasks: p
            .review
            .expression_tasks
            .iter()
            .filter(|t| t.enabled)
            .map(|t| {
                (
                    t.id.clone(),
                    Box::new(classifier.clone()) as Box<dyn StructuredClient>,
                )
            })
            .collect(),
        repetition: None,
        options: None,
        planning: BTreeMap::new(),
    };
    Orchestrator::new(
        storage,
        bindings,
        p.workflow.check().unwrap(),
        None,
        p.writer.check().unwrap(),
        p.revision_writer.check().unwrap(),
        p.review.check().unwrap(),
        p.options.check().unwrap(),
    )
    .unwrap()
}
#[tokio::test]
async fn arbitrary_task_ids_share_protocol_and_repair_without_new_workflow_branches() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::new(vec![
        Ok(draft("红豆：调度。\n红豆：又调度。")),
        Ok(draft("红豆：我想去看看。")),
    ]);
    let captured_writes = writer.writes.clone();
    let audits = FakeReviewClient::passing(2);
    audits
        .verification
        .lock()
        .unwrap()
        .push_back(Ok(VerificationResult {
            passed: true,
            review: "通过".into(),
            proposal_rejections: vec![],
        }));
    let classifier = Classifier::default();
    let calls = classifier.calls.clone();
    let engine = runtime(
        &runtime_fixture,
        storage.clone(),
        writer,
        audits,
        &classifier,
        vec![task("one"), task("another-independent-task")],
    );
    engine
        .run_turn(&session.id, "继续", &uuid::Uuid::now_v7().to_string())
        .await
        .unwrap();
    assert_eq!(calls.lock().unwrap().len(), 2);
    assert_eq!(captured_writes.lock().unwrap().len(), 2);
    assert!(captured_writes.lock().unwrap()[1].contains("保留互动，改掉调度说法"));
}
#[tokio::test]
async fn historical_requests_exclude_future_text_and_reuse_cached_source_labels() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::new(vec![
        Ok(draft("红豆：第一轮。")),
        Ok(draft("红豆：第二轮。")),
        Ok(draft("红豆：未来第三轮。")),
    ]);
    let classifier = Classifier::default();
    let calls = classifier.calls.clone();
    let mut t = task("frequency-task");
    t.ruleset.rules[0].decision = DecisionConfig::Frequency {
        groups: vec![Group {
            id: GroupId::Personal("红豆".into()),
            actors: vec!["红豆".into()],
            horizon: HistorySelection::Full,
            speaking_turn_window: 8,
            minimum_samples: 0,
            allowed_hits: 8,
            probability_step: 0.25,
            eligibility: Eligibility::CurrentMember,
        }],
    };
    let engine = runtime(
        &runtime_fixture,
        storage,
        writer,
        FakeReviewClient::passing(3),
        &classifier,
        vec![t],
    );
    for _ in 0..3 {
        engine
            .run_turn(&session.id, "继续", &uuid::Uuid::now_v7().to_string())
            .await
            .unwrap();
    }
    let calls = calls.lock().unwrap();
    let historical_first: Vec<_> = calls
        .iter()
        .filter(|c| c["data"]["candidate"] == "红豆：第一轮。")
        .collect();
    // Current recognition plus at most one source-correct historical recognition.
    assert!(historical_first.len() <= 2);
    for c in historical_first {
        assert!(!c.to_string().contains("第二轮"));
        assert!(!c.to_string().contains("未来第三轮"));
    }
}

#[tokio::test]
async fn review_world_mode_passes_pure_review_view_json_and_hits_candidate_cache() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    use super::support::{EndpointClient, background_prompts};
    use nekos::components::planning::PlanningTask;

    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::new(vec![
        Ok(draft("红豆：第一轮。")),
        Ok(draft("红豆：第二轮。")),
    ]);
    let classifier = Classifier::default();
    let calls = classifier.calls.clone();
    let mut t = task("review-world-task");
    t.context.world = WorldMode::Review;
    t.ruleset.rules[0].decision = DecisionConfig::Frequency {
        groups: vec![Group {
            id: GroupId::Personal("红豆".into()),
            actors: vec!["红豆".into()],
            horizon: HistorySelection::Full,
            speaking_turn_window: 8,
            minimum_samples: 0,
            allowed_hits: 8,
            probability_step: 0.25,
            eligibility: Eligibility::CurrentMember,
        }],
    };
    let audits = FakeReviewClient::passing(2);
    for entry in audits.audits.lock().unwrap().iter_mut() {
        entry.as_mut().unwrap().elapsed_minutes = Some(0);
    }
    let mut p = background_prompts(&runtime_fixture);
    p.options.enabled = false;
    p.review.expression_tasks = vec![t];
    let bindings = Clients {
        draft: writer.clone(),
        revision: writer,
        audits: p
            .review
            .audits
            .iter()
            .map(|a| (a.id.clone(), audits.clone()))
            .collect(),
        verification: audits.clone(),
        revision_continuity: audits,
        expression_tasks: BTreeMap::from([(
            "review-world-task".into(),
            Box::new(classifier.clone()) as Box<dyn StructuredClient>,
        )]),
        repetition: None,
        options: None,
        planning: BTreeMap::from([(
            PlanningTask::Background,
            TestPlanningClient(Arc::new(EndpointClient::default())),
        )]),
    };
    let engine = Orchestrator::new(
        storage.clone(),
        bindings,
        p.workflow.check().unwrap(),
        crate::common::checked_planning(p.planner, p.drama_designer).unwrap(),
        p.writer.check().unwrap(),
        p.revision_writer.check().unwrap(),
        p.review.check().unwrap(),
        p.options.check().unwrap(),
    )
    .unwrap();
    engine
        .run_turn(&session.id, "继续", "world-review-1")
        .await
        .unwrap();
    engine
        .run_turn(&session.id, "继续", "world-review-2")
        .await
        .unwrap();

    let calls = calls.lock().unwrap();
    assert_eq!(
        calls.len(),
        2,
        "turn-1 recognition must hit CandidateCache on turn 2"
    );
    for call in calls.iter() {
        let world_text = call["data"]["world"].as_str().expect("world string");
        assert!(!world_text.contains("## 世界状态"));
        assert!(!world_text.contains("## 本轮计时契约"));
        assert!(!world_text.contains("proposal_catalog"));
        let parsed: Value = serde_json::from_str(world_text)
            .expect("WorldMode::Review must serialize pure ReviewView JSON");
        assert!(parsed.is_object());
    }
}

#[tokio::test]
async fn expression_failures_keep_all_task_diagnostics_and_audit_error_precedence() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    for audit_fails in [false, true] {
        let (_dir, storage) = database().await;
        let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
            .await
            .unwrap();
        let audits = FakeReviewClient::passing(1);
        if audit_fails {
            audits.audits.lock().unwrap()[0] =
                Err(nekos_inference::Error::RequestTimeout("primary audit failure".into()).into());
        }
        let classifier = Classifier {
            failure: Some("expression failure"),
            ..Classifier::default()
        };
        let runtime = runtime(
            &runtime_fixture,
            storage.clone(),
            FakeWriter::new(vec![Ok(draft("红豆：调度。"))]),
            audits,
            &classifier,
            vec![task("z_first"), task("a_second")],
        );
        let error = runtime
            .run_turn(&session.id, "继续", "audit-error-precedence")
            .await
            .unwrap_err();
        let expected = if audit_fails {
            "primary audit failure"
        } else {
            "expression failure"
        };
        assert!(format!("{error:#}").contains(expected), "{error:#}");
        assert!(storage.history(&session.id).await.unwrap().is_empty());
        let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
        let stages = storage.stages(&attempt.id).await.unwrap();
        let expression_stages: Vec<_> = stages
            .iter()
            .filter(|s| s.stage.starts_with("expression_task:"))
            .map(|s| s.stage.as_str())
            .collect();
        assert_eq!(
            expression_stages,
            [
                "expression_task:z_first:error",
                "expression_task:a_second:error"
            ]
        );
        assert_eq!(classifier.calls.lock().unwrap().len(), 2);
    }
}
