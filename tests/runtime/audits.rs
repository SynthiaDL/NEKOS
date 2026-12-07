use super::support::{
    FakeReviewClient, FakeWriter, database, draft, isolated_turn_prompts,
    isolated_turn_prompts_with_audit_count, output,
};
use crate::common::fixture_runtime;
use nekos::components::error::Error as ComponentError;
use nekos::components::review::types::{AuditResult, AuditResultData};
use nekos::components::sessions::create_session;
use nekos_inference::Error as InferenceError;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

#[tokio::test]
async fn passing_continuity_audit_supplies_committed_story_time() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    for (minutes, expected_time) in [
        (0, "2026-09-03T12:00:00+09:00"),
        (7, "2026-09-03T12:07:00+09:00"),
    ] {
        let corrector = FakeReviewClient::passing(1);
        for audit in corrector.audits.lock().unwrap().iter_mut() {
            audit.as_mut().unwrap().elapsed_minutes = Some(minutes);
        }
        let runtime = fixture_runtime(
            storage.clone(),
            FakeWriter::new(vec![Ok(draft("香草：很快就好。"))]),
            corrector,
            isolated_turn_prompts(&runtime_fixture),
        )
        .unwrap();
        let turn = runtime
            .run_turn(&session.id, "hello", &uuid::Uuid::now_v7().to_string())
            .await
            .unwrap();
        assert_eq!(turn.end_time, expected_time);
        assert_eq!(
            storage
                .history(&session.id)
                .await
                .unwrap()
                .last()
                .unwrap()
                .end_time,
            expected_time
        );
    }
}

#[tokio::test]
async fn every_configured_audit_is_executed_and_recorded() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient {
            audits: Arc::new(Mutex::new(VecDeque::from_iter((0..5).map(|_| {
                Ok(AuditResult::new(AuditResultData {
                    proposal_rejections: Vec::new(),
                    requires_revision: false,
                    review: "通过。".into(),
                    elapsed_minutes: Some(1),
                }))
            })))),
            verification: Arc::new(Mutex::new(VecDeque::new())),
        },
        isolated_turn_prompts_with_audit_count(5, &runtime_fixture),
    )
    .unwrap();

    runtime
        .run_turn(&session.id, "hello", &uuid::Uuid::now_v7().to_string())
        .await
        .unwrap();

    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    let stages = storage.stages(&attempt.id).await.unwrap();
    let audit_stages = stages
        .iter()
        .filter(|stage| stage.stage.starts_with("audit_"))
        .map(|stage| stage.stage.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        audit_stages,
        [
            "audit_audit_0",
            "audit_audit_1",
            "audit_audit_2",
            "audit_audit_3",
            "audit_audit_4",
        ]
    );
}

#[tokio::test]
async fn required_stage_failure_commits_no_gameplay_but_keeps_attempt_diagnostics() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let corrector = FakeReviewClient {
        audits: Arc::new(Mutex::new(VecDeque::from([
            Err(ComponentError::InvalidModelOutput("audit failed".into()).into()),
            Ok(AuditResult::new(AuditResultData {
                proposal_rejections: Vec::new(),
                requires_revision: false,
                review: "通过。".into(),
                elapsed_minutes: Some(1),
            })),
            Ok(AuditResult::new(AuditResultData {
                proposal_rejections: Vec::new(),
                requires_revision: false,
                review: "通过。".into(),
                elapsed_minutes: Some(1),
            })),
            Ok(AuditResult::new(AuditResultData {
                proposal_rejections: Vec::new(),
                requires_revision: false,
                review: "通过。".into(),
                elapsed_minutes: Some(1),
            })),
        ]))),
        verification: Arc::new(Mutex::new(VecDeque::new())),
    };
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        corrector,
        isolated_turn_prompts(&runtime_fixture),
    )
    .unwrap();
    assert!(
        runtime
            .run_turn(&session.id, "hello", &uuid::Uuid::now_v7().to_string())
            .await
            .is_err()
    );
    assert!(storage.history(&session.id).await.unwrap().is_empty());
    let attempts = storage.attempts(&session.id).await.unwrap();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].status.as_str(), "failed");
    assert!(!storage.stages(&attempts[0].id).await.unwrap().is_empty());
}

