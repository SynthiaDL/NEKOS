use super::support::{
    EndpointClient, FakeReviewClient, FakeWriter, database, draft, event_prompts, output,
    warmup_drama,
};
use crate::common::{PlanningFixture, StartupFixture, fixture_runtime};
use nekos::components::planning::PlanningTask;
use nekos::components::planning::drama::events::WishStatus;
use nekos::components::planning::persistence::planning_state;
use nekos::components::planning::proposals::{ProposalRejection, RejectionScope};
use nekos::components::review::types::{AuditResult, VerificationResult};
use nekos::components::sessions::{create_session, fork_at_validating_planning};
use nekos_contracts::persistence::{AttemptKind, AttemptStatus};
use nekos_inference::types::{ModelOutput, StructuredClient, StructuredRequest};
use serde_json::{Value, json};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use tokio::sync::Barrier;

fn publication_signal() -> (
    impl FnOnce(&str) + Send + 'static,
    tokio::sync::oneshot::Receiver<String>,
) {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    (
        move |attempt| {
            let _ = sender.send(String::from(attempt));
        },
        receiver,
    )
}

async fn published_attempt(published: tokio::sync::oneshot::Receiver<String>) -> String {
    tokio::time::timeout(std::time::Duration::from_secs(5), published)
        .await
        .expect("wish publication timed out")
        .expect("worker stopped before publishing the wish")
}

#[derive(Clone)]
struct WishGenClient {
    wish: &'static str,
    why_now: &'static str,
    calls: Arc<Mutex<Vec<Value>>>,
    block_after_entering: Option<Arc<Barrier>>,
}

impl WishGenClient {
    fn immediate(wish: &'static str, why_now: &'static str) -> Self {
        Self {
            wish,
            why_now,
            calls: Arc::new(Mutex::new(Vec::new())),
            block_after_entering: None,
        }
    }
}

impl StructuredClient for WishGenClient {
    fn cache_identity(&self) -> Option<String> {
        Some("wish-gen-fixture".into())
    }
    fn model_name(&self) -> &'static str {
        "wish-gen-fixture"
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
            let input: Value = serde_json::from_str(&request.input.text())?;
            self.calls.lock().unwrap().push(input);
            if let Some(entered) = &self.block_after_entering {
                entered.wait().await;
                std::future::pending::<()>().await;
            }
            Ok(output(json!({
                "wish": self.wish,
                "why_now": self.why_now
            })))
        })
    }
}

#[derive(Clone)]
struct WishGateClient {
    mode: &'static str,
    calls: Arc<Mutex<Vec<Value>>>,
}

impl WishGateClient {
    fn new(mode: &'static str) -> Self {
        Self {
            mode,
            calls: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl StructuredClient for WishGateClient {
    fn cache_identity(&self) -> Option<String> {
        Some("wish-gate-fixture".into())
    }
    fn model_name(&self) -> &'static str {
        "wish-gate-fixture"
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
            let input: Value = serde_json::from_str(&request.input.text())?;
            self.calls.lock().unwrap().push(input.clone());
            let eligible: Vec<Value> = input["dormant_wishes"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|w| {
                    json!({
                        "id": w["id"],
                        "surface_mode": self.mode,
                        "reason": "当前气氛轻松，适合自然提起"
                    })
                })
                .collect();
            let verdict = if eligible.is_empty() {
                json!({
                    "eligible_wishes": [],
                    "expired_wish_ids": [],
                    "prohibition_reason": "当前无可用愿望"
                })
            } else {
                json!({
                    "eligible_wishes": eligible,
                    "expired_wish_ids": [],
                    "prohibition_reason": null
                })
            };
            Ok(output(verdict))
        })
    }
}

#[derive(Clone)]
struct WishRejectReviewClient {
    future_plan: bool,
    audit_calls: Arc<Mutex<usize>>,
}

impl WishRejectReviewClient {
    fn new(future_plan: bool) -> Self {
        Self {
            future_plan,
            audit_calls: Arc::new(Mutex::new(0)),
        }
    }
}

