use super::support::{
    FakeCorrector, FakeWriter, database, draft, expression_config, output, prompts,
};
use nekos::{
    Error, Result,
    components::review::{
        client::{AuditTask, CorrectorClient, CorrectorOutput},
        types::{AuditResult, VerificationResult},
    },
    inference::LogicalContext,
    orchestrator::Orchestrator,
    repository::Repository,
};
use std::{
    collections::VecDeque,
    future::Future,
    sync::{Arc, Mutex},
};
use tokio::sync::Barrier;

#[tokio::test]
async fn revision_is_written_once_and_verified_before_commit() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::new(vec![
        Ok(draft(1, "香草：初稿。")),
        Ok(draft(2, "香草：修订稿。")),
    ]);
    let write_inputs = writer.writes.clone();
    let histories = writer.histories.clone();
    let mut audits = VecDeque::new();
    audits.push_back(Ok(AuditResult {
        proposal_rejections: Vec::new(),
        voice_style: None,
        requires_revision: true,
        review: "需要修复。".into(),
        elapsed_minutes: Some(4),
    }));
    for _ in 0..3 {
        audits.push_back(Ok(AuditResult {
            proposal_rejections: Vec::new(),
            voice_style: None,
            requires_revision: false,
            review: "通过。".into(),
            elapsed_minutes: Some(1),
        }));
    }
    audits.push_back(Ok(AuditResult {
        proposal_rejections: Vec::new(),
        voice_style: None,
        requires_revision: false,
        review: "通过。".into(),
        elapsed_minutes: Some(7),
    }));
    let corrector = FakeCorrector {
        audits: Arc::new(Mutex::new(audits)),
        verification: Arc::new(Mutex::new(VecDeque::from([Ok(VerificationResult {
            proposal_rejections: Vec::new(),
            passed: true,
            review: "通过。".into(),
        })]))),
    };
    let mut config = prompts();
    config.writer.expression_styles = Some(expression_config());
    let runtime = Orchestrator::new(storage.clone(), writer, corrector, config).unwrap();
    let turn = runtime.run_turn(&session.id, "hello", None).await.unwrap();
    assert_eq!(turn.narrative, "香草：修订稿。");
    assert_eq!(turn.end_time, "2026-09-03T12:07:00+09:00");
    {
        let write_inputs = write_inputs.lock().unwrap();
        assert_eq!(write_inputs.len(), 2);
        assert!(write_inputs[1].contains("## [audit_0]"));
        assert!(write_inputs[1].contains("需要修复。"));
        assert!(!write_inputs[1].contains("## [audit_1]"));
    }
    {
        let histories = histories.lock().unwrap();
        assert_eq!(histories[0].len(), 1);
        assert_eq!(histories[1].len(), 3);
        assert!(
            histories[1][1].parts[0]["text"]
                .as_str()
                .unwrap()
                .contains("## 本轮独立表达签")
        );
        assert_eq!(
            histories[1][2].parts[0]["thoughtSignature"],
            "signature:香草：初稿。"
        );
    }
    let stored = Repository::new(&storage)
        .writer_response(&turn.turn_id, "fake-writer")
        .await
        .unwrap()
        .unwrap();
    assert!(stored.parts[0].get("thoughtSignature").is_none());
    let stages = storage
        .stages(&storage.attempts(&session.id).await.unwrap()[0].id)
        .await
        .unwrap();
    assert_eq!(
        stages
            .iter()
            .filter(|s| s.stage == "expression_draw")
            .count(),
        1
    );
}

