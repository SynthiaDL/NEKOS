use super::support::{
    FakeReviewClient, FakeWriter, bakery_scene, database, draft, isolated_turn_prompts,
};
use crate::common::fixture_runtime;
use nekos::components::context::persistence::load_context;
use nekos::components::scenes::persistence::import_scene;
use nekos::components::sessions::{create_session, create_session_from_scene};

#[tokio::test]
async fn scene_supplies_context_and_time_without_synthetic_turn() {
    let (_directory, storage) = database().await;
    import_scene(&storage, bakery_scene()).await.unwrap();
    assert!(import_scene(&storage, bakery_scene()).await.is_err());
    let session = create_session_from_scene(&storage, "bakery-noon", "嘉祥")
        .await
        .unwrap();
    let context = load_context(&storage, &session.id).await.unwrap();
    assert_eq!(context.current_time, "2026-09-03T12:00:00+09:00");
    assert!(context.scene_context.contains("嘉祥回到店里"));
    assert!(context.transcript.is_empty());
}

#[tokio::test]
async fn empty_input_is_revised_when_the_audit_rejects_the_draft() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::new(vec![Ok(draft("香草：初稿。")), Ok(draft("香草：修订稿。"))]);
    let corrector = FakeReviewClient::passing(1);
    {
        let mut audits = corrector.audits.lock().unwrap();
        let first = audits.front_mut().unwrap().as_mut().unwrap();
        first.requires_revision = true;
        first.review = "修复空输入续写中的错误".into();
    }
    corrector.verification.lock().unwrap().push_back(Ok(
        nekos::components::review::types::VerificationResult {
            passed: true,
            review: "已修复".into(),
            proposal_rejections: vec![],
        },
    ));
    let inputs = writer.writes.clone();
    let runtime = fixture_runtime(
        storage.clone(),
        writer,
        corrector,
        isolated_turn_prompts(&runtime_fixture),
    )
    .unwrap();
    let turn = runtime
        .run_turn(&session.id, "", "continue-turn")
        .await
        .unwrap();
    assert_eq!(
        storage.history(&session.id).await.unwrap()[0].user_input,
        ""
    );
    assert_eq!(turn.narrative, "香草：修订稿。");
    let context = load_context(&storage, &session.id).await.unwrap();
    assert_eq!(context.transcript.len(), 1);
    assert_eq!(context.transcript[0].narrative, "香草：修订稿。");
    let inputs = inputs.lock().unwrap();
    assert_eq!(inputs.len(), 2);
    assert!(inputs[0].contains("## 本轮用户输入"));
    assert!(inputs[1].contains("修复空输入续写中的错误"));
}

#[tokio::test]
async fn session_requires_and_persists_player_character() {
    let (_directory, storage) = database().await;
    assert!(
        create_session(&storage, "2026-09-03T12:00:00+09:00", "")
            .await
            .is_err()
    );
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    assert_eq!(
        storage
            .get_session(&session.id)
            .await
            .unwrap()
            .player_character,
        "嘉祥"
    );
}
