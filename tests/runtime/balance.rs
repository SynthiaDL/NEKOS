use super::support::{FakeCorrector, FakeWriter, database, draft, output, prompts};
use crate::common::StartupFixture;
use crate::common::{fixture_balance_runtime, fixture_runtime};
use nekos::components::error::Error as ComponentError;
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
    future::Future,
    sync::{Arc, Mutex},
};

/// Specialists pass independently; speech recognition labels "最可爱" as Vanilla's
/// fondness and "快走" as dispatch through its dedicated result contract.
#[derive(Clone, Default)]
struct BalanceCorrector {
    lanes: Arc<Mutex<Vec<String>>>,
    verifications: Arc<Mutex<Vec<String>>>,
}

impl CorrectorClient for BalanceCorrector {
    fn model_name(&self) -> &'static str {
        "balance-test-corrector"
    }
    fn audit_task(
        &self,
        _: AuditTask,
        _: &str,
        _: &str,
        context: &LogicalContext,
    ) -> impl Future<Output = Result<CorrectorOutput<AuditResult>>> + Send {
        self.lanes
            .lock()
            .unwrap()
            .push(context.authority.as_ref().unwrap().lane.clone());
        std::future::ready(Ok(output(AuditResult {
            proposal_rejections: vec![],
            requires_revision: false,
            review: "通过。".into(),
            elapsed_minutes: Some(2),
        })))
    }

    fn verify_context(
        &self,
        _: &str,
        _: &str,
        context: &LogicalContext,
    ) -> impl Future<Output = Result<CorrectorOutput<VerificationResult>>> + Send {
        self.verifications
            .lock()
            .unwrap()
            .push(context.input.text().into_owned());
        std::future::ready(Ok(output(VerificationResult {
            proposal_rejections: vec![],
            passed: true,
            review: "通过。".into(),
        })))
    }
}

#[tokio::test]
async fn balance_revises_frequent_categories_without_positive_relation_signs() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let mut config = prompts();
    let mut balance = nekos::components::balance::config::load_balance(
        std::path::Path::new("."),
        &nekos::components::balance::config::BalanceSettings {
            catalog_file: "prompts/balance.json".into(),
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
    // Relation recognition is independent of category suppression, which still revises
    // the third turn after an earlier dispatch.
    for category in &mut balance.catalog.categories {
        category.limit = 0;
    }
    let version = balance.recognition_fingerprint.clone();
    config.review.balance.policy = Some(balance);
    let writer = FakeWriter::new(vec![
        Ok(draft(
            1,
            "香草：今天天气好。\n巧克力：是呀。\n红豆：大家快走。",
        )),
        Ok(draft(1, "香草：嗯。\n巧克力：好。")),
        Ok(draft(1, "香草：嗯。\n巧克力：好。\n红豆：大家快走。")),
        Ok(draft(
            1,
            "香草：嗯。\n巧克力：好。\n红豆：*先往门口走去*我去开门。",
        )),
    ]);
    let captured_inputs = writer.writes.clone();
    let corrector = BalanceCorrector::default();
    let runtime =
        fixture_balance_runtime(storage.clone(), writer, corrector.clone(), config).unwrap();
    for i in 0..3 {
        runtime
            .run_turn(&session.id, "继续", Some(&format!("balance-{i}")))
            .await
            .unwrap();
    }
    let history = storage.history(&session.id).await.unwrap();
    let ids: Vec<String> = history.iter().map(|t| t.id.clone()).collect();
    let cached = Repository::new(&storage)
        .balance_labels(&version, &ids)
        .await
        .unwrap();
    // Unrevised turns cache the recognized candidate; the revised third turn waits for backfill.
    assert_eq!(cached.len(), 2);
    assert_eq!(cached[&ids[0]][2].categories, vec!["dispatch"]);
    let lanes = corrector.lanes.lock().unwrap().clone();
    assert_eq!(
        lanes
            .iter()
            .filter(|l| l.starts_with("audit:balance_gate"))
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
        captured_inputs[3].contains("balance_frequency")
            && captured_inputs[3].contains("红豆：大家快走。")
    );
    let verifications = corrector.verifications.lock().unwrap().clone();
    assert_eq!(verifications.len(), 1);
    assert!(verifications[0].contains("本轮没有一致性修复要求"));
    assert!(verifications[0].contains("软约束"));
    assert!(verifications[0].contains("runtime 本轮限制人物承担叙事调度"));
    assert!(verifications[0].contains("已授权的软调整（不作落实检查）"));
    assert!(verifications[0].contains("不得要求恢复原本被调整的表现"));
    let narrative = Repository::new(&storage)
        .transcript(&session.id)
        .await
        .unwrap()[2]
        .narrative
        .clone();
    assert!(narrative.contains("我去开门"));
}

#[tokio::test]
async fn balance_repairs_exposing_chocola_without_a_positive_sign() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let mut config = prompts();
    config.review.balance.policy = nekos::components::balance::config::load_balance(
        std::path::Path::new("."),
        &nekos::components::balance::config::BalanceSettings {
            catalog_file: "prompts/balance.json".into(),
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
        Ok(draft(1, "香草：巧克力昨天吃了两份蛋糕。\n巧克力：香草！")),
        Ok(draft(1, "香草：主人别逗巧克力了。\n巧克力：就是嘛！")),
    ]);
    let captured_inputs = writer.writes.clone();
    let corrector = BalanceCorrector::default();
    let runtime =
        fixture_balance_runtime(storage.clone(), writer, corrector.clone(), config).unwrap();
    runtime
        .run_turn(
            &session.id,
            "巧克力，你是不是又吃胖了？",
            Some("expose-repair"),
        )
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
                .any(|l| l.starts_with("audit:balance_gate"))
        );
    }
    let transcript = Repository::new(&storage)
        .transcript(&session.id)
        .await
        .unwrap();
    assert!(transcript[0].narrative.contains("主人别逗巧克力了"));
    assert!(!transcript[0].narrative.contains("昨天吃了两份蛋糕"));
}