#[tokio::test]
async fn failed_verification_gets_another_targeted_revision() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::new(vec![
        Ok(draft(1, "香草：初稿。")),
        Ok(draft(2, "香草：仍有残留。")),
        Ok(draft(3, "香草：最终修订稿。")),
    ]);
    let write_inputs = writer.writes.clone();
    let histories = writer.histories.clone();
    let mut audits = VecDeque::new();
    audits.push_back(Ok(AuditResult {
        proposal_rejections: Vec::new(),
        voice_style: None,
        requires_revision: true,
        review: "删除职责表达。".into(),
        elapsed_minutes: Some(4),
    }));
    for _ in 0..3 {
        audits.push_back(Ok(AuditResult {
            proposal_rejections: Vec::new(),
            voice_style: None,
            requires_revision: false,
            review: "通过。".into(),
            elapsed_minutes: Some(1),
        }));
    }
    // The rejected first revision now receives its own parallel continuity check.
    audits.push_back(Ok(AuditResult {
        proposal_rejections: Vec::new(),
        voice_style: None,
        requires_revision: false,
        review: "通过。".into(),
        elapsed_minutes: Some(1),
    }));
    audits.push_back(Ok(AuditResult {
        proposal_rejections: Vec::new(),
        voice_style: None,
        requires_revision: false,
        review: "通过。".into(),
        elapsed_minutes: Some(9),
    }));
    let corrector = FakeCorrector {
        audits: Arc::new(Mutex::new(audits)),
        verification: Arc::new(Mutex::new(VecDeque::from([
            Ok(VerificationResult {
                proposal_rejections: Vec::new(),
                passed: false,
                review: "仍有一句职责残留。".into(),
            }),
            Ok(VerificationResult {
                proposal_rejections: Vec::new(),
                passed: true,
                review: "通过。".into(),
            }),
        ]))),
    };
    let runtime = Orchestrator::new(storage.clone(), writer, corrector, prompts()).unwrap();

    let turn = runtime.run_turn(&session.id, "hello", None).await.unwrap();

    assert_eq!(turn.narrative, "香草：最终修订稿。");
    assert_eq!(turn.end_time, "2026-09-03T12:09:00+09:00");
    {
        let write_inputs = write_inputs.lock().unwrap();
        assert_eq!(write_inputs.len(), 3);
        assert!(write_inputs[2].contains("## 最新终验残留"));
        assert!(write_inputs[2].contains("仍有一句职责残留。"));
        assert!(write_inputs[2].contains("删除职责表达。"));
    }
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    let stages = storage.stages(&attempt.id).await.unwrap();
    assert!(
        stages
            .iter()
            .any(|stage| stage.stage == "writer_revision_2")
    );
    assert!(stages.iter().any(|stage| stage.stage == "verification_2"));
    assert!(
        stages
            .iter()
            .any(|stage| stage.stage == "revision_continuity_2")
    );
    let histories = histories.lock().unwrap();
    assert_eq!(histories[1].len(), 3);
    assert_eq!(histories[2].len(), 5);
    assert_eq!(
        histories[2][2].parts[0]["thoughtSignature"],
        "signature:香草：初稿。"
    );
    assert_eq!(
        histories[2][4].parts[0]["thoughtSignature"],
        "signature:香草：仍有残留。"
    );
}

#[derive(Clone)]
struct ParallelRevisionCorrector {
    barrier: Arc<Barrier>,
    verification_passes: bool,
    continuity_passes: bool,
    continuity_errors: bool,
}

impl CorrectorClient for ParallelRevisionCorrector {
    fn model_name(&self) -> &'static str {
        "parallel-revision-fixture"
    }
    async fn audit_task(
        &self,
        task: AuditTask,
        _: &str,
        _: &str,
        context: &LogicalContext,
    ) -> Result<CorrectorOutput<AuditResult>> {
        let scope = context.authority.as_ref().unwrap();

        let revision = scope.lane == "audit:continuity_reality";
        if revision {
            self.barrier.wait().await;
            if self.continuity_errors {
                return Err(Error::InvalidModelOutput(
                    "continuity transport failed".into(),
                ));
            }
        }
        Ok(output(AuditResult {
            proposal_rejections: Vec::new(),
            requires_revision: if revision {
                !self.continuity_passes
            } else {
                task == AuditTask::Continuity
            },
            review: "核查本轮状态。".into(),
            elapsed_minutes: Some(if revision { 7 } else { 1 }),
            voice_style: None,
        }))
    }
    async fn verify_context(
        &self,
        _: &str,
        _: &str,
        _: &LogicalContext,
    ) -> Result<CorrectorOutput<VerificationResult>> {
        self.barrier.wait().await;
        Ok(output(VerificationResult {
            proposal_rejections: Vec::new(),
            passed: self.verification_passes,
            review: "核查修复结果。".into(),
        }))
    }
}

