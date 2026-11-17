use super::support::{FakeReviewClient, FakeWriter, database, isolated_turn_prompts};
use crate::common::fixture_runtime;
use nekos::components::sessions::create_session;
use nekos::components::writing::persistence::writer_response;

#[tokio::test]
async fn inline_writer_skips_explicit_cache_and_replays_full_history() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::successful(2).inline();
    let histories = writer.histories.clone();
    let runtime = fixture_runtime(
        storage.clone(),
        writer,
        FakeReviewClient::passing(2),
        isolated_turn_prompts(&runtime_fixture),
    )
    .unwrap();

    runtime
        .run_turn(&session.id, "第一轮", "inline-1")
        .await
        .unwrap();
    runtime
        .run_turn(&session.id, "第二轮", "inline-2")
        .await
        .unwrap();

    {
        let histories = histories.lock().unwrap();
        assert!(!histories[0].is_empty());
        assert_eq!(histories[1].len(), 3);
    }
    let attempts = storage.attempts(&session.id).await.unwrap();
    for attempt in attempts {
        let stages = storage.stages(&attempt.id).await.unwrap();
        assert!(
            stages
                .iter()
                .all(|stage| !stage.stage.starts_with("cache_"))
        );
        assert!(
            stages
                .iter()
                .any(|stage| { stage.stage == "writer_draft" && stage.backend == "openrouter" })
        );
    }
}

#[tokio::test]
async fn committed_signature_is_stripped_from_storage_and_later_history() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::successful(2);
    let histories = writer.histories.clone();
    let runtime = fixture_runtime(
        storage.clone(),
        writer,
        FakeReviewClient::passing(2),
        isolated_turn_prompts(&runtime_fixture),
    )
    .unwrap();

    let first = runtime
        .run_turn(&session.id, "第一轮", "signature-off-1")
        .await
        .unwrap();
    runtime
        .run_turn(&session.id, "第二轮", "signature-off-2")
        .await
        .unwrap();

    let stored = writer_response(&storage, &first.turn_id, "fake-writer")
        .await
        .unwrap()
        .unwrap();
    assert!(stored.parts[0].get("thoughtSignature").is_none());
    let histories = histories.lock().unwrap();
    assert_eq!(histories[1].len(), 3);
    assert!(histories[1][2].parts[0].get("thoughtSignature").is_none());
}

#[tokio::test]
async fn writer_component_context_is_independent_of_explicit_cache_capability() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::successful(2);
    let captured_inputs = writer.writes.clone();
    let histories = writer.histories.clone();
    let runtime = fixture_runtime(
        storage.clone(),
        writer,
        FakeReviewClient::passing(2),
        isolated_turn_prompts(&runtime_fixture),
    )
    .unwrap();

    let turn = runtime
        .run_turn(&session.id, "嘉祥：继续。", "cache-fallback")
        .await
        .unwrap();
    runtime
        .run_turn(&session.id, "嘉祥：再继续。", "cache-fallback-2")
        .await
        .unwrap();

    assert_eq!(turn.narrative, "巧克力：主人，欢迎回来！");
    {
        let inputs = captured_inputs.lock().unwrap();
        assert!(inputs[0].contains("## 本轮用户输入"));
        assert!(!inputs[0].contains("## 已提交对话记录"));
    }
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    let stages = storage.stages(&attempt.id).await.unwrap();
    assert!(
        stages
            .iter()
            .all(|stage| !stage.stage.starts_with("cache_"))
    );
    let histories = histories.lock().unwrap();
    assert!(
        histories[0][0].parts[0]["text"]
            .as_str()
            .unwrap()
            .contains("## 主控人物")
    );
    assert!(
        !histories[1][1].parts[0]["text"]
            .as_str()
            .unwrap()
            .contains("已提交对话记录\n\n（无）")
    );
    assert_eq!(histories[1].len(), 3);
    assert!(histories[1][2].parts[0].get("thoughtSignature").is_none());
}
