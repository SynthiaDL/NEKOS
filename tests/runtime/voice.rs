use super::support::{FakeCorrector, FakeWriter, database, draft, prompts};
use crate::common::fixture_runtime;
use nekos::{
    Result,
    components::review::{
        client::{AuditTask, CorrectorClient, CorrectorOutput},
        types::{AuditResult, VerificationResult},
    },
    inference::{LogicalContext, types::ModelContent},
    repository::Repository,
};
use std::sync::{Arc, Mutex};

/// Semantic recognition is stubbed here; production classification has its own model call.
#[derive(Clone, PartialEq)]
struct CapturedAudit {
    instructions: String,
    question: String,
    fixed: Vec<ModelContent>,
    kind: nekos::inference::ContextKind,
}

#[derive(Clone)]
struct VoiceCorrector {
    model: &'static str,
    inner: FakeCorrector,
    stable_scopes: Arc<Mutex<Vec<CapturedAudit>>>,
}

impl CorrectorClient for VoiceCorrector {
    fn model_name(&self) -> &'static str {
        self.model
    }
    async fn audit_task(
        &self,
        task: AuditTask,
        instructions: &str,
        question: &str,
        context: &LogicalContext,
    ) -> Result<CorrectorOutput<AuditResult>> {
        let output = self
            .inner
            .audit_task(task, instructions, question, context)
            .await?;
        if task == AuditTask::Character {
            self.stable_scopes.lock().unwrap().push(CapturedAudit {
                instructions: instructions.into(),
                question: question.into(),
                fixed: context.fixed.clone(),
                kind: context.kind,
            });
        }
        Ok(output)
    }

    async fn verify_context(
        &self,
        instructions: &str,
        question: &str,
        context: &LogicalContext,
    ) -> Result<CorrectorOutput<VerificationResult>> {
        self.inner
            .verify_context(instructions, question, context)
            .await
    }
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "keep setup, execution, and assertions for this complete revision scenario together"
)]
async fn voice_monitor_revises_repetition_and_keeps_audit_configuration_stable() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let mut config = prompts();
    let production = crate::common::load_config(std::path::Path::new("runtime.toml")).unwrap();
    assert!(production.writer.expression_styles.is_none());
    config.review = production.review;
    config.review.balance.policy = None;
    // Force the second draw to reject without relying on a random session ID.
    config
        .review
        .voice
        .monitoring
        .as_mut()
        .unwrap()
        .rejection_step = 1.0;
    let writer = FakeWriter::new(vec![
        Ok(draft(1, "香草：机能停止。")),
        Ok(draft(1, "香草：机能停止。")),
        Ok(draft(1, "香草：我想再待一会儿。")),
        Ok(draft(1, "香草：暖和。")),
    ]);
    let captured_inputs = writer.writes.clone();
    let corrector = FakeCorrector::passing(4);
    corrector
        .verification
        .lock()
        .unwrap()
        .push_back(Ok(VerificationResult {
            proposal_rejections: Vec::new(),
            passed: true,
            review: "通过。".into(),
        }));
    let stable_scopes = Arc::new(Mutex::new(Vec::new()));
    let audit_client = VoiceCorrector {
        model: "character-audit-model",
        inner: corrector,
        stable_scopes: stable_scopes.clone(),
    };
    let voice_client = Arc::new(VoiceCorrector {
        model: "voice-recognition-model",
        inner: FakeCorrector::passing(0),
        stable_scopes: Arc::default(),
    });
    let clients = nekos::orchestrator::Clients {
        draft: writer.clone(),
        revision: writer,
        audits: config
            .review
            .audits
            .iter()
            .map(|p| (p.id.clone(), audit_client.clone()))
            .collect(),
        verification: audit_client.clone(),
        revision_continuity: audit_client,
        balance: None,
        voice: Some(voice_client),
        planning: std::collections::BTreeMap::<_, crate::common::TestPlanningClient>::new(),
    };
    let runtime = nekos::orchestrator::Orchestrator::new(
        storage.clone(),
        clients,
        config.workflow,
        config.planner,
        config.drama_designer,
        config.writer,
        config.revision_writer,
        config.review,
    )
    .unwrap();
    for i in 0..3 {
        runtime
            .run_turn(&session.id, "摸摸头", Some(&format!("voice-{i}")))
            .await
            .unwrap();
    }
    let history = storage.history(&session.id).await.unwrap();
    assert_eq!(history.len(), 3);
    let scopes = stable_scopes.lock().unwrap().clone();
    assert_eq!(scopes.len(), 3);
    assert!(scopes.windows(2).all(|pair| pair[0] == pair[1]));
    assert!(scopes.iter().all(|s| !s.question.contains("机能停止。")));
    let captured_inputs = captured_inputs.lock().unwrap().clone();
    assert_eq!(captured_inputs.len(), 4);
    assert!(captured_inputs[2].contains("runtime 本轮拒绝香草的技术腔"));
    assert!(captured_inputs[2].contains("保留已有感受、愿望、请求"));
    let mut decisions = Vec::new();
    for attempt in storage.attempts(&session.id).await.unwrap() {
        let stages = storage.stages(&attempt.id).await.unwrap();
        assert!(!stages.iter().any(|s| s.stage == "expression_draw"));
        assert_eq!(
            stages
                .iter()
                .find(|s| s.stage == "voice_recognition")
                .unwrap()
                .model,
            "voice-recognition-model"
        );
        assert!(
            stages
                .iter()
                .filter(|s| s.stage.starts_with("audit_"))
                .all(|s| s.model == "character-audit-model")
        );
        let stage = stages
            .iter()
            .find(|s| s.stage == "voice_style_decision")
            .unwrap();
        decisions.push(serde_json::from_str::<serde_json::Value>(&stage.output).unwrap());
    }
    assert_eq!(
        decisions
            .iter()
            .filter(|d| d["requires_revision"] == true)
            .count(),
        1
    );
    assert!(decisions.iter().any(|d| d["probability"] == 0.0));
    let last = decisions
        .iter()
        .find(|d| d["assessment"]["history"].as_array().unwrap().len() == 2)
        .unwrap();
    assert_eq!(last["previous_occurrences"], 1);
    assert_eq!(
        last["assessment"]["history"][1]["detection"]["technical"],
        false
    );
}