#[tokio::test]
async fn parallel_audit_failure_keeps_successful_sibling_diagnostics() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let pass = || {
        Ok(AuditResult::new(AuditResultData {
            proposal_rejections: Vec::new(),
            requires_revision: false,
            review: "通过。".into(),
            elapsed_minutes: Some(1),
        }))
    };
    let corrector = FakeReviewClient {
        audits: Arc::new(Mutex::new(VecDeque::from([
            pass(),
            Err(ComponentError::InvalidModelOutput("parallel audit failed".into()).into()),
            pass(),
            pass(),
        ]))),
        verification: Arc::new(Mutex::new(VecDeque::new())),
    };
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        corrector,
        isolated_turn_prompts(&runtime_fixture),
    )
    .unwrap();
    assert!(
        runtime
            .run_turn(&session.id, "hello", &uuid::Uuid::now_v7().to_string())
            .await
            .is_err()
    );
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    assert_eq!(attempt.status.as_str(), "failed");
    let stages = storage.stages(&attempt.id).await.unwrap();
    assert_eq!(stages.len(), 5);
    assert_eq!(
        stages
            .iter()
            .filter(|s| s.stage.ends_with("_error"))
            .count(),
        1
    );
    assert!(storage.history(&session.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn audit_diagnostics_are_saved_before_a_slow_sibling_finishes() {
    #[derive(Clone)]
    struct Gated {
        calls: Arc<std::sync::atomic::AtomicUsize>,
        release: Arc<tokio::sync::Notify>,
    }
    impl nekos_inference::types::StructuredClient for Gated {
        fn model_name(&self) -> &'static str {
            "gated"
        }
        fn backend_name(&self) -> &'static str {
            "fixture"
        }
        fn complete(
            &self,
            request: nekos_inference::types::StructuredRequest,
        ) -> nekos_inference::types::CacheFuture<
            '_,
            nekos_inference::types::ModelOutput<serde_json::Value>,
        > {
            Box::pin(async move {
                if self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                    self.release.notified().await;
                    return Err(InferenceError::RequestTimeout("slow audit".into()));
                }
                Ok(output(super::support::review_wire(
                    &request,
                    serde_json::json!({
                        "proposal_rejections":[],"requires_revision":false,"review":"pass","elapsed_minutes":1
                    }),
                )))
            })
        }
    }
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let release = Arc::new(tokio::sync::Notify::new());
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        Gated {
            calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            release: release.clone(),
        },
        isolated_turn_prompts(&runtime_fixture),
    )
    .unwrap();
    let id = session.id.clone();
    let task = tokio::spawn(async move {
        runtime
            .run_turn(&id, "hello", &uuid::Uuid::now_v7().to_string())
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if let Some(attempt) = storage.attempts(&session.id).await.unwrap().first() {
                let stages = storage.stages(&attempt.id).await.unwrap();
                if stages
                    .iter()
                    .filter(|s| s.stage.starts_with("audit_"))
                    .count()
                    == 3
                {
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert!(!task.is_finished());
    release.notify_one();
    assert!(
        matches!(task.await.unwrap(), Err(ref error) if matches!(error.downcast_ref::<InferenceError>(), Some(InferenceError::RequestTimeout(_))))
    );
    assert!(storage.history(&session.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn concurrent_rejected_audits_retain_each_provider_receipt_once() {
    let fixture = crate::common::RuntimeFixture::new();
    let storage = nekos_storage::Storage::open_in_memory().await.unwrap();
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let corrector = FakeReviewClient {
        audits: Arc::new(Mutex::new(VecDeque::from([
            Err(InferenceError::Incomplete("first failure".into()).into()),
            Err(super::support::rejected_context("first input", 91).into()),
            Err(super::support::rejected_context("second input", 98).into()),
        ]))),
        verification: Arc::default(),
    };
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        corrector,
        isolated_turn_prompts_with_audit_count(3, &fixture),
    )
    .unwrap();
    assert!(
        runtime
            .run_turn_execution(&session.id, "继续", "ctx", &|_| {}, None)
            .await
            .is_err()
    );
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    let stages = storage.stages(&attempt.id).await.unwrap();
    let mut receipts: Vec<_> = stages
        .iter()
        .filter(|s| s.usage.input_tokens >= 90)
        .map(|s| (s.usage.input_tokens, s.input.as_deref()))
        .collect();
    receipts.sort_unstable();
    assert_eq!(
        receipts,
        [(91, Some("first input")), (98, Some("second input"))]
    );
    assert_eq!(
        stages
            .iter()
            .filter(|s| s.stage == "context_limit_exceeded")
            .count(),
        2
    );
    assert!(storage.history(&session.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn committed_turn_returns_its_writer_context_warning() {
    let fixture = crate::common::RuntimeFixture::new();
    let storage = nekos_storage::Storage::open_in_memory().await.unwrap();
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let mut writer = FakeWriter::successful(1);
    writer.warning = Some(nekos_inference::ContextWarning {
        physical_input_tokens: 85,
        context_window: 100,
        warn_tokens: 80,
        error_tokens: 90,
    });
    let engine = fixture_runtime(
        storage.clone(),
        writer,
        FakeReviewClient::passing(1),
        isolated_turn_prompts(&fixture),
    )
    .unwrap();
    let execution = engine
        .run_turn_execution(&session.id, "继续", "warn", &|_| {}, None)
        .await
        .unwrap();
    assert_eq!(execution.context_warnings.len(), 1);
    assert_eq!(execution.context_warnings[0].stage, "writer_draft");
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    assert_eq!(
        storage
            .stages(&attempt.id)
            .await
            .unwrap()
            .iter()
            .filter(|s| s.stage == "context_warning")
            .count(),
        1
    );
}
