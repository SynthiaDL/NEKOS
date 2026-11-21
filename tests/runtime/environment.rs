use super::support::{
    EndpointClient, FakeReviewClient, FakeWriter, database, draft, event_prompts, output,
    warmup_drama,
};
use crate::common::{PlanningFixture, fixture_runtime};
use nekos::components::error::Error as ComponentError;
use nekos::components::planning::PlanningTask;
use nekos::components::planning::RepetitionView;
use nekos::components::planning::background::BackgroundUpdate;
use nekos::components::planning::drama::events::{EnvironmentTier, EnvironmentTriggerKind};
use nekos::components::planning::output::WorldInputs;
use nekos::components::planning::persistence::planning_state;
use nekos::components::planning::proposals::{self, ProposalRejection, RejectionScope};
use nekos::components::review::types::{AuditResult, VerificationResult};
use nekos::components::sessions::create_session;
use nekos_contracts::persistence::AttemptStatus;
use nekos_inference::types::{ModelOutput, StructuredClient, StructuredRequest};
use serde_json::{Value, json};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use tokio::sync::Barrier;

#[derive(Clone)]
struct EnvGateClient {
    trigger_kind: &'static str,
    first_only: bool,
    calls: Arc<Mutex<usize>>,
}

impl EnvGateClient {
    fn new(trigger_kind: &'static str) -> Self {
        Self {
            trigger_kind,
            first_only: false,
            calls: Arc::new(Mutex::new(0)),
        }
    }
    fn first_only(trigger_kind: &'static str) -> Self {
        Self {
            trigger_kind,
            first_only: true,
            calls: Arc::new(Mutex::new(0)),
        }
    }
}

impl StructuredClient for EnvGateClient {
    fn cache_identity(&self) -> Option<String> {
        Some("env-gate-fixture".into())
    }
    fn model_name(&self) -> &'static str {
        "env-gate-fixture"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete(
        &self,
        _request: StructuredRequest,
    ) -> Pin<Box<dyn Future<Output = nekos_inference::Result<ModelOutput<Value>>> + Send + '_>>
    {
        Box::pin(async move {
            let mut count = self.calls.lock().unwrap();
            *count += 1;
            let kind = if self.first_only && *count > 1 {
                "none"
            } else {
                self.trigger_kind
            };
            let verdict = if kind == "none" {
                json!({
                    "trigger_kind": "none",
                    "stage_context": null,
                    "prohibition_reason": "当前无需环境变数。"
                })
            } else {
                json!({
                    "trigger_kind": kind,
                    "stage_context": "清晨开店迎客，店内尚未有客人。",
                    "prohibition_reason": null
                })
            };
            Ok(output(verdict))
        })
    }
}

#[derive(Clone)]
struct EnvDesignClient {
    candidates: Value,
    calls: Arc<Mutex<usize>>,
    barrier: Option<Arc<Barrier>>,
}

impl EnvDesignClient {
    fn new(candidates: Value) -> Self {
        Self {
            candidates,
            calls: Arc::new(Mutex::new(0)),
            barrier: None,
        }
    }
}

impl StructuredClient for EnvDesignClient {
    fn cache_identity(&self) -> Option<String> {
        Some("env-design-fixture".into())
    }
    fn model_name(&self) -> &'static str {
        "env-design-fixture"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete(
        &self,
        _request: StructuredRequest,
    ) -> Pin<Box<dyn Future<Output = nekos_inference::Result<ModelOutput<Value>>> + Send + '_>>
    {
        Box::pin(async move {
            *self.calls.lock().unwrap() += 1;
            if let Some(barrier) = &self.barrier {
                barrier.wait().await;
            }
            Ok(output(json!({ "candidates": self.candidates })))
        })
    }
}

#[derive(Clone, Default)]
struct EnvRejectReviewClient {
    audit_calls: Arc<Mutex<usize>>,
}

