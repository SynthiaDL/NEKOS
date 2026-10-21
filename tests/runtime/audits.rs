use super::support::{
    FakeCorrector, FakeWriter, database, draft, output, prompts, prompts_with_audit_count,
};
use crate::common::fixture_runtime;
use nekos::components::error::Error as ComponentError;
use nekos::inference::Error as InferenceError;
use nekos::{
    Result,
    components::review::{
        client::{AuditTask, CorrectorClient, CorrectorOutput},
        types::{AuditResult, VerificationResult},
    },
    inference::LogicalContext,
    repository::Repository,
};
use std::{
    collections::VecDeque,
    future::Future,
    sync::{Arc, Mutex},
};

#[tokio::test]
async fn passing_continuity_audit_overrides_writer_elapsed_time() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::new(vec![Ok(draft(99, "香草：很快就好。"))]),
        FakeCorrector::passing(1),
        prompts(),
    )
    .unwrap();

    let turn = runtime.run_turn(&session.id, "hello", None).await.unwrap();

    assert_eq!(turn.end_time, "2026-09-03T12:01:00+09:00");
}

#[tokio::test]
async fn every_configured_audit_is_executed_and_recorded() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector {
            audits: Arc::new(Mutex::new(VecDeque::from_iter((0..5).map(|_| {
                Ok(AuditResult {
                    proposal_rejections: Vec::new(),
                    requires_revision: false,
                    review: "通过。".into(),
                    elapsed_minutes: Some(1),
                })
            })))),
            verification: Arc::new(Mutex::new(VecDeque::new())),
        },
        prompts_with_audit_count(5),
    )
    .unwrap();

    runtime.run_turn(&session.id, "hello", None).await.unwrap();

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
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let corrector = FakeCorrector {
        audits: Arc::new(Mutex::new(VecDeque::from([
            Err(ComponentError::InvalidModelOutput("audit failed".into()).into()),
            Ok(AuditResult {
                proposal_rejections: Vec::new(),
                requires_revision: false,
                review: "通过。".into(),
                elapsed_minutes: Some(1),
            }),
            Ok(AuditResult {
                proposal_rejections: Vec::new(),
                requires_revision: false,
                review: "通过。".into(),
                elapsed_minutes: Some(1),
            }),
            Ok(AuditResult {
                proposal_rejections: Vec::new(),
                requires_revision: false,
                review: "通过。".into(),
                elapsed_minutes: Some(1),
            }),
        ]))),
        verification: Arc::new(Mutex::new(VecDeque::new())),
    };
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        corrector,
        prompts(),
    )
    .unwrap();
    assert!(runtime.run_turn(&session.id, "hello", None).await.is_err());
    assert!(storage.history(&session.id).await.unwrap().is_empty());
    let attempts = storage.attempts(&session.id).await.unwrap();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].status.as_str(), "failed");
    assert!(!storage.stages(&attempts[0].id).await.unwrap().is_empty());
}

#[tokio::test]
async fn parallel_audit_failure_keeps_successful_sibling_diagnostics() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let pass = || {
        Ok(AuditResult {
            proposal_rejections: Vec::new(),
            requires_revision: false,
            review: "通过。".into(),
            elapsed_minutes: Some(1),
        })
    };
    let corrector = FakeCorrector {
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
        prompts(),
    )
    .unwrap();
    assert!(runtime.run_turn(&session.id, "hello", None).await.is_err());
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
    impl CorrectorClient for Gated {
        fn model_name(&self) -> &'static str {
            "gated"
        }
        async fn audit_task(
            &self,
            _: AuditTask,
            _: &str,
            _: &str,
            _: &LogicalContext,
        ) -> Result<CorrectorOutput<AuditResult>> {
            if self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                self.release.notified().await;
                return Err(InferenceError::RequestTimeout("slow audit".into()).into());
            }
            Ok(output(AuditResult {
                proposal_rejections: Vec::new(),
                requires_revision: false,
                review: "pass".into(),
                elapsed_minutes: Some(1),
            }))
        }
        fn verify_context(
            &self,
            _: &str,
            _: &str,
            _: &LogicalContext,
        ) -> impl Future<Output = Result<CorrectorOutput<VerificationResult>>> + Send {
            std::future::ready(Err(ComponentError::InvalidModelOutput(
                "unexpected verification".into(),
            )
            .into()))
        }
    }
    let (_dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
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
        prompts(),
    )
    .unwrap();
    let id = session.id.clone();
    let task = tokio::spawn(async move { runtime.run_turn(&id, "hello", None).await });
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
