use super::support::{
    FakeReviewClient, FakeWriter, database, draft, isolated_turn_prompts, output,
};
use crate::common::{StartupFixture, TestPlanningClient};
use nekos::components::review::types::{VerificationResult, VerificationResultData};
use nekos::components::sessions::create_session;
use nekos::orchestrator::{Clients, Orchestrator};
use nekos_inference::types::{CacheFuture, ModelOutput, StructuredClient, StructuredRequest};
use nekos_storage::Storage;
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct RepetitionClient {
    response: Value,
    requests: Arc<Mutex<Vec<StructuredRequest>>>,
}
impl StructuredClient for RepetitionClient {
    fn model_name(&self) -> &'static str {
        "independent-repetition-model"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
        Box::pin(async move {
            self.requests.lock().unwrap().push(request);
            Ok(output(self.response.clone()))
        })
    }
}

#[derive(Clone)]
struct Audits {
    inner: FakeReviewClient,
    verifications: Arc<Mutex<Vec<String>>>,
}
impl StructuredClient for Audits {
    fn model_name(&self) -> &'static str {
        "independent-audit-model"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
        if request.name == "verification" {
            self.verifications
                .lock()
                .unwrap()
                .push(request.input.text().into_owned());
        }
        self.inner.complete(request)
    }
}

fn assemble(
    storage: Storage,
    mut config: StartupFixture,
    writer: FakeWriter,
    audits: Audits,
    repetition: Option<RepetitionClient>,
) -> nekos::Result<Orchestrator<FakeWriter, Audits, TestPlanningClient>> {
    config.options.enabled = false;
    let clients = Clients {
        draft: writer.clone(),
        revision: writer,
        audits: config
            .review
            .audits
            .iter()
            .map(|audit| (audit.id.clone(), audits.clone()))
            .collect(),
        verification: audits.clone(),
        revision_continuity: audits,

        expression_tasks: std::collections::BTreeMap::new(),
        repetition: repetition.map(|client| Box::new(client) as Box<dyn StructuredClient>),
        options: None,
        planning: BTreeMap::new(),
    };
    Orchestrator::new(
        storage,
        clients,
        config.workflow.check()?,
        None,
        config.writer.check()?,
        config.revision_writer.check()?,
        config.review.check()?,
        config.options.check()?,
    )
}

fn audits(verifications: Vec<VerificationResult>) -> Audits {
    let inner = FakeReviewClient::passing(2);
    *inner.verification.lock().unwrap() =
        verifications.into_iter().map(Ok).collect::<VecDeque<_>>();
    Audits {
        inner,
        verifications: Arc::default(),
    }
}

fn repetition(response: Value) -> RepetitionClient {
    RepetitionClient {
        response,
        requests: Arc::default(),
    }
}

#[tokio::test]
async fn disabled_repetition_does_not_call_a_bound_client() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::successful(1);
    let draft_requests = writer.writes.clone();
    let client = repetition(Value::Null);
    let requests = client.requests.clone();
    let runtime = assemble(
        storage.clone(),
        isolated_turn_prompts(&runtime_fixture),
        writer,
        audits(vec![]),
        Some(client),
    )
    .unwrap();
    runtime
        .run_turn(&session.id, "继续", "disabled")
        .await
        .unwrap();
    assert!(requests.lock().unwrap().is_empty());
    assert_eq!(draft_requests.lock().unwrap().len(), 1);
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    assert!(
        storage
            .stages(&attempt.id)
            .await
            .unwrap()
            .iter()
            .all(|stage| stage.stage != "repetition")
    );
}

#[tokio::test]
async fn enabled_repetition_requires_its_own_client_before_writing() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let mut config = isolated_turn_prompts(&runtime_fixture);
    config.review.repetition.enabled = true;
    let writer = FakeWriter::successful(1);
    let draft_requests = writer.writes.clone();
    let error = assemble(storage, config, writer, audits(vec![]), None)
        .err()
        .expect("repetition client must be explicitly bound");
    assert!(
        error
            .to_string()
            .contains("repetition requires its own client")
    );
    assert!(draft_requests.lock().unwrap().is_empty());
}

fn clear_result() -> Value {
    serde_json::json!({"feedback":[]})
}

fn repeated_result(fragment: &str) -> Value {
    serde_json::json!({"feedback":[{
        "fragment":fragment,"instruction":"压缩同样的夸奖笑点","actors":["巧克力"],
        "evidence":[{"dimension":"recent","turns":[1]}],
        "planner_refs":[],"preserve":["玩家明确要求以及尚待回应的请求"],
        "editable_scope":"rewrite_realization"
    }]})
}

