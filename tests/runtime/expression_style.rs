use super::support::{FakeCorrector, FakeWriter, database, draft, prompts};
use crate::common::fixture_runtime;
use nekos::components::sessions::create_session;
use nekos::{
    components::review::types::VerificationResult,
    inference::Result,
    inference::types::{ModelContent, ModelOutput, StructuredClient, StructuredRequest},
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
struct ExpressionStyleCorrector {
    model: &'static str,
    inner: FakeCorrector,
    stable_scopes: Arc<Mutex<Vec<CapturedAudit>>>,
}

impl StructuredClient for ExpressionStyleCorrector {
    fn model_name(&self) -> &str {
        self.model
    }
    fn backend_name(&self) -> &'static str {
        "openai"
    }
    fn complete(
        &self,
        request: StructuredRequest,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<ModelOutput<serde_json::Value>>> + Send + '_>,
    > {
        Box::pin(async move {
            if request.schema["properties"]
                .get("expression_style")
                .is_some()
            {
                return Ok(recognize(&request));
            }
            if request.name == "audit:stable_character" {
                let context = request.logical_context.as_ref().unwrap();
                self.stable_scopes.lock().unwrap().push(CapturedAudit {
                    instructions: request.instructions.clone(),
                    question: request.developer_instructions.clone(),
                    fixed: context.fixed.clone(),
                    kind: context.kind,
                });
            }
            self.inner.complete(request).await
        })
    }
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "keep setup, execution, and assertions for this complete revision scenario together"
)]
async fn expression_style_monitor_revises_repetition_and_keeps_audit_configuration_stable() {
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let mut config = prompts();
    let production = crate::common::load_config(std::path::Path::new("runtime.toml")).unwrap();
    config.review = production.review;
    config.review.repetition.enabled = false;
    config.review.expression_style.writer_model = "fake-writer".into();
    config.review.expression_frequency.policy = None;
    // Force the second draw to reject without relying on a random session ID.
    config
        .review
        .expression_style
        .monitoring
        .as_mut()
        .unwrap()
        .rejection_step = 1.0;
    let writer = FakeWriter::new(vec![
        Ok(draft("香草：机能停止。")),
        Ok(draft("香草：机能停止。")),
        Ok(draft("香草：我想再待一会儿。")),
        Ok(draft("香草：暖和。")),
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
    let audit_client = ExpressionStyleCorrector {
        model: "character-audit-model",
        inner: corrector,
        stable_scopes: stable_scopes.clone(),
    };
    let expression_style_client = Box::new(ExpressionStyleCorrector {
        model: "expression_style-recognition-model",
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
        expression_frequency: None,
        expression_style: Some(expression_style_client),
        repetition: None,
        planning: std::collections::BTreeMap::<_, crate::common::TestPlanningClient>::new(),
    };
    let runtime = nekos::orchestrator::Orchestrator::new(
        storage.clone(),
        clients,
        config.workflow.check().unwrap(),
        crate::common::checked_planning(config.planner, config.drama_designer).unwrap(),
        config.writer.check().unwrap(),
        config.revision_writer.check().unwrap(),
        config.review.check().unwrap(),
    )
    .unwrap();
    for i in 0..3 {
        runtime
            .run_turn(&session.id, "摸摸头", &format!("expression_style-{i}"))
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
    assert!(captured_inputs[2].contains("runtime 本轮拒绝香草的表达规则 technical"));
    assert!(captured_inputs[2].contains("保留已有感受、愿望、请求"));
    let mut decisions = Vec::new();
    for attempt in storage.attempts(&session.id).await.unwrap() {
        let stages = storage.stages(&attempt.id).await.unwrap();
        assert!(!stages.iter().any(|s| s.stage == "expression_draw"));
        assert_eq!(
            stages
                .iter()
                .find(|s| s.stage == "expression_style_recognition")
                .unwrap()
                .model,
            "expression_style-recognition-model"
        );
        assert!(
            stages
                .iter()
                .filter(|s| s.stage.starts_with("audit_"))
                .all(|s| s.model == "character-audit-model")
        );
        let stage = stages
            .iter()
            .find(|s| s.stage == "expression_style_decision")
            .unwrap();
        let value = serde_json::from_str::<serde_json::Value>(&stage.output).unwrap();
        decisions.push(value["rules"][0].clone());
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
        last["assessment"]["history"][1]["detection"]["present"],
        false
    );
}

#[tokio::test]
async fn missing_expression_style_client_is_rejected_before_generating_a_candidate() {
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let mut config = prompts();
    config.review = crate::common::load_config(std::path::Path::new("runtime.toml"))
        .unwrap()
        .review;
    config.review.repetition.enabled = false;
    config.review.expression_frequency.policy = None;
    let error = fixture_runtime(
        storage.clone(),
        FakeWriter::new(vec![Ok(draft("香草：机能停止。"))]),
        FakeCorrector::passing(1),
        config,
    )
    .err()
    .expect("enabled ExpressionStyle requires an independent client");
    assert!(
        error
            .to_string()
            .contains("ExpressionStyle requires its own client")
    );
    assert!(storage.history(&session.id).await.unwrap().is_empty());
}

fn recognize(request: &StructuredRequest) -> ModelOutput<serde_json::Value> {
    use nekos::components::expression_style::policy::{
        Assessment, Detection, HistoricalDetection, RuleAssessment,
    };
    let input = request.input.text();
    let (_, data) = input
        .rsplit_once(nekos::components::expression_style::policy::INPUT_MARKER)
        .expect("expression_style request");
    let value: serde_json::Value = serde_json::from_str(data).unwrap();
    let detect = |text: &str| {
        if text.contains("机能") {
            Detection::Present {
                evidence: text.into(),
            }
        } else {
            Detection::Absent
        }
    };
    let rules = value["rules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|rule| RuleAssessment {
            rule_id: rule["rule"]["id"].as_str().unwrap().into(),
            actor: rule["rule"]["actor"].as_str().unwrap().into(),
            history: rule["history"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| HistoricalDetection {
                    turn: row["turn"].as_u64().unwrap(),
                    utterance: usize::try_from(row["utterance"].as_u64().unwrap()).unwrap(),
                    detection: detect(row["text"].as_str().unwrap()),
                })
                .collect(),
            candidate: detect(rule["candidate"].as_str().unwrap()),
        })
        .collect();
    let assessment = Assessment { rules };
    super::support::output(serde_json::json!({"expression_style": assessment}))
}
