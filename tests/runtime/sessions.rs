use super::support::{FakeCorrector, FakeWriter, bakery_scene, database, prompts};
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
async fn empty_input_runs_the_normal_writer_corrector_pipeline() {
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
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
        .run_turn(&session.id, "", "continue-turn")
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
