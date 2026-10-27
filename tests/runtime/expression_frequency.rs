use super::support::{FakeCorrector, FakeWriter, database, draft, output, prompts};
use crate::common::StartupFixture;
use crate::common::{fixture_expression_frequency_runtime, fixture_runtime};
use nekos::components::context::persistence::transcript;
use nekos::components::error::Error as ComponentError;
use nekos::components::expression_frequency::persistence::expression_frequency_labels;
use nekos::components::sessions::create_session;
use nekos::{
    inference::Result,
    inference::types::{ModelOutput, StructuredClient, StructuredRequest},
};
use std::sync::{Arc, Mutex};

/// Specialists pass independently; speech recognition labels "快走" as dispatch
/// through its dedicated category-only result contract.
#[derive(Clone, Default)]
struct ExpressionFrequencyCorrector {
    lanes: Arc<Mutex<Vec<String>>>,
    verifications: Arc<Mutex<Vec<String>>>,
}

impl StructuredClient for ExpressionFrequencyCorrector {
    fn model_name(&self) -> &'static str {
        "expression_frequency-test-corrector"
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
                .get("expression_frequency")
                .is_some()
            {
                return Ok(self.recognize(&request));
            }
            if request.schema["properties"].get("passed").is_some() {
                self.verifications
                    .lock()
                    .unwrap()
                    .push(request.input.text().into_owned());
                return Ok(output(
                    serde_json::json!({"proposal_rejections": [], "passed": true, "review": "通过。"}),
                ));
            }
            self.lanes.lock().unwrap().push(
                request
                    .logical_context
                    .as_ref()
                    .unwrap()
                    .authority
                    .as_ref()
                    .unwrap()
                    .lane
                    .clone(),
            );
            let mut value = serde_json::json!({"proposal_rejections": [], "requires_revision": false, "review": "通过。"});
            if request.schema["properties"]
                .get("elapsed_minutes")
                .is_some()
            {
                value["elapsed_minutes"] = 2.into();
            }
            Ok(output(value))
        })
    }
}

#[tokio::test]
async fn expression_frequency_revises_frequent_categories_without_positive_relation_signs() {
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let mut config = prompts();
    let expression_frequency =
        nekos::components::expression_frequency::config::load_expression_frequency(
            std::path::Path::new("."),
            &nekos::components::expression_frequency::config::ExpressionFrequencySettings {
                catalog_file: "prompts/expression_frequency.json".into(),
                min_window: 1,
                rejection_step: 1.0,
                enabled: true,
                window: 8,
                total_window: 32,
                horizon_turns: 12,
            },
        )
        .unwrap()
        .unwrap();
    // Category suppression revises the third turn after an earlier dispatch.
    let (settings, mut catalog) = expression_frequency.into_parts();
    for category in &mut catalog.categories {
        category.limit = 0;
    }
    let expression_frequency =
        nekos::components::expression_frequency::policy::Config::from_catalog(&settings, catalog)
            .unwrap();
    let version = expression_frequency.recognition_fingerprint().to_owned();
    config.review.expression_frequency.policy = Some(expression_frequency);
    let writer = FakeWriter::new(vec![
        Ok(draft(
            "香草：今天天气好。\n巧克力：是呀。\n红豆：大家快走。",
        )),
        Ok(draft("香草：嗯。\n巧克力：好。")),
        Ok(draft("香草：嗯。\n巧克力：好。\n红豆：大家快走。")),
        Ok(draft(
            "香草：嗯。\n巧克力：好。\n红豆：*先往门口走去*我去开门。",
        )),
    ]);
    let captured_inputs = writer.writes.clone();
    let corrector = ExpressionFrequencyCorrector::default();
    let runtime =
        fixture_expression_frequency_runtime(storage.clone(), writer, corrector.clone(), config)
            .unwrap();
    for i in 0..3 {
        runtime
            .run_turn(&session.id, "继续", &format!("expression_frequency-{i}"))
            .await
            .unwrap();
    }
    let history = storage.history(&session.id).await.unwrap();
    let ids: Vec<String> = history.iter().map(|t| t.id.clone()).collect();
    let cached = expression_frequency_labels(&storage, &version, &ids)
        .await
        .unwrap();
    // Unrevised turns cache the recognized candidate; the revised third turn waits for backfill.
    assert_eq!(cached.len(), 2);
    assert_eq!(cached[&ids[0]][2].categories, vec!["dispatch"]);
    let lanes = corrector.lanes.lock().unwrap().clone();
    assert_eq!(
        lanes
            .iter()
            .filter(|l| l.starts_with("audit:expression_frequency_gate"))
            .count(),
        0
    );
    let captured_inputs = captured_inputs.lock().unwrap().clone();
    assert_eq!(captured_inputs.len(), 4);
    assert!(
        captured_inputs
            .iter()
            .all(|w| !w.contains("本轮人物立场签"))
    );
    // The revision still carries the targeted repair and the offending line as evidence.
    assert!(
        captured_inputs[3].contains("expression_frequency_frequency")
            && captured_inputs[3].contains("红豆：大家快走。")
    );
    let verifications = corrector.verifications.lock().unwrap().clone();
    assert_eq!(verifications.len(), 1);
    assert!(verifications[0].contains("本轮没有一致性修复要求"));
    assert!(verifications[0].contains("软约束"));
    assert!(verifications[0].contains("runtime 本轮限制人物承担叙事调度"));
    assert!(verifications[0].contains("已授权的软调整（不作落实检查）"));
    assert!(verifications[0].contains("不得要求恢复原本被调整的表现"));
    let narrative = transcript(&storage, &session.id).await.unwrap()[2]
        .narrative
        .clone();
    assert!(narrative.contains("我去开门"));
}