#[tokio::test]
async fn revision_checks_run_concurrently_and_both_must_pass_before_commit() {
    for (verification_passes, continuity_passes, continuity_errors) in [
        (true, true, false),
        (false, true, false),
        (true, false, false),
        (true, true, true),
    ] {
        let (_directory, storage) = database().await;
        let session = Repository::new(&storage)
            .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
            .await
            .unwrap();
        let runtime = Orchestrator::new(
            storage.clone(),
            FakeWriter::successful(4),
            ParallelRevisionCorrector {
                barrier: Arc::new(Barrier::new(2)),
                verification_passes,
                continuity_passes,
                continuity_errors,
            },
            prompts(),
        )
        .unwrap();
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            runtime.run_turn(&session.id, "继续", Some("parallel-revision")),
        )
        .await
        .expect("both checks must start without waiting for their sibling");
        if verification_passes && continuity_passes && !continuity_errors {
            let turn = result.unwrap();
            assert_eq!(turn.end_time, "2026-09-03T12:07:00+09:00");
            assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
        } else {
            assert!(result.is_err());
            assert!(storage.history(&session.id).await.unwrap().is_empty());
        }
        let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
        let stages = storage.stages(&attempt.id).await.unwrap();
        assert!(stages.iter().any(|s| s.stage == "verification"));
        if !continuity_errors {
            assert!(stages.iter().any(|s| s.stage == "revision_continuity_1"));
        }
    }
}

/// Captures the explicit task independently of the diagnostic lane.
#[derive(Clone, Default)]
struct TypedAuditCorrector {
    tasks: Arc<Mutex<Vec<(nekos::components::review::client::AuditTask, String)>>>,
}

impl CorrectorClient for TypedAuditCorrector {
    fn model_name(&self) -> &'static str {
        "typed-audit"
    }
    fn audit_task(
        &self,
        task: nekos::components::review::client::AuditTask,
        _: &str,
        _: &str,
        context: &nekos::inference::LogicalContext,
    ) -> impl Future<Output = Result<CorrectorOutput<AuditResult>>> + Send {
        let lane = context.authority.as_ref().unwrap().lane.clone();
        self.tasks.lock().unwrap().push((task, lane.clone()));
        let revision = lane == "audit:continuity_reality";
        std::future::ready(Ok(output(AuditResult {
            proposal_rejections: vec![],
            requires_revision: task == nekos::components::review::client::AuditTask::Continuity
                && !revision,
            review: "repair".into(),
            elapsed_minutes: (task == nekos::components::review::client::AuditTask::Continuity)
                .then_some(if revision { 7 } else { 4 }),
            voice_style: None,
        })))
    }

    fn verify_context(
        &self,
        _: &str,
        _: &str,
        _: &LogicalContext,
    ) -> impl Future<Output = Result<CorrectorOutput<VerificationResult>>> + Send {
        std::future::ready(Ok(output(VerificationResult {
            proposal_rejections: vec![],
            passed: true,
            review: "accepted".into(),
        })))
    }
}

#[tokio::test]
async fn renamed_and_reordered_audits_keep_explicit_semantics_through_revision() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let mut config = prompts();
    config.corrector.audits[0].name = "a display label unrelated to continuity".into();
    config.corrector.audits.swap(0, 3);
    let corrector = TypedAuditCorrector::default();
    let tasks = corrector.tasks.clone();
    let writer = FakeWriter::successful(2);
    let runtime = Orchestrator::new(storage.clone(), writer, corrector, config).unwrap();
    let turn = runtime
        .run_turn(&session.id, "继续", Some("typed-review"))
        .await
        .unwrap();
    assert_eq!(turn.end_time, "2026-09-03T12:07:00+09:00");
    let tasks = tasks.lock().unwrap();
    assert!(tasks.iter().any(|(task, lane)| *task
        == nekos::components::review::client::AuditTask::Continuity
        && lane == "audit:a display label unrelated to continuity"));
    assert!(tasks.iter().any(|(task, lane)| *task
        == nekos::components::review::client::AuditTask::Continuity
        && lane == "audit:continuity_reality"));
}