impl StructuredClient for EnvRejectReviewClient {
    fn model_name(&self) -> &'static str {
        "env-reject-review"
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
            if request.name == "verification" {
                return Ok(output(super::support::review_wire(
                    &request,
                    serde_json::to_value(VerificationResult {
                        passed: true,
                        review: "ok".into(),
                        proposal_rejections: vec![],
                    })?,
                )));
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
                                .find(|p| p["kind"] == "environment")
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
                result.review = "环境提案与已提交事实冲突。".into();
                result.proposal_rejections.push(ProposalRejection {
                    proposal_ref: reference,
                    scope: RejectionScope::CurrentProposal,
                    faulty_premise: "设定为暴雨，但前文已确立当前为室内无窗地下室。".into(),
                    basis: "第 1 轮已提交地下室无窗设定。".into(),
                });
            }
            Ok(output(serde_json::to_value(result)?))
        })
    }
}

#[tokio::test]
async fn environment_entry_triggers_reconciles_and_projects_views_across_sqlite_turns() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&runtime_fixture, &storage, &session).await;

    let mut config = event_prompts(&runtime_fixture);
    crate::typestate::edit_drama(&mut config, |drama| {
        *drama.turn_pressure_mut() = 0.0;
        *drama.minute_cap_mut() = 0.0;
        drama.event_designer_mut().environment.enabled = true;
        drama.event_designer_mut().environment.entry_probability = 1.0;
        drama.event_designer_mut().environment.offbeat_probability = 1.0;
        drama.event_designer_mut().environment.cooldown_turns = 2;
        drama.event_designer_mut().environment.dedup_window = 2;
    });

    let gate = Arc::new(EnvGateClient::first_only("entry"));
    let designer = Arc::new(EnvDesignClient::new(json!([
        {
            "condition": "街口老牌面包车停在门口卸货，喇叭短促响了两声。",
            "sensory_details": ["木箱搬运声隔着玻璃门闷闷传进来。"]
        }
    ])));
    let writer = FakeWriter::successful(2);
    let recorded_inputs = writer.writes.clone();

    let runtime = fixture_runtime(
        storage.clone(),
        writer,
        FakeReviewClient::passing(2),
        config,
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(EndpointClient::default()))
    .fixture_client([PlanningTask::EnvironmentGate], gate)
    .fixture_client([PlanningTask::EnvironmentDesign], designer);

    // Turn T: Entry triggers Offbeat environment proposal.
    runtime
        .run_turn(&session.id, "推开店门", "env-entry-t0")
        .await
        .unwrap();

    let writer_input = recorded_inputs.lock().unwrap()[0].clone();
    let writing_line = writer_input
        .lines()
        .find(|line| line.contains("\"environment_proposal\""))
        .expect("writer input must include environment_proposal");
    let writing_json: Value = serde_json::from_str(writing_line).unwrap();
    let env_prop = &writing_json["environment_proposal"];
    assert_eq!(env_prop["trigger_kind"], "entry");
    assert_eq!(
        env_prop["condition"],
        "街口老牌面包车停在门口卸货，喇叭短促响了两声。"
    );
    assert!(
        env_prop.get("departure_tier").is_none() && env_prop.get("id").is_none(),
        "WritingView environment_proposal must not leak departure_tier or id: {env_prop}"
    );

    let state_t0 = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap();
    let drama_t0 = state_t0.drama.as_ref().unwrap();
    let selected = drama_t0
        .creative
        .selected_environment
        .as_ref()
        .expect("Turn T must commit selected_environment");
    assert_eq!(selected.trigger_kind, EnvironmentTriggerKind::Entry);
    assert_eq!(selected.departure_tier, EnvironmentTier::Offbeat);
    assert!(drama_t0.creative.pending_environment_review.is_some());
    assert_eq!(drama_t0.creative.environment_cooldown_remaining, 0);

    // OptionsWorldView excludes uncommitted selected_environment; RepetitionView includes its reference.
    let options_world = state_t0.options_view(8);
    let options_json = serde_json::to_string(&options_world).unwrap();
    assert!(!options_json.contains(&selected.condition));
    let proposals = proposals::catalog(drama_t0, selected.source_turn);
    let world_inputs = WorldInputs::from_background(BackgroundUpdate {
        target_time: "2026-09-03T12:00:00+09:00".into(),
        foreground: vec!["巧克力".into()],
        visible: vec![],
        updates: vec![],
    });
    let rep_view = RepetitionView {
        writing: world_inputs.writing_view(Some(&state_t0), selected.source_turn),
        proposals: proposals
            .iter()
            .map(proposals::Proposal::reference_view)
            .collect(),
        active_running_gag: None,
    };
    let expected_ref = format!("environment:{}:turn-{}", selected.id, selected.source_turn);
    assert!(
        rep_view
            .pending_opening_references()
            .contains(&expected_ref.as_str())
    );

    // Turn T+1: Events reconciles environment_performed=true, sets cooldown=2, pushes to recent_realized_environments.
    runtime
        .run_turn(&session.id, "", "env-entry-t1")
        .await
        .unwrap();
    let state_t1 = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert!(state_t1.creative.selected_environment.is_none());
    assert!(state_t1.creative.pending_environment_review.is_none());
    assert_eq!(state_t1.creative.environment_cooldown_remaining, 2);
    assert_eq!(state_t1.creative.recent_realized_environments.len(), 1);
    assert_eq!(
        state_t1.creative.recent_realized_environments[0].condition,
        "街口老牌面包车停在门口卸货，喇叭短促响了两声。"
    );
}

