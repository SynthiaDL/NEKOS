use super::support::{FakeCorrector, FakeWriter, database, prompts};
use crate::common::fixture_runtime;
use nekos::components::error::Error as ComponentError;
use nekos::repository::Error as RepositoryError;
use nekos::storage::Error as StorageError;
use nekos::{repository::Repository, storage::Storage};

#[tokio::test]
async fn legacy_global_request_id_constraint_is_migrated() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("world.sqlite3");
    {
        let database = tokio_rusqlite::rusqlite::Connection::open(&path).unwrap();
        database
            .execute_batch(
                "CREATE TABLE turns (
                    id TEXT PRIMARY KEY,
                    session_id TEXT NOT NULL REFERENCES sessions(id),
                    parent_turn_id TEXT REFERENCES turns(id),
                    request_id TEXT NOT NULL UNIQUE,
                    turn_sequence INTEGER NOT NULL CHECK (turn_sequence > 0),
                    user_input TEXT NOT NULL,
                    end_time TEXT NOT NULL,
                    usage_json TEXT NOT NULL,
                    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                    UNIQUE(session_id, turn_sequence)
                );",
            )
            .unwrap();
    }
    let storage = Storage::open(&path).await.unwrap();
    let first_session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let second_session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let runtime = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(2),
        FakeCorrector::passing(2),
        prompts(),
    )
    .unwrap();
    runtime
        .run_turn(&first_session.id, "first", Some("shared-request"))
        .await
        .unwrap();
    runtime
        .run_turn(&second_session.id, "second", Some("shared-request"))
        .await
        .unwrap();
    assert_eq!(storage.history(&first_session.id).await.unwrap().len(), 1);
    assert_eq!(storage.history(&second_session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn new_database_omits_removed_director_tables() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("new.sqlite3");
    let _storage = Storage::open(&path).await.unwrap();
    let db = tokio_rusqlite::rusqlite::Connection::open(&path).unwrap();
    let found: i64 = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name IN ('director_decisions', 'turn_facet_observations', 'turn_intent_events', 'turn_action_candidates'))",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(found, 0);
}

#[tokio::test]
async fn legacy_director_database_is_rejected_without_modification() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("legacy.sqlite3");
    {
        let db = tokio_rusqlite::rusqlite::Connection::open(&path).unwrap();
        db.execute("CREATE TABLE director_decisions (id TEXT PRIMARY KEY)", [])
            .unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    let Err(error) = Storage::open(&path).await else {
        panic!("legacy database unexpectedly opened");
    };
    assert!(matches!(error, StorageError::IncompatibleDatabaseSchema(_)));
    assert!(error.to_string().contains("use --database with a new path"));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[tokio::test]
async fn existing_v10_snapshots_are_rejected_without_rewriting_them() {
    let (dir, storage) = database().await;
    let session = Repository::new(&storage)
        .create_session("2026-09-03T12:00:00+09:00", "", "嘉祥")
        .await
        .unwrap();
    let db = tokio_rusqlite::rusqlite::Connection::open(dir.path().join("world.sqlite3")).unwrap();
    let legacy = serde_json::json!({"version":1,"background":{"actors":{},"foreground":[]},"drama_v2":nekos::components::planning::drama::DramaState::default(),"drama":null,"activities":[],"draws":[],"events":[],"focus_history":[],"through_time":null,"observed_through_turn_id":null});
    db.execute(
        "UPDATE initial_documents SET payload_json=?1 WHERE session_id=?2 AND kind='nekos.world'",
        tokio_rusqlite::rusqlite::params![legacy.to_string(), session.id],
    )
    .unwrap();
    assert!(matches!(
        Repository::new(&storage).world_state(&session).await,
        Err(RepositoryError::Component(
            ComponentError::IncompatibleWorldState
        ))
    ));
    let mut legacy = legacy;
    legacy["background"] = serde_json::Value::Null;
    db.execute(
        "UPDATE initial_documents SET payload_json=?1 WHERE session_id=?2 AND kind='nekos.world'",
        tokio_rusqlite::rusqlite::params![legacy.to_string(), session.id],
    )
    .unwrap();
    assert!(matches!(
        Repository::new(&storage).world_state(&session).await,
        Err(RepositoryError::Component(
            ComponentError::IncompatibleWorldState
        ))
    ));
}