#[tokio::test]
async fn balance_never_draws_positive_signs_even_when_relation_is_absent() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let mut config = prompts();
    let mut balance = nekos::components::balance::config::load_balance(
        std::path::Path::new("."),
        &nekos::components::balance::config::BalanceSettings {
            catalog_file: "prompts/balance.json".into(),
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
    balance.catalog.relations.truncate(1);
    config.review.balance.policy = Some(balance);
    let writer = FakeWriter::new(vec![
        Ok(draft(1, "香草：我想喝茶。\n巧克力：好呀。")),
        Ok(draft(1, "香草：我要冰淇淋。\n巧克力：我也要。")),
        Ok(draft(1, "[香草坐在巧克力身边。]\n巧克力：香草也在这里哦。")),
    ]);
    let captured_inputs = writer.writes.clone();
    let corrector = BalanceCorrector::default();
    let runtime =
        fixture_balance_runtime(storage.clone(), writer, corrector.clone(), config).unwrap();
    for i in 0..3 {
        runtime
            .run_turn(&session.id, "继续", Some(&format!("no-sign-{i}")))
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
                .any(|l| l.starts_with("audit:balance_gate"))
        );
    }
    for attempt in storage.attempts(&session.id).await.unwrap() {
        let stages = storage.stages(&attempt.id).await.unwrap();
        assert!(!stages.iter().any(|s| matches!(
            s.stage.as_str(),
            "balance_relation_draw"
                | "balance_gate"
                | "balance_gate_skipped"
                | "writer_draft_signed"
        )));
    }
}

#[derive(Clone, Default)]
struct FailingBalanceAudits(BalanceCorrector);

impl CorrectorClient for FailingBalanceAudits {
    fn model_name(&self) -> &'static str {
        "failing-balance-audits"
    }
    fn audit_task(
        &self,
        _: AuditTask,
        _: &str,
        _: &str,
        _: &LogicalContext,
    ) -> impl Future<Output = Result<CorrectorOutput<AuditResult>>> + Send {
        std::future::ready(Err(ComponentError::InvalidModelOutput(
            "specialist failed".into(),
        )
        .into()))
    }

    async fn verify_context(
        &self,
        instructions: &str,
        question: &str,
        context: &LogicalContext,
    ) -> Result<CorrectorOutput<VerificationResult>> {
        self.0.verify_context(instructions, question, context).await
    }
}