async fn seed(storage: &Storage, session: &str) {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    crate::common::fixture_runtime(
        storage.clone(),
        FakeWriter::new(vec![Ok(draft("巧克力：主人又夸我啦！"))]),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(&runtime_fixture),
    )
    .unwrap()
    .run_turn(session, "先喝一口茶", "seed")
    .await
    .unwrap();
}

#[tokio::test]
async fn no_findings_calls_repetition_once_without_revision_or_verification() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let mut config = isolated_turn_prompts(&runtime_fixture);
    config.review.repetition.enabled = true;
    let writer = FakeWriter::new(vec![Ok(draft("香草：茶准备好了。"))]);
    let draft_requests = writer.writes.clone();
    let client = repetition(clear_result());
    let requests = client.requests.clone();
    let audits = audits(vec![]);
    let verifications = audits.verifications.clone();
    let runtime = assemble(storage.clone(), config, writer, audits, Some(client)).unwrap();
    let completed = runtime
        .run_turn(&session.id, "继续泡茶", "clear")
        .await
        .unwrap();
    assert_eq!(completed.narrative, "香草：茶准备好了。");
    {
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let raw = requests[0].input.text();
        assert!(!raw.contains("## metadata"));
        assert!(!raw.contains("## history"));
        assert!(raw.starts_with("## current\n\n### turn: 1\n\n"));
        assert!(
            requests[0]
                .logical_context
                .as_ref()
                .unwrap()
                .history
                .is_empty()
        );
    }
    assert_eq!(draft_requests.lock().unwrap().len(), 1);
    assert!(verifications.lock().unwrap().is_empty());
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    let stages = storage.stages(&attempt.id).await.unwrap();
    let repetition = stages
        .iter()
        .filter(|stage| stage.stage == "repetition")
        .collect::<Vec<_>>();
    assert_eq!(repetition.len(), 1);
    assert_eq!(repetition[0].model, "independent-repetition-model");
    assert!(
        stages
            .iter()
            .filter(|stage| stage.stage.starts_with("audit_"))
            .all(|stage| stage.model == "independent-audit-model")
    );
}