#[tokio::test]
async fn expression_frequency_repairs_exposing_chocola_without_a_positive_sign() {
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let mut config = prompts();
    config.review.expression_frequency.policy =
        nekos::components::expression_frequency::config::load_expression_frequency(
            std::path::Path::new("."),
            &nekos::components::expression_frequency::config::ExpressionFrequencySettings {
                catalog_file: "prompts/expression_frequency.json".into(),
                enabled: true,
                window: 8,
                min_window: 4,
                total_window: 32,
                rejection_step: 0.25,
                horizon_turns: 12,
            },
        )
        .unwrap();
    let writer = FakeWriter::new(vec![
        Ok(draft("香草：巧克力昨天吃了两份蛋糕。\n巧克力：香草！")),
        Ok(draft("香草：主人别逗巧克力了。\n巧克力：就是嘛！")),
    ]);
    let captured_inputs = writer.writes.clone();
    let corrector = ExpressionFrequencyCorrector::default();
    let runtime =
        fixture_expression_frequency_runtime(storage.clone(), writer, corrector.clone(), config)
            .unwrap();
    runtime
        .run_turn(&session.id, "巧克力，你是不是又吃胖了？", "expose-repair")
        .await
        .unwrap();
    {
        let captured_inputs = captured_inputs.lock().unwrap();
        assert_eq!(captured_inputs.len(), 2);
        assert!(
            captured_inputs
                .iter()
                .all(|w| !w.contains("本轮人物立场签"))
        );
        assert!(captured_inputs[1].contains("巧克力昨天吃了两份蛋糕"));
        assert!(captured_inputs[1].contains("runtime 本轮限制香草揭巧克力的短"));
        assert!(
            !corrector
                .lanes
                .lock()
                .unwrap()
                .iter()
                .any(|l| l.starts_with("audit:expression_frequency_gate"))
        );
    }
    let transcript = transcript(&storage, &session.id).await.unwrap();
    assert!(transcript[0].narrative.contains("主人别逗巧克力了"));
    assert!(!transcript[0].narrative.contains("昨天吃了两份蛋糕"));
}

