use super::support::{
    EndpointClient, FakeReviewClient, FakeWriter, database, draft, event_prompts, output,
};
use crate::support::{PlanningFixture, fixture_runtime};
use nekos::components::error::Error as ComponentError;
use nekos::components::planning::persistence::planning_state;
use nekos::components::review::{
    client::{AuditTask, ReviewOutput},
    types::{AuditResult, AuditResultData, VerificationResult, VerificationResultData},
};
use nekos::components::sessions::create_session;
use nekos_inference::LogicalContext;
use nekos_inference::types::{CacheFuture, StructuredClient, StructuredRequest};
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct ProposalCorrector {
    audit_calls: Arc<Mutex<usize>>,
    verification_calls: Arc<Mutex<usize>>,
    invalid_attempts: usize,
    reject_repair_context: bool,
    reject_in_verification: bool,
}

fn proposal_reference(shared: &str) -> String {
    shared
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find_map(|value| {
            value["proposal_catalog"]
                .as_array()
                .and_then(|items| items.first())
                .and_then(|p| p["reference"].as_str())
                .map(str::to_owned)
        })
        .expect("proposal catalog")
}

fn supply_rejection(
    reference: String,
    future: bool,
) -> nekos::components::planning::proposals::ProposalRejection {
    use nekos::components::planning::proposals::*;
    ProposalRejection {
        proposal_ref: reference,
        scope: if future {
            RejectionScope::FuturePlan {
                impact: "后续赶工计划也以未经嘉祥接受的供货义务为前提".into(),
            }
        } else {
            RejectionScope::CurrentProposal
        },
        faulty_premise: "把供货单夹进书里等同于嘉祥默认接受".into(),
        basis: "嘉祥只说今天看看，不一定做，没有接受供货".into(),
    }
}

impl ProposalCorrector {
    fn audit_task(
        &self,
        _: AuditTask,
        context: &LogicalContext,
    ) -> impl std::future::Future<Output = nekos_inference::Result<ReviewOutput<AuditResult>>> + Send
    {
        let scope = context.authority.as_ref().unwrap();
        let shared = context.input.text();
        let mut result = AuditResult::new(AuditResultData {
            proposal_rejections: vec![],
            requires_revision: false,
            review: "通过".into(),
            elapsed_minutes: Some(1),
        });
        if scope.lane == "audit:audit_0" {
            let mut calls = self.audit_calls.lock().unwrap();
            *calls += 1;
            if *calls <= self.invalid_attempts + 1 {
                result.requires_revision = true;
                result.review = "删除未经玩家接受的供货承诺，保留查看配方。".into();
                if !self.reject_in_verification {
                    result.proposal_rejections.push(supply_rejection(
                        if *calls <= self.invalid_attempts {
                            "opening:missing".into()
                        } else {
                            proposal_reference(&shared)
                        },
                        false,
                    ));
                }
            }
        }
        std::future::ready(Ok(output(result)))
    }
    fn verify_context(
        &self,
        context: &LogicalContext,
    ) -> impl std::future::Future<Output = nekos_inference::Result<ReviewOutput<VerificationResult>>>
    + Send {
        let shared = context.input.text();
        let mut calls = self.verification_calls.lock().unwrap();
        *calls += 1;
        let reject = self.reject_in_verification && *calls == 1;
        std::future::ready(Ok(output(VerificationResult::new(
            VerificationResultData {
                passed: !reject,
                review: if reject {
                    "返修仍以已接单为前提安排赶工；拒绝未来计划。"
                } else {
                    "通过"
                }
                .into(),
                proposal_rejections: if reject {
                    vec![supply_rejection(proposal_reference(&shared), true)]
                } else {
                    vec![]
                },
            },
        ))))
    }
}
impl StructuredClient for ProposalCorrector {
    fn model_name(&self) -> &'static str {
        "proposal-feedback-fixture"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete(
        &self,
        request: StructuredRequest,
    ) -> CacheFuture<'_, nekos_inference::types::ModelOutput<serde_json::Value>> {
        Box::pin(async move {
            if self.reject_repair_context && request.input.text().contains("protocol_correction") {
                return Err(super::support::rejected_context(&request.input.text(), 97));
            }
            let context = request.logical_context.as_ref().unwrap();
            let value = if request.name == "verification" {
                self.verify_context(context)
                    .await?
                    .map(|v| serde_json::to_value(v).unwrap())
            } else {
                let task = if request.schema["properties"]
                    .get("elapsed_minutes")
                    .is_some()
                {
                    AuditTask::Continuity
                } else {
                    AuditTask::General
                };
                self.audit_task(task, context)
                    .await?
                    .map(|v| serde_json::to_value(v).unwrap())
            };
            Ok(value.map(|v| super::support::review_wire(&request, v)))
        })
    }
}