impl StructuredClient for WishRejectReviewClient {
    fn model_name(&self) -> &'static str {
        "wish-reject-review"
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
            if request.schema["properties"].get("passed").is_some() {
                return Ok(output(serde_json::to_value(VerificationResult {
                    passed: true,
                    review: "ok".into(),
                    proposal_rejections: vec![],
                })?));
            }
            let mut count = self.audit_calls.lock().unwrap();
            *count += 1;
            let is_first = *count == 1;
            let input_text = request.input.text();
            let proposal_ref = input_text
                .lines()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .find_map(|value| {
                    value["proposal_catalog"]
                        .as_array()
                        .and_then(|items| {
                            items
                                .iter()
                                .find(|p| p["kind"] == "wish")
                                .and_then(|p| p["reference"].as_str())
                        })
                        .map(str::to_owned)
                });
            let mut result = AuditResult {
                requires_revision: false,
                elapsed_minutes: Some(5),
                review: "ok".into(),
                proposal_rejections: vec![],
            };
            if is_first && let Some(reference) = proposal_ref {
                result.requires_revision = true;
                result.review = "愿望提案与已提交事实冲突。".into();
                result.proposal_rejections.push(ProposalRejection {
                    proposal_ref: reference,
                    scope: if self.future_plan {
                        RejectionScope::FuturePlan {
                            impact: "核心物料已消耗完毕，后续无法实施。".into(),
                        }
                    } else {
                        RejectionScope::CurrentProposal
                    },
                    faulty_premise: "本轮场景前提暂不匹配。".into(),
                    basis: "前文已确立当前忙碌事实。".into(),
                });
            }
            Ok(output(serde_json::to_value(result)?))
        })
    }
}

fn wish_prompts(runtime_fixture: &crate::common::RuntimeFixture) -> StartupFixture {
    let mut p = event_prompts(runtime_fixture);
    crate::typestate::edit_drama(&mut p, |drama| {
        *drama.turn_pressure_mut() = 0.0;
        *drama.minute_cap_mut() = 0.0;
        drama.event_designer_mut().wish.enabled = true;
        drama.event_designer_mut().wish.target_pool_size = 1;
        drama.event_designer_mut().wish.max_dormant_wishes = 4;
        drama.event_designer_mut().wish.generation_cooldown_turns = 1;
        drama.event_designer_mut().wish.surface_cooldown_turns = 2;
        drama.event_designer_mut().wish.turn_pressure = 12.0;
        drama.event_designer_mut().wish.minute_cap = 0.0;
        drama.event_designer_mut().wish.probability_divisor = 12.0;
    });
    p
}