#[tokio::test]
async fn missing_voice_client_is_rejected_before_generating_a_candidate() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let mut config = prompts();
    config.review = crate::common::load_config(std::path::Path::new("runtime.toml"))
        .unwrap()
        .review;
    config.review.balance.policy = None;
    let error = fixture_runtime(
        storage.clone(),
        FakeWriter::new(vec![Ok(draft(1, "香草：机能停止。"))]),
        FakeCorrector::passing(1),
        config,
    )
    .err()
    .expect("enabled Voice requires an independent client");
    assert!(error.to_string().contains("Voice requires its own client"));
    assert!(storage.history(&session.id).await.unwrap().is_empty());
}

impl nekos::components::voice::client::VoiceClient for VoiceCorrector {
    fn model_name(&self) -> &str {
        CorrectorClient::model_name(self)
    }
    fn backend_name(&self) -> &'static str {
        CorrectorClient::backend_name(self)
    }
    fn recognize_voice<'a>(
        &'a self,
        _instructions: &'a str,
        _question: &'a str,
        context: &'a LogicalContext,
    ) -> nekos::components::voice::client::RecognitionFuture<
        'a,
        nekos::components::voice::policy::Assessment,
    > {
        Box::pin({
            use nekos::components::voice::policy::Assessment;
            use nekos::components::voice::policy::Detection;
            use nekos::components::voice::policy::HistoricalDetection;
            let (_, data) = context
                .input
                .text()
                .rsplit_once(nekos::components::voice::policy::INPUT_MARKER)
                .map(|(prefix, data)| (prefix.to_owned(), data.to_owned()))
                .expect("voice request");
            let value: serde_json::Value = serde_json::from_str(&data).unwrap();
            let detect = |text: &str| {
                if text.contains("机能") {
                    Detection::Present {
                        evidence: text.into(),
                    }
                } else {
                    Detection::Absent
                }
            };
            std::future::ready(Ok(super::support::output(Assessment {
                history: value["history"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| HistoricalDetection {
                        turn: row["turn"].as_u64().unwrap(),
                        utterance: usize::try_from(row["utterance"].as_u64().unwrap()).unwrap(),
                        detection: detect(row["text"].as_str().unwrap()),
                    })
                    .collect(),
                candidate: detect(value["candidate"].as_str().unwrap()),
            })))
        })
    }
}