// A ready payoff is a live rejectable proposal. Writer-created environment changes are not.
async fn supply_setup(
    storage: &nekos_storage::Storage,
    session: &nekos_contracts::persistence::Session,
) -> (nekos_contracts::persistence::Session, Arc<EndpointClient>) {
    use nekos::components::planning::drama::events::{
        Citation, HookCandidate, HookReview, HookStatus,
    };
    let planner = Arc::new(EndpointClient::default());
    let mut cfg = super::support::endpoint_prompts();
    cfg.edit_drama(|drama| {
        *drama.turn_pressure_mut() = 0.0;
        *drama.minute_cap_mut() = 0.0;
    });
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::new(vec![
            Ok(draft("时雨：供货单先夹在书里。")),
            Ok(draft("时雨：哥哥要看看这张单子吗？")),
        ]),
        FakeReviewClient::passing(2),
        cfg,
    )
    .unwrap()
    .with_fixture_recognition(planner.clone());
    runtime
        .run_turn(&session.id, "", "supply-start")
        .await
        .unwrap();
    planner.facts.lock().unwrap().candidates = vec![HookCandidate {
        detail: "供货单夹在书里就算接单".into(),
        evidence: Citation { turn: 1 },
        earliest_time: None,
    }];
    runtime
        .run_turn(&session.id, "", "supply-establish")
        .await
        .unwrap();
    let session = storage.get_session(&session.id).await.unwrap();
    let state = planning_state(storage, &session.boundary()).await.unwrap();
    let id = state.drama.as_ref().unwrap().creative.hooks[0].id.clone();
    let endpoint = Arc::new(EndpointClient::default());
    endpoint.facts.lock().unwrap().hooks = vec![HookReview {
        id,
        status: HookStatus::Ready,
        evidence: vec![Citation { turn: 2 }],
    }];
    (session, endpoint)
}

fn event_calls(endpoint: &EndpointClient) -> usize {
    endpoint
        .call_names
        .lock()
        .unwrap()
        .iter()
        .filter(|s| s.as_str() == "drama_events")
        .count()
}

#[tokio::test]
async fn proposal_rejection_repairs_commits_and_forks_without_repeating_planning() {
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let (session, endpoint) = supply_setup(&storage, &session).await;
    let corrector = ProposalCorrector {
        invalid_attempts: 1,
        ..Default::default()
    };
    let writer = FakeWriter::new(vec![
        Ok(draft("时雨：夹进书里，就算哥哥接单了。")),
        Ok(draft("时雨：这张供货单先给哥哥看看，要不要接由哥哥决定。")),
    ]);
    let captured_inputs = writer.writes.clone();
    let prompts = event_prompts();
    let runtime = fixture_runtime(storage.clone(), writer, corrector.clone(), prompts.clone())
        .unwrap()
        .with_fixture_recognition(endpoint.clone());
    let result = runtime
        .run_turn(&session.id, "今天先看看，不一定做。", "reject-supply")
        .await
        .unwrap();
    assert_eq!(event_calls(&endpoint), 1);
    assert_eq!(*corrector.audit_calls.lock().unwrap(), 2); // One bounded protocol correction.
    assert_eq!(captured_inputs.lock().unwrap().len(), 2);
    let revised: serde_json::Value = captured_inputs.lock().unwrap()[1]
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|v| v.get("drama_directions").is_some())
        .unwrap();
    assert!(revised["drama_directions"].get("payoff").is_none());
    assert!(
        revised["drama_directions"]["directions_by_actor"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d.get("opening").is_none())
    );
    let current = storage.get_session(&session.id).await.unwrap();
    let world = planning_state(&storage, &current.boundary()).await.unwrap();
    let state = world.drama.as_ref().unwrap();
    assert_eq!(state.creative.proposal_rejections.len(), 1);
    assert!(state.creative.selected_payoff.is_none());
    assert_eq!(state.creative.hooks.len(), 1);
    assert!(state.creative.hooks[0].detail.contains("供货单"));
    assert!(
        matches!(&state.creative.proposal_rejections[0].original.content,
        nekos::components::planning::proposals::ProposalContent::Payoff{hook_id,..}
        if *hook_id == state.creative.hooks[0].id)
    );
    let same = runtime
        .run_turn(&session.id, "ignored", "reject-supply")
        .await
        .unwrap();
    assert_eq!(same.turn_id, result.turn_id);
    assert_eq!(event_calls(&endpoint), 1);
    let next = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        event_prompts(),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(super::support::EndpointClient::default()));
    let later = next
        .run_turn(&session.id, "继续看看", "after-rejection")
        .await
        .unwrap();
    let fork = storage
        .fork_before(&session.id, &later.turn_id)
        .await
        .unwrap();
    assert_eq!(
        planning_state(&storage, &fork.boundary()).await.unwrap(),
        world
    );
}