#[tokio::test]
async fn prewarm_wish_generation_merges_on_matching_boundary_surfaces_and_reconciles_t1() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&runtime_fixture, &storage, &session).await;
    let before_idle = planning_state(&storage, &session.boundary()).await.unwrap();
    assert!(before_idle.drama.as_ref().unwrap().creative.wishes.is_empty());

    let wish_gen = Arc::new(WishGenClient::immediate(
        "想拉大家在阳台试吃冰镇葡萄果冻",
        "午后微热，正好顺口提议",
    ));
    let wish_gate = Arc::new(WishGateClient::new("act_now"));
    let writer = FakeWriter::successful(2);
    let recorded_writes = writer.writes.clone();

    let runtime = Arc::new(
        fixture_runtime(
            storage.clone(),
            writer,
            FakeReviewClient::passing(2),
            wish_prompts(&runtime_fixture),
        )
        .unwrap()
        .with_fixture_recognition(Arc::new(EndpointClient::default()))
        .fixture_client([PlanningTask::WishGeneration], wish_gen.clone())
        .fixture_client([PlanningTask::WishGate], wish_gate.clone()),
    );

    // Idle prewarm records AttemptKind::Prewarm without mutating DramaState on disk.
    let (on_published, published) = publication_signal();
    let worker = runtime
        .prewarm_wish_generation(&session.id, on_published)
        .await
        .unwrap()
        .expect("wish prewarm worker should start when pool is empty");
    let prewarm_id = published_attempt(published).await;
    let prewarm_stages = storage.stages(&prewarm_id).await.unwrap();
    assert!(prewarm_stages.iter().any(|s| s.stage == "drama_wish_generation" && s.input.is_some()));
    assert!(prewarm_stages.iter().any(|s| s.stage == "drama_wish_seed"));
    assert_eq!(
        planning_state(&storage, &session.boundary()).await.unwrap(),
        before_idle
    );

    // Turn T: atomically merges prewarmed wish, evaluates WishGate, projects wish_proposal to Writer.
    runtime
        .run_turn(&session.id, "推开窗户透气", "wish-surface-t1")
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), worker)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(
        storage
            .get_attempt(&prewarm_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        AttemptStatus::Completed
    );

    let writer_input = recorded_writes.lock().unwrap()[0].clone();
    let writing_line = writer_input
        .lines()
        .find(|line| line.contains("\"wish_proposal\""))
        .expect("writer input must include wish_proposal");
    let writing_json: Value = serde_json::from_str(writing_line).unwrap();
    let wish_prop = &writing_json["wish_proposal"];
    assert_eq!(wish_prop["wish"], "想拉大家在阳台试吃冰镇葡萄果冻");
    assert_eq!(wish_prop["surface_mode"], "act_now");
    assert!(wish_prop.get("id").is_none());
    assert!(wish_prop.get("facet_id").is_none());
    assert!(wish_prop.get("why_now").is_none());

    let state_t1 = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert!(state_t1.creative.selected_wish.is_some());
    assert_eq!(state_t1.creative.wishes[0].status, WishStatus::Surfaced);

    // Turn T+1: EndpointClient reconciles wish_performed = true -> Realized + pressure reset + cooldown set.
    runtime
        .run_turn(&session.id, "好主意，去阳台吧", "wish-reconcile-t2")
        .await
        .unwrap();
    let state_t2 = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert!(state_t2.creative.selected_wish.is_none());
    assert_eq!(state_t2.creative.wishes[0].status, WishStatus::Realized);
    assert!(state_t2.creative.wish_pressure.abs() < f64::EPSILON);
    assert_eq!(state_t2.creative.wish_cooldown_remaining, 1);
    assert_eq!(wish_gate.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn prewarm_wish_generation_never_blocks_fast_turn_and_isolates_forked_boundaries() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&runtime_fixture, &storage, &session).await;

    // 1. Unready prewarm blocked on barrier never blocks fast turn.
    let entered = Arc::new(Barrier::new(2));
    let slow_gen = Arc::new(WishGenClient {
        wish: "不该阻塞也不该合入的愿望",
        why_now: "未完成",
        calls: Arc::new(Mutex::new(Vec::new())),
        block_after_entering: Some(entered.clone()),
    });
    let runtime = Arc::new(
        fixture_runtime(
            storage.clone(),
            FakeWriter::successful(2),
            FakeReviewClient::passing(2),
            wish_prompts(&runtime_fixture),
        )
        .unwrap()
        .with_fixture_recognition(Arc::new(EndpointClient::default()))
        .fixture_client([PlanningTask::WishGeneration], slow_gen)
        .fixture_client([PlanningTask::WishGate], Arc::new(WishGateClient::new("act_now"))),
    );

    let (on_published, published) = publication_signal();
    let worker = runtime
        .prewarm_wish_generation(&session.id, on_published)
        .await
        .unwrap()
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), entered.wait())
        .await
        .expect("wish generation did not start");
    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        runtime.run_turn(&session.id, "快进一轮", "fast-turn"),
    )
    .await
    .expect("fast turn must not block on unready wish prewarm")
    .unwrap();

    tokio::time::timeout(std::time::Duration::from_secs(2), worker)
        .await
        .unwrap()
        .unwrap()
        .unwrap();

    assert!(published.await.is_err());
    let after_fast = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert!(after_fast.creative.wishes.is_empty());
    let prewarm_attempts: Vec<_> = storage
        .attempts(&session.id)
        .await
        .unwrap()
        .into_iter()
        .filter(|a| a.kind == AttemptKind::Prewarm)
        .collect();
    assert_eq!(prewarm_attempts[0].status, AttemptStatus::Cancelled);

    // 2. Completed prewarm on original boundary does not pollute a forked session.
    let forked = fork_at_validating_planning(&storage, &session.id, None)
        .await
        .unwrap();
    let fast_gen = Arc::new(WishGenClient::immediate(
        "只属于原分支的待机愿望",
        "仅在原边界生成",
    ));
    let runtime_fork = Arc::new(
        fixture_runtime(
            storage.clone(),
            FakeWriter::successful(1),
            FakeReviewClient::passing(1),
            wish_prompts(&runtime_fixture),
        )
        .unwrap()
        .with_fixture_recognition(Arc::new(EndpointClient::default()))
        .fixture_client([PlanningTask::WishGeneration], fast_gen)
        .fixture_client([PlanningTask::WishGate], Arc::new(WishGateClient::new("act_now"))),
    );
    let (on_published, published) = publication_signal();
    let worker_orig = runtime_fork
        .prewarm_wish_generation(&session.id, on_published)
        .await
        .unwrap()
        .unwrap();
    published_attempt(published).await;
    runtime_fork
        .run_turn(&forked.id, "切到分叉分支", "fork-turn")
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), worker_orig)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let fork_state = planning_state(&storage, &storage.boundary(&forked.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert!(fork_state.creative.wishes.is_empty());
    let orig_state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert!(orig_state.creative.wishes.is_empty());
}

#[tokio::test]
async fn wish_runtime_review_rejection_handles_current_proposal_and_future_plan() {
    for future_plan in [false, true] {
        let runtime_fixture = crate::common::RuntimeFixture::new();
        let (_dir, storage) = database().await;
        let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
            .await
            .unwrap();
        let session = warmup_drama(&runtime_fixture, &storage, &session).await;

        let wish_gen = Arc::new(WishGenClient::immediate(
            "想找姐姐一起烤蜂蜜小饼干",
            "昨天刚买了新蜂蜜",
        ));
        let wish_gate = Arc::new(WishGateClient::new("act_now"));
        let writer = FakeWriter::new(vec![Ok(draft("初稿")), Ok(draft("返修终稿"))]);
        let recorded_writes = writer.writes.clone();

        let runtime = Arc::new(
            fixture_runtime(
                storage.clone(),
                writer,
                WishRejectReviewClient::new(future_plan),
                wish_prompts(&runtime_fixture),
            )
            .unwrap()
            .with_fixture_recognition(Arc::new(EndpointClient::default()))
            .fixture_client([PlanningTask::WishGeneration], wish_gen)
            .fixture_client([PlanningTask::WishGate], wish_gate),
        );

        let (on_published, published) = publication_signal();
        let worker = runtime
            .prewarm_wish_generation(&session.id, on_published)
            .await
            .unwrap()
            .unwrap();
        published_attempt(published).await;

        runtime
            .run_turn(&session.id, "继续忙碌", "wish-reject-turn")
            .await
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), worker)
            .await
            .unwrap()
            .unwrap()
            .unwrap();

        {
            let captured_inputs = recorded_writes.lock().unwrap();
            assert_eq!(captured_inputs.len(), 2);
            assert!(captured_inputs[0].contains("wish_proposal"));
            assert!(!captured_inputs[1].contains("wish_proposal"));
        }

        let state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
            .await
            .unwrap()
            .drama
            .unwrap();
        assert!(state.creative.selected_wish.is_none());
        assert_eq!(state.creative.proposal_rejections.len(), 1);
        assert_eq!(
            state.creative.wishes[0].status,
            if future_plan {
                WishStatus::Expired
            } else {
                WishStatus::Dormant
            }
        );
    }
}