#[tokio::test]
async fn expression_frequency_never_draws_positive_signs_even_when_relation_is_absent() {
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let mut config = prompts();
    let expression_frequency =
        nekos::components::expression_frequency::config::load_expression_frequency(
            std::path::Path::new("."),
            &nekos::components::expression_frequency::config::ExpressionFrequencySettings {
                catalog_file: "prompts/expression_frequency.json".into(),
                min_window: 1,
                enabled: true,
                window: 8,
                total_window: 32,
                rejection_step: 0.25,
                horizon_turns: 12,
            },
        )
        .unwrap()
        .unwrap();
    config.review.expression_frequency.policy = Some(expression_frequency);
    let writer = FakeWriter::new(vec![
        Ok(draft("香草：我想喝茶。\n巧克力：好呀。")),
        Ok(draft("香草：我要冰淇淋。\n巧克力：我也要。")),
        Ok(draft("[香草坐在巧克力身边。]\n巧克力：香草也在这里哦。")),
    ]);
    let captured_inputs = writer.writes.clone();
    let corrector = ExpressionFrequencyCorrector::default();
    let runtime =
        fixture_expression_frequency_runtime(storage.clone(), writer, corrector.clone(), config)
            .unwrap();
    for i in 0..3 {
        runtime
            .run_turn(&session.id, "继续", &format!("no-sign-{i}"))
            .await
            .unwrap();
    }
    {
        let captured_inputs = captured_inputs.lock().unwrap();
        assert_eq!(captured_inputs.len(), 3);
        assert!(
            captured_inputs
                .iter()
                .all(|w| !w.contains("本轮人物立场签"))
        );
        assert!(
            !corrector
                .lanes
                .lock()
                .unwrap()
                .iter()
                .any(|l| l.starts_with("audit:expression_frequency_gate"))
        );
    }
    for attempt in storage.attempts(&session.id).await.unwrap() {
        let stages = storage.stages(&attempt.id).await.unwrap();
        assert!(!stages.iter().any(|s| matches!(
            s.stage.as_str(),
            "expression_frequency_relation_draw"
                | "expression_frequency_gate"
                | "expression_frequency_gate_skipped"
                | "writer_draft_signed"
        )));
    }
}

#[derive(Clone, Default)]
struct FailingExpressionFrequencyAudits(ExpressionFrequencyCorrector);

impl StructuredClient for FailingExpressionFrequencyAudits {
    fn model_name(&self) -> &'static str {
        "failing-expression_frequency-audits"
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
                .get("requires_revision")
                .is_some()
            {
                return Err(nekos::inference::Error::InvalidModelOutput(
                    "specialist failed".into(),
                ));
            }
            self.0.complete(request).await
        })
    }
}

fn expression_frequency_diagnostic_prompts() -> StartupFixture {
    let mut config = prompts();
    config.review.expression_frequency.policy =
        nekos::components::expression_frequency::config::load_expression_frequency(
            std::path::Path::new("."),
            &nekos::components::expression_frequency::config::ExpressionFrequencySettings {
                catalog_file: "prompts/expression_frequency.json".into(),
                enabled: true,
                window: 8,
                min_window: 4,
                total_window: 32,
                rejection_step: 0.25,
                horizon_turns: 12,
            },
        )
        .unwrap();
    config
}

#[tokio::test]
async fn failed_writer_preserves_successful_expression_frequency_backfill_diagnostics() {
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        prompts(),
    )
    .unwrap()
    .run_turn(&session.id, "hello", "seed")
    .await
    .unwrap();
    let runtime = fixture_expression_frequency_runtime(
        storage.clone(),
        FakeWriter::new(vec![Err(ComponentError::InvalidModelOutput(
            "draft failed".into(),
        )
        .into())]),
        ExpressionFrequencyCorrector::default(),
        expression_frequency_diagnostic_prompts(),
    )
    .unwrap();
    assert!(
        runtime
            .run_turn(&session.id, "continue", "failed-writer")
            .await
            .is_err()
    );
    let attempts = storage.attempts(&session.id).await.unwrap();
    let attempt = attempts
        .iter()
        .find(|a| a.request_id == "failed-writer")
        .unwrap();
    let stages = storage.stages(&attempt.id).await.unwrap();
    let backfill = stages
        .iter()
        .find(|s| s.stage == "expression_frequency_recognition_history")
        .expect("successful sibling must be recorded");
    assert!(backfill.usage.input_tokens > 0);
    assert_eq!(attempt.status.as_str(), "failed");
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn failed_audits_preserve_successful_candidate_expression_frequency_diagnostics() {
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let runtime = fixture_expression_frequency_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FailingExpressionFrequencyAudits::default(),
        expression_frequency_diagnostic_prompts(),
    )
    .unwrap();
    assert!(
        runtime
            .run_turn(&session.id, "hello", "failed-audits")
            .await
            .is_err()
    );
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    let stages = storage.stages(&attempt.id).await.unwrap();
    let recognized = stages
        .iter()
        .find(|s| s.stage == "expression_frequency_recognition")
        .expect("successful candidate recognition must be recorded");
    assert!(recognized.usage.input_tokens > 0);
    assert_eq!(attempt.status.as_str(), "failed");
    assert!(storage.history(&session.id).await.unwrap().is_empty());
}