#[tokio::test]
async fn verification_can_reject_a_future_plan_without_repeating_planning() {
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let (session, endpoint) = supply_setup(&storage, &session).await;
    let corrector = ProposalCorrector {
        reject_in_verification: true,
        ..Default::default()
    };
    let writer = FakeWriter::new(vec![
        Ok(draft("时雨：哥哥已经接单。")),
        Ok(draft("时雨：那我们先替哥哥安排赶工。")),
        Ok(draft("时雨：先看看委托内容吧。")),
    ]);
    let prompts = event_prompts();
    let runtime = fixture_runtime(storage.clone(), writer, corrector.clone(), prompts.clone())
        .unwrap()
        .with_fixture_recognition(endpoint.clone());
    runtime
        .run_turn(&session.id, "今天先看看，不一定做。", "verify-supply")
        .await
        .unwrap();
    let state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .into_state()
        .drama
        .unwrap();
    assert_eq!(state.creative.proposal_rejections.len(), 1);
    assert_eq!(
        state.creative.proposal_rejections[0].sources,
        ["verification"]
    );
    assert!(!state.directions.is_empty());
    assert!(state.creative.selected_payoff.is_none());
    assert_eq!(*corrector.verification_calls.lock().unwrap(), 2);
    assert_eq!(event_calls(&endpoint), 1);
}

#[tokio::test]
async fn rejected_proposals_do_not_commit_on_revision_or_protocol_failure() {
    for protocol_failure in [false, true] {
        let (_dir, storage) = database().await;
        let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
            .await
            .unwrap();
        let (session, endpoint) = supply_setup(&storage, &session).await;
        let before = planning_state(&storage, &session.boundary()).await.unwrap();
        let corrector = ProposalCorrector {
            invalid_attempts: if protocol_failure { 9 } else { 0 },
            ..Default::default()
        };
        let writer = FakeWriter::new(vec![
            Ok(draft("时雨：哥哥已经接单。")),
            Err(ComponentError::InvalidModelOutput("revision failed".into()).into()),
        ]);
        let prompts = event_prompts();
        let runtime = fixture_runtime(storage.clone(), writer, corrector.clone(), prompts.clone())
            .unwrap()
            .with_fixture_recognition(endpoint.clone());
        assert!(
            runtime
                .run_turn(&session.id, "今天先看看，不一定做。", "failed-supply")
                .await
                .is_err()
        );
        assert_eq!(
            planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
                .await
                .unwrap(),
            before
        );
        assert_eq!(storage.history(&session.id).await.unwrap().len(), 2);
        assert_eq!(
            *corrector.audit_calls.lock().unwrap(),
            if protocol_failure { 3 } else { 1 }
        );
        // A clean retry reuses the preparation, with no failed rejection state leaked.
        let retry = fixture_runtime(
            storage.clone(),
            FakeWriter::successful(1),
            FakeReviewClient::passing(1),
            prompts,
        )
        .unwrap()
        .with_fixture_recognition(endpoint.clone());
        retry
            .run_turn(&session.id, "今天先看看，不一定做。", "failed-supply")
            .await
            .unwrap();
        assert_eq!(event_calls(&endpoint), 1);
    }
}

#[tokio::test]
async fn context_rejected_review_repair_preserves_first_billable_reply() {
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let (session, endpoint) = supply_setup(&storage, &session).await;
    let corrector = ProposalCorrector {
        invalid_attempts: 1,
        reject_repair_context: true,
        ..Default::default()
    };
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        corrector,
        event_prompts(),
    )
    .unwrap()
    .with_fixture_recognition(endpoint.clone());
    let error = runtime
        .run_turn(&session.id, "继续", "repair-ctx")
        .await
        .unwrap_err();
    assert!(
        nekos::orchestrator::find_context_limit_error(&error).is_some(),
        "{error:#}"
    );
    let attempt = storage
        .attempts(&session.id)
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.request_id == "repair-ctx")
        .unwrap();
    let stages = storage.stages(&attempt.id).await.unwrap();
    let costs: Vec<_> = stages
        .iter()
        .filter(|s| s.stage.starts_with("audit_audit_0") && s.usage.input_tokens > 0)
        .map(|s| (s.stage.as_str(), s.usage.input_tokens))
        .collect();
    assert_eq!(
        costs,
        [("audit_audit_0_invalid_1", 10), ("audit_audit_0", 97)]
    );
}
