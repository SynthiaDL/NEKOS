use super::support::{FakeReviewClient, FakeWriter, database, draft, isolated_turn_prompts};
use crate::common::fixture_runtime;
use nekos::components::context::persistence::{load_context, search_history};
use nekos::components::sessions::create_session;

#[tokio::test]
async fn fork_excludes_target_turn_and_inherits_boundary() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(2),
        FakeReviewClient::passing(2),
        isolated_turn_prompts(&runtime_fixture),
    )
    .unwrap();
    let first = runtime
        .run_turn(&session.id, "first", "fork-first")
        .await
        .unwrap();
    let second = runtime
        .run_turn(&session.id, "second", "fork-second")
        .await
        .unwrap();
    let fork = storage
        .fork_before(&session.id, &second.turn_id)
        .await
        .unwrap();
    let context = load_context(&storage, &fork.id).await.unwrap();
    assert_eq!(fork.player_character, "嘉祥");
    assert_eq!(fork.last_turn_id.as_deref(), Some(first.turn_id.as_str()));
    assert_eq!(context.transcript.len(), 1);
    assert_eq!(context.current_time, first.end_time);
}

#[tokio::test]
async fn fork_rebuilds_complete_writer_history_without_component_cache_selection() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::new(vec![
        Ok(draft("香草：第一轮。")),
        Ok(draft("香草：第二轮。")),
        Ok(draft("香草：分支轮。")),
    ]);
    let histories = writer.histories.clone();
    let runtime = fixture_runtime(
        storage.clone(),
        writer,
        FakeReviewClient::passing(3),
        isolated_turn_prompts(&runtime_fixture),
    )
    .unwrap();
    let first = runtime
        .run_turn(&session.id, "first", "cache-root-first")
        .await
        .unwrap();
    let second = runtime
        .run_turn(&session.id, "second", "cache-root-second")
        .await
        .unwrap();
    let fork = storage
        .fork_before(&session.id, &second.turn_id)
        .await
        .unwrap();

    assert_eq!(storage.root_session_id(&fork.id).await.unwrap(), session.id);
    runtime
        .run_turn(&fork.id, "forked", "cache-fork-turn")
        .await
        .unwrap();
    assert_eq!(
        load_context(&storage, &fork.id).await.unwrap().transcript[0]
            .turn
            .id,
        first.turn_id
    );
    let histories = histories.lock().unwrap();
    assert_eq!(histories[2].len(), 3);
    assert!(histories[2][2].parts[0].get("thoughtSignature").is_none());
}

#[tokio::test]
async fn history_search_is_confined_to_turn_chain() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(&runtime_fixture),
    )
    .unwrap();
    let empty_boundary = session.boundary();
    let turn = runtime
        .run_turn(
            &session.id,
            "嘉祥拿起钥匙。",
            &uuid::Uuid::now_v7().to_string(),
        )
        .await
        .unwrap();
    assert!(
        search_history(&storage, &empty_boundary, "钥匙")
            .await
            .unwrap()
            .is_empty()
    );
    let current_boundary = storage.boundary(&session.id).await.unwrap();
    assert_eq!(
        search_history(&storage, &current_boundary, "钥匙")
            .await
            .unwrap()
            .len(),
        1
    );
    let fork = storage
        .fork_before(&session.id, &turn.turn_id)
        .await
        .unwrap();
    assert!(
        search_history(&storage, &fork.boundary(), "钥匙")
            .await
            .unwrap()
            .is_empty()
    );
}
