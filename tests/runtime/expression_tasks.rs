use super::support::{
    FakeReviewClient, FakeWriter, database, draft, isolated_turn_prompts, output,
};
use crate::common::TestPlanningClient;
use nekos::{
    components::{
        context::HistoryPolicy,
        expression_tasks::config::*,
        review::types::{VerificationResult, VerificationResultData},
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
fn parse_task_metadata(input: &str) -> Value {
    let rest = input
        .strip_prefix("## task\n")
        .expect("expression task input must start with ## task");
    let line = rest.lines().next().expect("compact metadata JSON line");
    serde_json::from_str(line).expect("valid task metadata JSON")
}

fn extract_candidate(input: &str) -> Option<&str> {
    let (_, current) = input.rsplit_once("\n\n## current\n\n")?;
    let (_, candidate) = current.split_once("\n\n[candidate]\n")?;
    Some(candidate)
}

#[derive(Clone, Default)]
struct Classifier {
    failure: Option<&'static str>,
    calls: Arc<Mutex<Vec<String>>>,
    logical_contexts: Arc<Mutex<Vec<nekos_inference::LogicalContext>>>,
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
            let raw = request.input.text().into_owned();
            let rest = raw.strip_prefix("## task\n").expect("missing ## task");
            let task_meta: Value = serde_json::from_str(rest.lines().next().unwrap_or(""))?;
            self.calls.lock().unwrap().push(raw);
            if let Some(logical) = request.logical_context {
                self.logical_contexts.lock().unwrap().push(logical);
            }
            if let Some(message) = self.failure {
                return Err(nekos_inference::Error::RequestTimeout(message.into()));
            }
            let rules: Vec<_> = task_meta["classify"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(id, actors)| {
                    let results: Vec<_> = actors
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|actor| {
                            let text = task_meta["speech"][actor.as_str().unwrap()]
                                .as_str()
                                .unwrap();
                            json!({"actor":actor,"turn":"current","present":text.contains("调度"),"evidence":if text.contains("调度") {"调度"} else {""}})
                        })
                        .collect();
                    json!({"rule_id":id,"results":results})
                })
                .collect();
            Ok(output(json!({"rules":rules})))
        })
    }
}
fn task(id: &str) -> TaskConfig {
    TaskConfig::new(TaskConfigData {
        id: id.into(),
        enabled: true,
        writer_model: "fake-writer".into(),
        history: HistoryPolicy::compact(45_000, 5).unwrap(),
        instructions: "classification".into(),
        preservation_note: include_str!("../../prompts/review/expression-preservation-note.md")
            .trim()
            .into(),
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
    })
}
fn runtime(
    runtime_fixture: &crate::common::RuntimeFixture,
    storage: nekos_storage::Storage,
    writer: FakeWriter,
    audits: FakeReviewClient,
    classifier: &(impl StructuredClient + Clone + 'static),
    tasks: Vec<TaskConfig>,
) -> Orchestrator<FakeWriter, FakeReviewClient, TestPlanningClient> {
    let mut p = isolated_turn_prompts(runtime_fixture);
    p.options.enabled = false;
    p.review.expression_tasks = tasks.into_iter().map(|t| t.check().unwrap()).collect();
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
        .push_back(Ok(VerificationResult::new(VerificationResultData {
            passed: true,
            review: "通过".into(),
            proposal_rejections: vec![],
        })));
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
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert!(calls[0].contains("[candidate]\n红豆：调度。\n红豆：又调度。"));
    assert!(!calls[0].contains("红豆：调度。\\n红豆：又调度。"));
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
    let logical_contexts = classifier.logical_contexts.clone();
    let mut t = task("frequency-task");
    t.ruleset.rules[0].decision = DecisionConfig::Frequency {
        groups: vec![Group {
            id: GroupId::Personal("红豆".into()),
            actors: vec!["红豆".into()],
            horizon: Horizon::full(),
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
    let logical_contexts = logical_contexts.lock().unwrap();
    let historical_first: Vec<_> = calls
        .iter()
        .zip(logical_contexts.iter())
        .filter(|(c, _)| extract_candidate(c) == Some("红豆：第一轮。"))
        .collect();
    // Current recognition plus at most one source-correct historical recognition.
    assert!(historical_first.len() <= 2);
    for (c, logical) in historical_first {
        assert!(!c.contains("第二轮"));
        assert!(!c.contains("未来第三轮"));
        assert!(!c.contains("## history"));
        assert_eq!(logical.fixed[0].parts[0]["text"], "## history\n");
        assert!(logical.history.is_empty());
    }
}

#[tokio::test]
async fn review_world_mode_passes_pure_review_view_json_and_hits_candidate_cache() {
    use super::support::{EndpointClient, background_prompts};
    use nekos::components::planning::PlanningTask;

    let runtime_fixture = crate::common::RuntimeFixture::new();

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
    let logical_contexts = classifier.logical_contexts.clone();
    let mut t = task("review-world-task");
    t.context.world = WorldMode::Review;
    t.ruleset.rules[0].decision = DecisionConfig::Frequency {
        groups: vec![Group {
            id: GroupId::Personal("红豆".into()),
            actors: vec!["红豆".into()],
            horizon: Horizon::full(),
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
    p.review.expression_tasks = vec![t.check().unwrap()];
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
    let logical_contexts = logical_contexts.lock().unwrap();
    assert_eq!(
        calls.len(),
        2,
        "turn-1 recognition must hit CandidateCache on turn 2"
    );
    for (index, (call, logical)) in calls.iter().zip(logical_contexts.iter()).enumerate() {
        let meta = parse_task_metadata(call);
        let world_text = meta["world"].as_str().expect("world string");
        assert!(!world_text.contains("## 世界状态"));
        assert!(!world_text.contains("## 本轮计时契约"));
        assert!(!world_text.contains("proposal_catalog"));
        let parsed: Value = serde_json::from_str(world_text)
            .expect("WorldMode::Review must serialize pure ReviewView JSON");
        assert!(parsed.is_object());
        assert!(!call.contains("## history"));
        assert_eq!(logical.fixed[0].parts[0]["text"], "## history\n");
        assert_eq!(logical.history.len(), index);
        assert!(call.contains("## current\n\n"));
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

#[derive(Clone)]
struct PartialFailureClassifier {
    classifier: Classifier,
    target: &'static str,
    invalid_labels: bool,
}
impl StructuredClient for PartialFailureClassifier {
    fn model_name(&self) -> &'static str {
        "partial-classifier"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn cache_identity(&self) -> Option<String> {
        Some("partial-classifier-v1".into())
    }
    fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
        Box::pin(async move {
            let raw = request.input.text();
            let fail = extract_candidate(&raw) == Some(self.target);
            if fail && !self.invalid_labels {
                return Err(nekos_inference::Error::RequestTimeout(
                    "injected recognition failure".into(),
                ));
            }
            let mut result = self.classifier.complete(request).await?;
            if fail {
                result.value = json!({"rules": []});
            }
            result.usage.cache_write_input_tokens = 3;
            result.metrics.request_attempts = 2;
            result.metrics.retry_wait_ms = 11;
            Ok(result)
        })
    }
}

#[tokio::test]
async fn expression_partial_failures_preserve_completed_recognitions() {
    use nekos_contracts::persistence::AttemptStatus;
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let narratives = ["红豆：第一轮。", "红豆：第二轮。", "红豆：本轮。"];
    for invalid_labels in [false, true] {
        for target in narratives {
            let (_dir, storage) = database().await;
            let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
                .await
                .unwrap();
            let seed = runtime(
                &runtime_fixture,
                storage.clone(),
                FakeWriter::new(narratives[..2].iter().map(|n| Ok(draft(n))).collect()),
                FakeReviewClient::passing(2),
                &Classifier::default(),
                vec![],
            );
            for i in 0..2 {
                seed.run_turn(&session.id, "继续", &format!("seed-{i}"))
                    .await
                    .unwrap();
            }
            let boundary = storage.boundary(&session.id).await.unwrap();
            let mut config = task("partial");
            config.ruleset.rules[0].decision = DecisionConfig::Frequency {
                groups: vec![Group {
                    id: GroupId::Personal("红豆".into()),
                    actors: vec!["红豆".into()],
                    horizon: Horizon::full(),
                    speaking_turn_window: 8,
                    minimum_samples: 0,
                    allowed_hits: 8,
                    probability_step: 0.25,
                    eligibility: Eligibility::CurrentMember,
                }],
            };
            let client = PartialFailureClassifier {
                classifier: Classifier::default(),
                target,
                invalid_labels,
            };
            let engine = runtime(
                &runtime_fixture,
                storage.clone(),
                FakeWriter::new(vec![Ok(draft(narratives[2]))]),
                FakeReviewClient::passing(1),
                &client,
                vec![config],
            );
            engine
                .run_turn(&session.id, "继续", "partial-failure")
                .await
                .unwrap_err();
            let attempts = storage.attempts(&session.id).await.unwrap();
            let attempt = attempts
                .iter()
                .find(|a| a.request_id == "partial-failure")
                .unwrap();
            assert!(matches!(attempt.status, AttemptStatus::Failed { .. }));
            assert!(attempt.finished_at.is_some());
            assert_eq!(storage.boundary(&session.id).await.unwrap(), boundary);
            let stages = storage.stages(&attempt.id).await.unwrap();
            let expression: Vec<_> = stages
                .iter()
                .filter(|s| s.stage.starts_with("expression_task:partial:"))
                .collect();
            assert_eq!(
                expression.last().unwrap().stage,
                "expression_task:partial:error"
            );
            assert!(!expression.iter().any(|s| s.stage.ends_with(":decision")));
            let calls = &expression[..expression.len() - 1];
            let expected: Vec<_> = narratives
                .iter()
                .filter(|n| invalid_labels || **n != target)
                .collect();
            assert_eq!(
                calls.len(),
                expected.len(),
                "target={target}, invalid_labels={invalid_labels}"
            );
            for (stage, narrative) in calls.iter().zip(expected) {
                let input = stage.input.as_ref().unwrap();
                assert_eq!(extract_candidate(input), Some(*narrative));
                let mut expected_usage = output::<_, ()>(()).usage;
                expected_usage.cache_write_input_tokens = 3;
                assert_eq!(stage.usage, expected_usage);
                assert_eq!(
                    (
                        stage.duration_ms,
                        stage.request_attempts,
                        stage.retry_wait_ms
                    ),
                    (7, 2, 11)
                );
            }
        }
    }
}