fn balance_diagnostic_prompts() -> StartupFixture {
    let mut config = prompts();
    config.review.balance.policy = nekos::components::balance::config::load_balance(
        std::path::Path::new("."),
        &nekos::components::balance::config::BalanceSettings {
            catalog_file: "prompts/balance.json".into(),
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
async fn failed_writer_preserves_successful_balance_backfill_diagnostics() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeCorrector::passing(1),
        prompts(),
    )
    .unwrap()
    .run_turn(&session.id, "hello", Some("seed"))
    .await
    .unwrap();
    let runtime = fixture_balance_runtime(
        storage.clone(),
        FakeWriter::new(vec![Err(ComponentError::InvalidModelOutput(
            "draft failed".into(),
        )
        .into())]),
        BalanceCorrector::default(),
        balance_diagnostic_prompts(),
    )
    .unwrap();
    assert!(
        runtime
            .run_turn(&session.id, "continue", Some("failed-writer"))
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
        .find(|s| s.stage == "balance_recognition_history")
        .expect("successful sibling must be recorded");
    assert!(backfill.usage.input_tokens > 0);
    assert_eq!(attempt.status.as_str(), "failed");
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn failed_audits_preserve_successful_candidate_balance_diagnostics() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = fixture_balance_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FailingBalanceAudits::default(),
        balance_diagnostic_prompts(),
    )
    .unwrap();
    assert!(
        runtime
            .run_turn(&session.id, "hello", Some("failed-audits"))
            .await
            .is_err()
    );
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    let stages = storage.stages(&attempt.id).await.unwrap();
    let recognized = stages
        .iter()
        .find(|s| s.stage == "balance_recognition")
        .expect("successful candidate recognition must be recorded");
    assert!(recognized.usage.input_tokens > 0);
    assert_eq!(attempt.status.as_str(), "failed");
    assert!(storage.history(&session.id).await.unwrap().is_empty());
}

impl nekos::components::balance::client::BalanceClient for BalanceCorrector {
    fn model_name(&self) -> &str {
        CorrectorClient::model_name(self)
    }
    fn backend_name(&self) -> &'static str {
        CorrectorClient::backend_name(self)
    }
    fn recognize_balance<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        context: &'a LogicalContext,
    ) -> nekos::components::balance::client::RecognitionFuture<
        'a,
        nekos::components::balance::policy::Recognition,
    > {
        Box::pin({
            self.lanes
                .lock()
                .unwrap()
                .push(context.authority.as_ref().unwrap().lane.clone());
            let input = context.input.text();
            let data = input
                .rsplit_once(nekos::components::balance::policy::INPUT_MARKER)
                .unwrap()
                .1;
            let items: Vec<serde_json::Value> = serde_json::from_str(data).unwrap();
            std::future::ready(Ok(output(
                nekos::components::balance::policy::Recognition {
                    items: items
                        .iter()
                        .map(|i| {
                            let line = i["line"].as_str().unwrap();
                            nekos::components::balance::policy::RecognizedItem {
                                id: i["id"].as_str().unwrap().into(),
                                categories: if line.contains("昨天吃了两份蛋糕") {
                                    vec!["vanilla_chocola_expose".into()]
                                } else if line.contains("快走") {
                                    vec!["dispatch".into()]
                                } else {
                                    vec![]
                                },
                                relations: if line.contains("最可爱") {
                                    vec!["vanilla_chocola_fond".into()]
                                } else {
                                    vec![]
                                },
                            }
                        })
                        .collect(),
                },
            )))
        })
    }
}

impl nekos::components::balance::client::BalanceClient for FailingBalanceAudits {
    fn model_name(&self) -> &str {
        CorrectorClient::model_name(self)
    }
    fn backend_name(&self) -> &'static str {
        CorrectorClient::backend_name(self)
    }
    fn recognize_balance<'a>(
        &'a self,
        instructions: &'a str,
        question: &'a str,
        context: &'a LogicalContext,
    ) -> nekos::components::balance::client::RecognitionFuture<
        'a,
        nekos::components::balance::policy::Recognition,
    > {
        Box::pin(async move {
            self.0
                .recognize_balance(instructions, question, context)
                .await
        })
    }
}