#[tokio::test]
async fn environment_empty_candidates_and_cache_replay_idempotency() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&runtime_fixture, &storage, &session).await;

    let mut config = event_prompts(&runtime_fixture);
    crate::typestate::edit_drama(&mut config, |drama| {
        *drama.turn_pressure_mut() = 0.0;
        *drama.minute_cap_mut() = 0.0;
        drama.event_designer_mut().environment.enabled = true;
        drama.event_designer_mut().environment.turn_pressure = 4.0;
        drama.event_designer_mut().environment.minute_cap = 0.0;
        drama.event_designer_mut().environment.probability_divisor = 4.0;
    });

    // 1. MidScene triggers, Design returns [] -> silent fallback does not reset environment_pressure.
    let gate = Arc::new(EnvGateClient::new("mid_scene"));
    let empty_designer = Arc::new(EnvDesignClient::new(json!([])));
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        config.clone(),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(EndpointClient::default()))
    .fixture_client([PlanningTask::EnvironmentGate], gate.clone())
    .fixture_client([PlanningTask::EnvironmentDesign], empty_designer.clone());
    runtime
        .run_turn(&session.id, "继续往前走", "env-empty-mid")
        .await
        .unwrap();
    let after_empty = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert!(after_empty.creative.selected_environment.is_none());
    assert!((after_empty.creative.environment_pressure - 4.0).abs() < f64::EPSILON);

    // 2. Writer fails after EnvironmentDesign succeeds -> retry with same request_id replays prepared cache.
    let populated_designer = Arc::new(EnvDesignClient::new(json!([
        {
            "condition": "广场喷泉正好整点开启，水雾随风飘到长椅边。",
            "sensory_details": ["水声盖过了远处的街市嘈杂。"]
        }
    ])));
    let failing_runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::new(vec![Err(ComponentError::InvalidModelOutput(
            "writer failed".into(),
        )
        .into())]),
        FakeReviewClient::passing(1),
        config.clone(),
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(EndpointClient::default()))
    .fixture_client([PlanningTask::EnvironmentGate], gate.clone())
    .fixture_client(
        [PlanningTask::EnvironmentDesign],
        populated_designer.clone(),
    );
    let gate_before = *gate.calls.lock().unwrap();
    assert!(
        failing_runtime
            .run_turn(&session.id, "在广场边停下", "env-replay-req")
            .await
            .is_err()
    );
    assert_eq!(*gate.calls.lock().unwrap(), gate_before + 1);
    assert_eq!(*populated_designer.calls.lock().unwrap(), 1);

    let retry_runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        config,
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(EndpointClient::default()))
    .fixture_client([PlanningTask::EnvironmentGate], gate.clone())
    .fixture_client(
        [PlanningTask::EnvironmentDesign],
        populated_designer.clone(),
    );
    retry_runtime
        .run_turn(&session.id, "在广场边停下", "env-replay-req")
        .await
        .unwrap();
    // Prepared cache replay skips re-invoking EnvironmentGate and EnvironmentDesign.
    assert_eq!(*gate.calls.lock().unwrap(), gate_before + 1);
    assert_eq!(*populated_designer.calls.lock().unwrap(), 1);
}

