use super::support::{FakeReviewClient, FakeWriter, database, isolated_turn_prompts};
use crate::common::fixture_runtime;
use nekos::components::error::Error as ComponentError;
use nekos::components::persistence::Error as PersistenceError;
use nekos::components::planning::persistence::planning_state;
use nekos::components::sessions::create_session;
use nekos_storage::Error as StorageError;
use nekos_storage::Storage;

#[tokio::test]
async fn legacy_global_request_id_constraint_is_migrated() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("world.sqlite3");
    {
        let database = tokio_rusqlite::rusqlite::Connection::open(&path).unwrap();
        let schema = include_str!("../fixtures/storage_legacy.sql")
            .replacen(
                "request_id TEXT NOT NULL,",
                "request_id TEXT NOT NULL UNIQUE,",
                1,
            )
            .replace("UNIQUE(session_id, request_id),", "");
        database.execute_batch(&schema).unwrap();
    }
    nekos_storage_migrate::apply(&path).unwrap();
    let storage = Storage::open(&path).await.unwrap();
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
    runtime
        .run_turn(&first_session.id, "first", "shared-request")
        .await
        .unwrap();
    runtime
        .run_turn(&second_session.id, "second", "shared-request")
        .await
        .unwrap();
    assert_eq!(storage.history(&first_session.id).await.unwrap().len(), 1);
    assert_eq!(storage.history(&second_session.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn new_database_uses_current_layout_without_historical_tables() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("new.sqlite3");
    let _storage = Storage::open(&path).await.unwrap();
    let db = tokio_rusqlite::rusqlite::Connection::open(&path).unwrap();
    let found: i64 = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name IN ('scenes', 'activity_planner_steps', 'character_canon', 'director_decisions', 'turn_facet_observations', 'turn_intent_events', 'turn_action_candidates', 'activity_initial_states', 'world_snapshots', 'corrector_threads', 'narrative_outputs', 'writer_caches', 'writer_responses', 'balance_labels', 'schema_migrations', 'narrative_migration_backups', 'writer_response_migration_backups'))",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(found, 0);
    assert!(db.prepare("SELECT * FROM scenes").is_err());
    assert!(
        db.prepare("SELECT provider FROM generation_stages")
            .is_err()
    );
    assert_eq!(
        db.query_row::<i32, _, _>("PRAGMA user_version", [], |row| row.get(0))
            .unwrap(),
        nekos_storage_schema::VERSION
    );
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
    assert!(error.to_string().contains("use a new database path"));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[tokio::test]
async fn existing_v10_snapshots_are_rejected_without_rewriting_them() {
    let (dir, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let db = tokio_rusqlite::rusqlite::Connection::open(dir.path().join("world.sqlite3")).unwrap();
    let legacy = serde_json::json!({"version":1,"background":{"actors":{},"foreground":[]},"drama_v2":nekos::components::planning::drama::DramaState::default(),"drama":null,"activities":[],"draws":[],"events":[],"focus_history":[],"through_time":null,"observed_through_turn_id":null});
    db.execute(
        "UPDATE initial_documents SET payload_json=?1 WHERE session_id=?2 AND kind='nekos.planning'",
        tokio_rusqlite::rusqlite::params![legacy.to_string(), session.id],
    )
    .unwrap();
    assert!(matches!(
        planning_state(&storage, &session.boundary()).await,
        Err(PersistenceError::Component(
            ComponentError::IncompatiblePlanningState
        ))
    ));
    let mut legacy = legacy;
    legacy["background"] = serde_json::Value::Null;
    db.execute(
        "UPDATE initial_documents SET payload_json=?1 WHERE session_id=?2 AND kind='nekos.planning'",
        tokio_rusqlite::rusqlite::params![legacy.to_string(), session.id],
    )
    .unwrap();
    assert!(matches!(
        planning_state(&storage, &session.boundary()).await,
        Err(PersistenceError::Component(
            ComponentError::IncompatiblePlanningState
        ))
    ));
}

#[tokio::test]
async fn runtime_rejects_old_unrecognized_and_newer_layouts_without_modification() {
    let version_two = format!(
        "{}\nPRAGMA user_version=2;",
        include_str!("../fixtures/storage_v3.sql")
    );
    let malformed_current = format!(
        "PRAGMA user_version={}; CREATE TABLE unrelated (value TEXT);",
        nekos_storage_schema::VERSION
    );
    for (name, schema) in [
        ("old", include_str!("../fixtures/storage_legacy.sql")),
        ("version-one", include_str!("../fixtures/storage_v1.sql")),
        ("version-two", version_two.as_str()),
        ("version-three", include_str!("../fixtures/storage_v3.sql")),
        ("version-four", include_str!("../fixtures/storage_v4.sql")),
        ("version-five", include_str!("../fixtures/storage_v5.sql")),
        ("version-six", include_str!("../fixtures/storage_v6.sql")),
        ("unrecognized", "CREATE TABLE unrelated (value TEXT);"),
        ("malformed-current", malformed_current.as_str()),
        (
            "newer",
            "PRAGMA user_version = 100; CREATE TABLE future_layout (value TEXT);",
        ),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(format!("{name}.sqlite3"));
        {
            let db = tokio_rusqlite::rusqlite::Connection::open(&path).unwrap();
            db.execute_batch(schema).unwrap();
        }
        let before = std::fs::read(&path).unwrap();
        let Err(error) = Storage::open(&path).await else {
            panic!("{name} database unexpectedly opened");
        };
        assert!(matches!(error, StorageError::IncompatibleDatabaseSchema(_)));
        if matches!(
            name,
            "old"
                | "version-one"
                | "version-two"
                | "version-three"
                | "version-four"
                | "version-five"
                | "version-six"
        ) {
            assert!(error.to_string().contains("nekos-storage-migrate"));
        }
        assert_eq!(std::fs::read(&path).unwrap(), before, "{name}");
    }
}

#[tokio::test]
async fn runtime_rejects_legacy_wal_database_without_checkpointing_it() {
    use tokio_rusqlite::rusqlite::{Connection, config::DbConfig};

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("legacy.sqlite3");
    let wal_path = directory.path().join("legacy.sqlite3-wal");
    {
        let db = Connection::open(&path).unwrap();
        db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .unwrap();
        db.execute_batch("PRAGMA journal_mode = WAL;").unwrap();
        db.execute_batch(include_str!("../fixtures/storage_legacy.sql"))
            .unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    let wal_before = std::fs::read(&wal_path).unwrap();
    assert!(!wal_before.is_empty());
    let Err(error) = Storage::open(&path).await else {
        panic!("legacy WAL database unexpectedly opened");
    };
    assert!(matches!(error, StorageError::IncompatibleDatabaseSchema(_)));
    assert!(error.to_string().contains("nekos-storage-migrate"));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(std::fs::read(&wal_path).unwrap(), wal_before);
}

#[tokio::test]
async fn v14_implicit_cross_session_is_rejected_by_runtime_then_migrated_to_v15() {
    use nekos_contracts::backend::CacheStrategyKind;
    use tokio_rusqlite::rusqlite::Connection;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("v14-implicit.sqlite3");
    {
        let db = Connection::open(&path).unwrap();
        db.execute_batch(nekos_storage_schema::SQL).unwrap();
        db.pragma_update(None, "user_version", 14).unwrap();
        db.execute_batch(
            r#"INSERT INTO sessions(id, player_character, initial_time)
                 VALUES ('s1', '嘉祥', '2026-10-01T12:00:00Z');
               INSERT INTO session_last_turns(session_id) VALUES ('s1');
               INSERT INTO generation_attempts(id, session_id, request_id, kind, status)
                 VALUES ('att-1', 's1', 'req-1', 'turn', 'completed');
               INSERT INTO generation_stages
                 (attempt_id, stage_index, stage, backend, model, output, usage_json, cache_strategy)
               VALUES
                 ('att-1', 0, 'writer', 'http-legacy', 'm1', 'out0',
                  '{"input_tokens":10,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":5,"visible_output_tokens":5,"reasoning_tokens":0,"total_tokens":15}',
                  'implicit_cross_session'),
                 ('att-1', 1, 'writer', 'codex-app-server', 'm2', 'out1',
                  '{"input_tokens":10,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":5,"visible_output_tokens":5,"reasoning_tokens":0,"total_tokens":15}',
                  'explicit_cross_session'),
                 ('att-1', 2, 'writer', 'claude-code', 'm3', 'out2',
                  '{"input_tokens":10,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":5,"visible_output_tokens":5,"reasoning_tokens":0,"total_tokens":15}',
                  'single_session_only');"#,
        )
        .unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    let Err(error) = Storage::open(&path).await else {
        panic!("v14 database unexpectedly opened in v15 runtime");
    };
    assert!(matches!(error, StorageError::IncompatibleDatabaseSchema(_)));
    assert!(error.to_string().contains("nekos-storage-migrate"));
    assert_eq!(std::fs::read(&path).unwrap(), before);

    nekos_storage_migrate::apply(&path).unwrap();

    let storage = Storage::open(&path).await.unwrap();
    let stages = storage.stages("att-1").await.unwrap();
    assert_eq!(stages.len(), 3);
    assert_eq!(stages[0].cache_strategy, None);
    assert_eq!(
        stages[1].cache_strategy,
        Some(CacheStrategyKind::ExplicitCrossSession)
    );
    assert_eq!(
        stages[2].cache_strategy,
        Some(CacheStrategyKind::SingleSessionOnly)
    );
}