impl ExpressionFrequencyCorrector {
    fn recognize(&self, request: &StructuredRequest) -> ModelOutput<serde_json::Value> {
        self.lanes.lock().unwrap().push(
            request
                .logical_context
                .as_ref()
                .unwrap()
                .authority
                .as_ref()
                .unwrap()
                .lane
                .clone(),
        );
        let input = request.input.text();
        let data = input
            .rsplit_once(nekos::components::expression_frequency::policy::INPUT_MARKER)
            .unwrap()
            .1;
        let items: Vec<serde_json::Value> = serde_json::from_str(data).unwrap();
        let recognition = nekos::components::expression_frequency::policy::Recognition {
            items: items
                .iter()
                .map(|i| {
                    let line = i["line"].as_str().unwrap();
                    nekos::components::expression_frequency::policy::RecognizedItem {
                        id: i["id"].as_str().unwrap().into(),
                        categories: if line.contains("昨天吃了两份蛋糕") {
                            vec!["vanilla_chocola_expose".into()]
                        } else if line.contains("快走") {
                            vec!["dispatch".into()]
                        } else {
                            vec![]
                        },
                    }
                })
                .collect(),
        };
        output(serde_json::json!({"expression_frequency": recognition}))
    }
}

#[tokio::test]
async fn category_only_cache_ignores_legacy_relation_labels_and_round_trips() {
    use nekos::components::expression_frequency::{
        persistence::save_expression_frequency_labels, policy::Label,
    };
    use nekos::contracts::persistence::Document;
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        prompts(),
    )
    .unwrap();
    let turn = runtime
        .run_turn(&session.id, "继续", "legacy-frequency-cache")
        .await
        .unwrap();
    let production = crate::common::load_config(std::path::Path::new("runtime.toml")).unwrap();
    let policy = production
        .review
        .expression_frequency
        .policy
        .as_ref()
        .unwrap();
    let version = policy.recognition_fingerprint();
    assert!(version.starts_with("balance-v3:"));
    let legacy_version = version.replacen("balance-v3:", "balance-v2:", 1);
    let old = serde_json::json!([{"index":0,"speaker":"香草","categories":[],"relations":["vanilla_chocola_fond"]}]);
    assert!(serde_json::from_value::<Vec<Label>>(old.clone()).is_err());
    let legacy = std::collections::BTreeMap::from([(
        turn.turn_id.clone(),
        Document::encode("nekos.balance", 1, &old).unwrap(),
    )]);
    storage
        .cache_documents(&format!("nekos.balance/{legacy_version}"), &legacy)
        .await
        .unwrap();
    let ids = vec![turn.turn_id.clone()];
    assert!(
        expression_frequency_labels(&storage, version, &ids)
            .await
            .unwrap()
            .is_empty()
    );
    let labels = std::collections::BTreeMap::from([(
        turn.turn_id,
        vec![Label {
            index: 0,
            speaker: "香草".into(),
            categories: vec![],
        }],
    )]);
    save_expression_frequency_labels(&storage, version, &labels)
        .await
        .unwrap();
    assert_eq!(
        expression_frequency_labels(&storage, version, &ids)
            .await
            .unwrap(),
        labels
    );
    assert_eq!(
        storage
            .cached_documents(&format!("nekos.balance/{legacy_version}"), &ids)
            .await
            .unwrap()
            .len(),
        1
    );
}
