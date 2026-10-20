use super::support::{FakeCorrector, FakeWriter, bakery_scene, database, prompts};
use crate::common::fixture_runtime;
use nekos::repository::Repository;

#[tokio::test]
async fn scene_supplies_context_canon_and_time_without_synthetic_turn() {
    let (_directory, storage) = database().await;
    Repository::new(&storage)
        .import_scene(bakery_scene())
        .await
        .unwrap();
    assert!(
        Repository::new(&storage)
            .import_scene(bakery_scene())
            .await
            .is_err()
    );
    let session = Repository::new(&storage)
        .create_session_from_scene("bakery-noon", "嘉祥")
        .await
        .unwrap();
    let context = Repository::new(&storage)
        .load_context(&session.id)
        .await
        .unwrap();
    assert_eq!(context.current_time, "2026-09-03T12:00:00+09:00");
    assert!(context.scene_context.contains("嘉祥回到店里"));
    assert_eq!(context.character_canon, "巧克力很活泼。");
    assert!(context.transcript.is_empty());
}

#[tokio::test]
async fn empty_input_runs_the_normal_writer_corrector_pipeline() {
    let (_directory, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::successful(1);
    let inputs = writer.writes.clone();
    let runtime = fixture_runtime(
        storage.clone(),
        writer,
        FakeCorrector::passing(1),
        prompts(),
    )
    .unwrap();
    runtime
        .run_turn(&session.id, "", Some("continue-turn"))
        .await
        .unwrap();
    assert_eq!(
        storage.history(&session.id).await.unwrap()[0].user_input,
        ""
    );
    assert!(inputs.lock().unwrap()[0].contains("## 本轮用户输入"));
}

#[tokio::test]
async fn session_requires_and_persists_player_character() {
    let (_directory, storage) = database().await;
    assert!(
        Repository::new(&storage)
            .create_session("2026-09-03T12:00:00+09:00", "", "")
            .await
            .is_err()
    );
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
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
