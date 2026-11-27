use super::support::{FakeReviewClient, FakeWriter, database, isolated_turn_prompts};
use crate::common::fixture_runtime;
use nekos::components::context::persistence::load_context;
use nekos::components::sessions::create_session;
use nekos_storage::Error as StorageError;
use std::sync::Arc;
use tokio::sync::Barrier;

#[tokio::test]
async fn successful_turn_atomically_commits_with_complete_logical_history() {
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

    let before = runtime.session_snapshot(&session.id).await.unwrap();
    assert!(Arc::ptr_eq(
        &before.story,
        &runtime.session_snapshot(&session.id).await.unwrap().story
    ));
    let first = runtime
        .run_turn(&session.id, "嘉祥：我回来了。", "request-1")
        .await
        .unwrap();
    let second = runtime
        .run_turn(&session.id, "嘉祥：下午好。", "request-2")
        .await
        .unwrap();
    let context = load_context(&storage, &session.id).await.unwrap();

    let snapshot = runtime.session_snapshot(&session.id).await.unwrap();
    assert!(before.story.transcript.is_empty());
    assert_eq!(snapshot.story.transcript, context.transcript);
    assert_eq!(snapshot.story.current_time, context.current_time);
    assert_eq!(snapshot.story.session, context.session);
    assert_eq!(first.end_time, "2026-09-03T12:01:00+09:00");
    assert_eq!(second.end_time, "2026-09-03T12:02:00+09:00");
    assert_eq!(context.transcript.len(), 2);
    let attempts = storage.attempts(&session.id).await.unwrap();
    assert_eq!(
        attempts
            .iter()
            .filter(|a| a.status.as_str() == "completed")
            .count(),
        2
    );
    let stages = storage.stages(&attempts[0].id).await.unwrap();
    let writer_stage = stages
        .iter()
        .find(|stage| stage.stage == "writer_draft")
        .unwrap();
    assert_eq!(writer_stage.duration_ms, 7);
    assert_eq!(writer_stage.request_attempts, 1);
    assert_eq!(writer_stage.retry_wait_ms, 0);
    assert!(!writer_stage.output.contains("thoughtSignature"));
    let histories = histories.lock().unwrap();
    assert_eq!(histories[0].len(), 1);
    assert_eq!(histories[1].len(), 3);
    assert_eq!(histories[1][1].role, "user");
    assert_eq!(histories[1][2].role, "model");
    assert!(histories[1][2].parts[0].get("thoughtSignature").is_none());
}

#[tokio::test]
async fn request_id_is_idempotent_and_committed_once() {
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
    let first = runtime
        .run_turn(&session.id, "hello", "same-request")
        .await
        .unwrap();
    let second = runtime
        .run_turn(&session.id, "ignored", "same-request")
        .await
        .unwrap();
    assert_eq!(first, second);
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn request_id_is_scoped_to_session() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let first_session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let second_session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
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
        .run_turn(&first_session.id, "first", "shared-request")
        .await
        .unwrap();
    let second = runtime
        .run_turn(&second_session.id, "second", "shared-request")
        .await
        .unwrap();

    assert_ne!(first.turn_id, second.turn_id);
    assert_eq!(storage.history(&first_session.id).await.unwrap().len(), 1);
    assert_eq!(storage.history(&second_session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn concurrent_turns_from_same_parent_cannot_both_commit() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let ready = Arc::new(Barrier::new(2));
    let first = fixture_runtime(
        storage.clone(),
        FakeWriter::concurrent(ready.clone()),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(&runtime_fixture),
    )
    .unwrap();
    let second = fixture_runtime(
        storage.clone(),
        FakeWriter::concurrent(ready),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(&runtime_fixture),
    )
    .unwrap();
    let (left, right) = tokio::join!(
        first.run_turn(&session.id, "left", "concurrent-left"),
        second.run_turn(&session.id, "right", "concurrent-right")
    );
    assert_ne!(left.is_ok(), right.is_ok());
    let error = left.err().or_else(|| right.err()).unwrap();
    assert!(matches!(
        error
            .chain()
            .find_map(|cause| cause.downcast_ref::<StorageError>()),
        Some(StorageError::ConcurrentTurnConflict)
    ));
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn concurrent_retries_share_result_and_close_both_attempts() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let ready = Arc::new(Barrier::new(2));
    let first = fixture_runtime(
        storage.clone(),
        FakeWriter::concurrent(ready.clone()),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(&runtime_fixture),
    )
    .unwrap();
    let second = fixture_runtime(
        storage.clone(),
        FakeWriter::concurrent(ready),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(&runtime_fixture),
    )
    .unwrap();

    let (left, right) = tokio::join!(
        first.run_turn(&session.id, "same", "concurrent-retry"),
        second.run_turn(&session.id, "same", "concurrent-retry")
    );
    let left = left.unwrap();
    let right = right.unwrap();

    assert_eq!(left, right);
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
    let attempts = storage.attempts(&session.id).await.unwrap();
    assert_eq!(attempts.len(), 2);
    assert!(
        attempts
            .iter()
            .all(|attempt| attempt.status.as_str() != "running")
    );
    assert_eq!(
        attempts
            .iter()
            .filter(|attempt| attempt.status.as_str() == "duplicate")
            .count(),
        1
    );
}
