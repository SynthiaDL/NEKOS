use super::support::{
    FakeCorrector, FakeWriter, database, draft, expression_config, output, prompts,
};
use crate::common::fixture_runtime;
use nekos::inference::types::{CacheFuture, StructuredClient, StructuredRequest};
use nekos::{
    components::review::{
        client::{AuditTask, CorrectorOutput},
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
        requires_revision: true,
        review: "需要修复。".into(),
        elapsed_minutes: Some(4),
    }));
    for _ in 0..3 {
        audits.push_back(Ok(AuditResult {
            proposal_rejections: Vec::new(),
            requires_revision: false,
            review: "通过。".into(),
            elapsed_minutes: Some(1),
        }));
    }
    audits.push_back(Ok(AuditResult {
        proposal_rejections: Vec::new(),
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
    let runtime = fixture_runtime(storage.clone(), writer, corrector, config).unwrap();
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
        requires_revision: true,
        review: "删除职责表达。".into(),
        elapsed_minutes: Some(4),
    }));
    for _ in 0..3 {
        audits.push_back(Ok(AuditResult {
            proposal_rejections: Vec::new(),
            requires_revision: false,
            review: "通过。".into(),
            elapsed_minutes: Some(1),
        }));
    }
    // The rejected first revision now receives its own parallel continuity check.
    audits.push_back(Ok(AuditResult {
        proposal_rejections: Vec::new(),
        requires_revision: false,
        review: "通过。".into(),
        elapsed_minutes: Some(1),
    }));
    audits.push_back(Ok(AuditResult {
        proposal_rejections: Vec::new(),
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
    let runtime = fixture_runtime(storage.clone(), writer, corrector, prompts()).unwrap();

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

impl ParallelRevisionCorrector {
    async fn audit_task(
        &self,
        task: AuditTask,
        context: &LogicalContext,
    ) -> nekos::inference::Result<CorrectorOutput<AuditResult>> {
        let scope = context.authority.as_ref().unwrap();

        let revision = scope.lane == "revision_continuity";
        if revision {
            self.barrier.wait().await;
            if self.continuity_errors {
                return Err(nekos::inference::Error::RequestTimeout(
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
        }))
    }
    async fn verify_context(
        &self,
        _: &LogicalContext,
    ) -> nekos::inference::Result<CorrectorOutput<VerificationResult>> {
        self.barrier.wait().await;
        Ok(output(VerificationResult {
            proposal_rejections: Vec::new(),
            passed: self.verification_passes,
            review: "核查修复结果。".into(),
        }))
    }
}
impl StructuredClient for ParallelRevisionCorrector {
    fn model_name(&self) -> &'static str {
        "parallel-revision-fixture"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete(
        &self,
        request: StructuredRequest,
    ) -> CacheFuture<'_, nekos::inference::types::ModelOutput<serde_json::Value>> {
        Box::pin(async move {
            let context = request.logical_context.as_ref().unwrap();
            let value = if request.schema["properties"].get("passed").is_some() {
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
        let runtime = fixture_runtime(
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

/// Captures the requested task contract independently of the diagnostic lane.
#[derive(Clone, Default)]
struct TypedAuditCorrector {
    tasks: Arc<Mutex<Vec<(nekos::components::review::client::AuditTask, String)>>>,
}

impl TypedAuditCorrector {
    fn audit_task(
        &self,
        task: nekos::components::review::client::AuditTask,
        context: &nekos::inference::LogicalContext,
    ) -> impl Future<Output = nekos::inference::Result<CorrectorOutput<AuditResult>>> + Send {
        let lane = context.authority.as_ref().unwrap().lane.clone();
        self.tasks.lock().unwrap().push((task, lane.clone()));
        let revision = lane == "revision_continuity";
        std::future::ready(Ok(output(AuditResult {
            proposal_rejections: vec![],
            requires_revision: task == nekos::components::review::client::AuditTask::Continuity
                && !revision,
            review: "repair".into(),
            elapsed_minutes: (task == nekos::components::review::client::AuditTask::Continuity)
                .then_some(if revision { 7 } else { 4 }),
        })))
    }

    fn verify_context(
        _: &LogicalContext,
    ) -> impl Future<Output = nekos::inference::Result<CorrectorOutput<VerificationResult>>> + Send
    {
        std::future::ready(Ok(output(VerificationResult {
            proposal_rejections: vec![],
            passed: true,
            review: "accepted".into(),
        })))
    }
}
impl StructuredClient for TypedAuditCorrector {
    fn model_name(&self) -> &'static str {
        "typed-audit"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete(
        &self,
        request: StructuredRequest,
    ) -> CacheFuture<'_, nekos::inference::types::ModelOutput<serde_json::Value>> {
        Box::pin(async move {
            let context = request.logical_context.as_ref().unwrap();
            let value = if request.schema["properties"].get("passed").is_some() {
                Self::verify_context(context)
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

#[tokio::test]
async fn changed_audit_ids_and_order_keep_explicit_semantics_through_revision() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let mut config = prompts();
    config.review.audits[0].id =
        nekos::components::review::AuditId::new("audit-instance-47").unwrap();
    config.review.audits.swap(0, 3);
    let corrector = TypedAuditCorrector::default();
    let tasks = corrector.tasks.clone();
    let writer = FakeWriter::successful(2);
    let runtime = fixture_runtime(storage.clone(), writer, corrector, config).unwrap();
    let turn = runtime
        .run_turn(&session.id, "继续", Some("typed-review"))
        .await
        .unwrap();
    assert_eq!(turn.end_time, "2026-09-03T12:07:00+09:00");
    let tasks = tasks.lock().unwrap();
    assert!(tasks.iter().any(|(task, lane)| *task
        == nekos::components::review::client::AuditTask::Continuity
        && lane == "audit:audit-instance-47"));
    assert!(tasks.iter().any(|(task, lane)| *task
        == nekos::components::review::client::AuditTask::Continuity
        && lane == "revision_continuity"));
}

struct FunctionWriter {
    inner: FakeWriter,
    model: &'static str,
    instructions: Arc<Mutex<Vec<String>>>,
}
impl StructuredClient for FunctionWriter {
    fn model_name(&self) -> &str {
        self.model
    }
    fn backend_name(&self) -> &'static str {
        if self.model == "draft-model" {
            "gemini"
        } else {
            "openrouter"
        }
    }
    fn complete(
        &self,
        request: StructuredRequest,
    ) -> CacheFuture<'_, nekos::inference::types::ModelOutput<serde_json::Value>> {
        Box::pin(async move { Ok(self.complete_native(request).await?.into_completion()) })
    }
    fn complete_native(
        &self,
        request: StructuredRequest,
    ) -> CacheFuture<'_, nekos::inference::types::NativeOutput<serde_json::Value>> {
        self.instructions
            .lock()
            .unwrap()
            .push(request.instructions.clone());
        self.inner.complete_native(request)
    }
}
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "keep setup, execution, and assertions for this complete revision scenario together"
)]
async fn function_clients_keep_revision_prompts_signatures_and_final_model_separate() {
    for (draft_model, revision_model, preserve_signatures) in [
        ("draft-model", "revision-model", true),
        ("same-model", "same-model", false),
    ] {
        let (_dir, storage) = database().await;
        let session = Repository::new(&storage)
            .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
            .await
            .unwrap();
        let draft_writer = FunctionWriter {
            inner: FakeWriter::successful(1),
            model: draft_model,
            instructions: Arc::default(),
        };
        let revision_writer = FunctionWriter {
            inner: FakeWriter::successful(1),
            model: revision_model,
            instructions: Arc::default(),
        };
        let revision_history = revision_writer.inner.histories.clone();
        let revision_instructions = revision_writer.instructions.clone();
        let original = FakeCorrector::passing(1);
        original.audits.lock().unwrap()[0]
            .as_mut()
            .unwrap()
            .requires_revision = true;
        let verify = FakeCorrector::passing(0);
        verify
            .verification
            .lock()
            .unwrap()
            .push_back(Ok(VerificationResult {
                proposal_rejections: vec![],
                passed: true,
                review: "通过".into(),
            }));
        let continuity = FakeCorrector::passing(1);
        let mut p = prompts();
        p.revision_writer.instructions = "revision instructions only".into();
        p.revision_writer.revision_thought_signatures = preserve_signatures;
        let clients = nekos::orchestrator::Clients {
            draft: draft_writer,
            revision: revision_writer,
            audits: p
                .review
                .audits
                .iter()
                .map(|a| {
                    (
                        a.id.clone(),
                        (
                            original.clone(),
                            nekos::components::review::client::AuditFormat::Review,
                        ),
                    )
                })
                .collect(),
            verification: (
                verify.clone(),
                nekos::components::review::client::AuditFormat::Review,
            ),
            revision_continuity: (
                continuity.clone(),
                nekos::components::review::client::AuditFormat::Review,
            ),
            balance: None,
            voice: None,
            planning: std::collections::BTreeMap::<_, crate::common::TestPlanningClient>::new(),
        };
        let runtime = nekos::orchestrator::Orchestrator::new(
            storage.clone(),
            clients,
            p.workflow,
            p.planner,
            p.drama_designer,
            p.writer,
            p.revision_writer,
            p.review,
        )
        .unwrap();
        let turn = runtime.run_turn(&session.id, "继续", None).await.unwrap();
        assert_eq!(
            *revision_instructions.lock().unwrap(),
            vec!["revision instructions only"]
        );
        assert!(
            revision_history.lock().unwrap()[0]
                .iter()
                .flat_map(|m| &m.parts)
                .all(|p| p.get("thoughtSignature").is_none())
        );
        let repo = Repository::new(&storage);
        assert!(
            repo.writer_response(&turn.turn_id, revision_model)
                .await
                .unwrap()
                .is_some()
        );
        assert!(
            repo.writer_response(&turn.turn_id, "unused-model")
                .await
                .unwrap()
                .is_none()
        );
        let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
        let stages = storage.stages(&attempt.id).await.unwrap();
        assert_eq!(
            stages
                .iter()
                .find(|s| s.stage == "writer_draft")
                .unwrap()
                .model,
            draft_model
        );
        assert_eq!(
            stages
                .iter()
                .find(|s| s.stage == "writer_revision")
                .unwrap()
                .model,
            revision_model
        );
        assert_eq!(continuity.audits.lock().unwrap().len(), 5);
        assert!(verify.verification.lock().unwrap().is_empty());
    }
}