#[tokio::test]
async fn environment_proposal_rejection_clears_selected_and_pending_review() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&runtime_fixture, &storage, &session).await;

    let mut config = event_prompts(&runtime_fixture);
    crate::typestate::edit_drama(&mut config, |drama| {
        *drama.turn_pressure_mut() = 0.0;
        *drama.minute_cap_mut() = 0.0;
        drama.event_designer_mut().environment.enabled = true;
        drama.event_designer_mut().environment.entry_probability = 1.0;
    });

    let gate = Arc::new(EnvGateClient::first_only("entry"));
    let designer = Arc::new(EnvDesignClient::new(json!([
        {
            "condition": "窗外突然落下急雨。",
            "sensory_details": ["雨点敲打玻璃窗。"]
        }
    ])));
    let writer = FakeWriter::new(vec![Ok(draft("初稿")), Ok(draft("返修终稿"))]);
    let recorded_inputs = writer.writes.clone();

    let runtime = fixture_runtime(
        storage.clone(),
        writer,
        EnvRejectReviewClient::default(),
        config,
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(EndpointClient::default()))
    .fixture_client([PlanningTask::EnvironmentGate], gate)
    .fixture_client([PlanningTask::EnvironmentDesign], designer);

    runtime
        .run_turn(&session.id, "继续", "env-reject-turn")
        .await
        .unwrap();

    {
        let all_writes = recorded_inputs.lock().unwrap();
        assert_eq!(all_writes.len(), 2);
        assert!(all_writes[0].contains("environment_proposal"));
        assert!(!all_writes[1].contains("environment_proposal"));
    }

    let state = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap()
        .drama
        .unwrap();
    assert!(state.creative.selected_environment.is_none());
    assert!(state.creative.pending_environment_review.is_none());
    assert_eq!(state.creative.proposal_rejections.len(), 1);
}

#[tokio::test]
async fn environment_turn_cancellation_persists_cancelled_attempt_without_committing() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let session = warmup_drama(&runtime_fixture, &storage, &session).await;
    let before = planning_state(&storage, &session.boundary()).await.unwrap();

    let mut config = event_prompts(&runtime_fixture);
    crate::typestate::edit_drama(&mut config, |drama| {
        *drama.turn_pressure_mut() = 0.0;
        *drama.minute_cap_mut() = 0.0;
        drama.event_designer_mut().environment.enabled = true;
        drama.event_designer_mut().environment.entry_probability = 1.0;
    });

    let gate = Arc::new(EnvGateClient::first_only("entry"));
    let barrier = Arc::new(Barrier::new(2));
    let mut designer = EnvDesignClient::new(json!([
        {
            "condition": "清晨街面清冷。",
            "sensory_details": ["远处传来电车声。"]
        }
    ]));
    designer.barrier = Some(barrier.clone());

    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        config,
    )
    .unwrap()
    .with_fixture_recognition(Arc::new(EndpointClient::default()))
    .fixture_client([PlanningTask::EnvironmentGate], gate)
    .fixture_client([PlanningTask::EnvironmentDesign], Arc::new(designer));

    let (tx, rx) = tokio::sync::oneshot::channel();
    let sid = session.id.clone();
    let handle = tokio::spawn(async move {
        runtime
            .run_turn_cancellable(&sid, "推门", "env-cancel-req", &|_| {}, Some(rx))
            .await
    });
    barrier.wait().await;
    let _ = tx.send(());
    let outcome = handle.await.unwrap();
    assert!(outcome.is_err());

    let after = planning_state(&storage, &storage.boundary(&session.id).await.unwrap())
        .await
        .unwrap();
    assert_eq!(after, before);

    let attempts = storage.attempts(&session.id).await.unwrap();
    assert_eq!(attempts.last().unwrap().status, AttemptStatus::Cancelled);
}