#[tokio::test]
async fn soft_repetition_uses_existing_revision_and_is_not_redrawn_after_verification_failure() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    seed(&storage, &session.id).await;
    let fragment = "巧克力：主人又夸我啦！";
    let writer = FakeWriter::new(vec![
        Ok(draft(fragment)),
        Ok(draft("巧克力：主人又夸我啦！她把原本的红茶叫作咖啡。")),
        Ok(draft(fragment)),
    ]);
    let draft_requests = writer.writes.clone();
    let client = repetition(repeated_result(fragment));
    let requests = client.requests.clone();
    let audits = audits(vec![
        VerificationResult::new(VerificationResultData {
            proposal_rejections: vec![],
            passed: false,
            review: "茶仍是红茶，不是咖啡。".into(),
        }),
        VerificationResult::new(VerificationResultData {
            proposal_rejections: vec![],
            passed: true,
            review: "事实正确，重复残留不判失败。".into(),
        }),
    ]);
    let verifications = audits.verifications.clone();
    let mut config = isolated_turn_prompts(&runtime_fixture);
    config.review.repetition.enabled = true;
    let runtime = assemble(storage.clone(), config, writer, audits, Some(client)).unwrap();
    let user_input = "请继续夸巧克力，刚才的请求等我回应。";
    let completed = runtime
        .run_turn(&session.id, user_input, "soft")
        .await
        .unwrap();
    assert_eq!(completed.narrative, fragment);
    let requests = requests.lock().unwrap();
    assert_eq!(
        requests.len(),
        1,
        "repetition must not run after either revision"
    );
    let raw = requests[0].input.text();
    let meta_rest = raw
        .strip_prefix("## metadata\n")
        .expect("repetition metadata section");
    let metadata: Value = serde_json::from_str(meta_rest.lines().next().unwrap()).unwrap();
    assert!(metadata.get("recent_history").is_none());
    assert!(metadata.get("replay_history").is_none());
    assert!(metadata.get("policy").is_none());
    assert!(metadata.get("actors").is_none());
    assert_eq!(metadata["recent_from_turn"], 1);
    assert_eq!(metadata["replay_from_turn"], 1);
    assert!(!raw.contains("## history"));
    let (_, current_section) = raw.split_once("\n\n## current\n\n").unwrap();
    assert_eq!(
        current_section,
        format!("### turn: 2\n\n[user_input]\n{user_input}\n\n[narrative]\n{fragment}")
    );
    assert!(!raw.contains("\"turn_id\""));
    assert!(!raw.contains("\"actors\""));
    assert!(!raw.contains("\"scene\""));
    assert!(!raw.contains("\\n"));
    let logical = requests[0].logical_context.as_ref().unwrap();
    assert_eq!(logical.fixed.len(), 1);
    assert_eq!(logical.history.len(), 1);
    let history_entry_text = logical.history[0].messages[0].parts[0]["text"]
        .as_str()
        .unwrap();
    assert!(history_entry_text.contains("### Turn 1 | 时间："));
    assert!(history_entry_text.contains("先喝一口茶"));
    assert!(history_entry_text.contains("巧克力：主人又夸我啦！"));
    assert_eq!(
        logical.required_from_entry_id.as_deref(),
        Some(logical.history[0].id.as_str())
    );
    assert!(requests[0].instructions.contains("- `recent_window`: 8"));
    assert!(requests[0].instructions.contains("- `focus_window`: 4"));
    assert!(requests[0].instructions.contains("- `replay_window`: 16"));
    assert!(requests[0].instructions.contains("- `actors`: [\"巧克力\""));
    let draft_requests = draft_requests.lock().unwrap();
    assert_eq!(draft_requests.len(), 3);
    assert!(draft_requests[1].contains("## [repetition]"));
    assert!(draft_requests[1].contains("## 重复修正的局部授权"));
    assert!(draft_requests[1].contains("玩家明确要求以及尚待回应的请求"));
    assert!(draft_requests[2].contains("茶仍是红茶，不是咖啡。"));
    let verifications = verifications.lock().unwrap();
    assert_eq!(verifications.len(), 2);
    for input in verifications.iter() {
        let (required, authorized) = input.split_once("## 已授权的软调整").unwrap();
        assert!(!required.contains("压缩同样的夸奖笑点"));
        assert!(authorized.contains("压缩同样的夸奖笑点"));
        assert!(authorized.contains("软约束残留不判失败"));
        assert!(authorized.contains("玩家控制权"));
        assert!(!input.contains("## 重复修正的局部授权"));
    }
}

#[tokio::test]
async fn successful_repetition_diagnostics_survive_an_independent_audit_failure() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let mut config = isolated_turn_prompts(&runtime_fixture);
    config.review.repetition.enabled = true;
    let client = repetition(clear_result());
    let requests = client.requests.clone();
    let audits = audits(vec![]);
    *audits.inner.audits.lock().unwrap().front_mut().unwrap() = Err(
        nekos::components::error::Error::InvalidModelOutput("independent audit failed".into())
            .into(),
    );
    let runtime = assemble(
        storage.clone(),
        config,
        FakeWriter::successful(1),
        audits,
        Some(client),
    )
    .unwrap();
    let error = runtime
        .run_turn(&session.id, "继续", "audit-failure")
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("independent audit failed"));
    assert_eq!(requests.lock().unwrap().len(), 1);
    assert!(storage.history(&session.id).await.unwrap().is_empty());
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    assert_eq!(attempt.status.as_str(), "failed");
    assert!(
        storage
            .stages(&attempt.id)
            .await
            .unwrap()
            .iter()
            .any(|stage| stage.stage == "repetition")
    );
}

#[tokio::test]
async fn invalid_enabled_repetition_result_does_not_commit_the_initial_draft() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let mut config = isolated_turn_prompts(&runtime_fixture);
    config.review.repetition.enabled = true;
    let incomplete = serde_json::json!({});
    let client = repetition(incomplete);
    let requests = client.requests.clone();
    let writer = FakeWriter::successful(1);
    let draft_requests = writer.writes.clone();
    let runtime = assemble(
        storage.clone(),
        config,
        writer,
        audits(vec![]),
        Some(client),
    )
    .unwrap();
    let error = runtime
        .run_turn(&session.id, "继续", "invalid-repetition")
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("feedback"));
    assert_eq!(requests.lock().unwrap().len(), 1);
    assert_eq!(draft_requests.lock().unwrap().len(), 1);
    assert!(storage.history(&session.id).await.unwrap().is_empty());
}
