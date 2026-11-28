use super::support::{FakeReviewClient, FakeWriter, database, isolated_turn_prompts};
use crate::common::fixture_runtime;
use nekos::components::context::persistence::load_context;
use nekos::components::sessions::create_session;
use nekos_storage::Error as StorageError;
use std::sync::Arc;
use tokio::sync::Barrier;

#[tokio::test]
async fn foreground_cache_follows_the_active_runtime_bindings() {
    let fixture = crate::common::RuntimeFixture::new();
    let (_dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let make = || {
        fixture_runtime(
            storage.clone(),
            FakeWriter::successful(1),
            FakeReviewClient::passing(1),
            isolated_turn_prompts(&fixture),
        )
        .unwrap()
    };
    let first = make();
    let second = make();
    let mut foreground = first.open_foreground(&session.id).unwrap();
    let original = first.foreground_snapshot(&mut foreground).await.unwrap();
    let replacement = second.foreground_snapshot(&mut foreground).await.unwrap();
    assert!(!Arc::ptr_eq(&original.story, &replacement.story));
    let independent = first.read_foreground_snapshot(&foreground).await.unwrap();
    assert!(!Arc::ptr_eq(&replacement.story, &independent.story));
    assert!(Arc::ptr_eq(
        &replacement.story,
        &second
            .read_foreground_snapshot(&foreground)
            .await
            .unwrap()
            .story
    ));
}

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

    let mut active = runtime.open_foreground(&session.id).unwrap();
    let before = runtime.foreground_snapshot(&mut active).await.unwrap();
    assert!(Arc::ptr_eq(
        &before.story,
        &runtime
            .foreground_snapshot(&mut active)
            .await
            .unwrap()
            .story
    ));
    let detached = runtime.session_snapshot(&session.id).await.unwrap();
    assert!(!Arc::ptr_eq(&before.story, &detached.story));
    assert!(Arc::ptr_eq(
        &before.story,
        &runtime
            .foreground_snapshot(&mut active)
            .await
            .unwrap()
            .story
    ));
    let first = runtime
        .run_turn_in(&mut active, "嘉祥：我回来了。", "request-1", &|_| {}, None)
        .await
        .unwrap()
        .turn;
    let second = runtime
        .run_turn_in(&mut active, "嘉祥：下午好。", "request-2", &|_| {}, None)
        .await
        .unwrap()
        .turn;
    let context = load_context(&storage, &session.id).await.unwrap();

    let snapshot = runtime.foreground_snapshot(&mut active).await.unwrap();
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
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(&runtime_fixture),
    )
    .unwrap();
    let left = first.run_turn(&session.id, "left", "concurrent-left");
    tokio::pin!(left);
    tokio::select! {
        value = &mut left => panic!("writer completed before release: {value:?}"),
        _ = ready.wait() => {}
    }
    let error = second
        .run_turn(&session.id, "right", "concurrent-right")
        .await
        .unwrap_err();
    assert!(matches!(
        error.downcast_ref::<StorageError>(),
        Some(StorageError::SessionBusy(_))
    ));
    left.await.unwrap();
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn retry_after_foreground_release_reuses_the_committed_result() {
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
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(&runtime_fixture),
    )
    .unwrap();

    let left = first.run_turn(&session.id, "same", "concurrent-retry");
    tokio::pin!(left);
    tokio::select! {
        value = &mut left => panic!("writer completed before release: {value:?}"),
        _ = ready.wait() => {}
    }
    assert!(
        second
            .run_turn(&session.id, "same", "concurrent-retry")
            .await
            .unwrap_err()
            .is::<StorageError>()
    );
    let committed = left.await.unwrap();
    let replay = second
        .run_turn(&session.id, "same", "concurrent-retry")
        .await
        .unwrap();
    assert_eq!(committed, replay);
    assert_eq!(storage.history(&session.id).await.unwrap().len(), 1);
    assert_eq!(storage.attempts(&session.id).await.unwrap().len(), 1);
}
