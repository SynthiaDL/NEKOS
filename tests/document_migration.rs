use nekos::components::planning::world::WorldState;
use nekos::contracts::persistence::Boundary;
use nekos::contracts::persistence::Document;
use nekos::repository::Repository;
use nekos::storage::Storage;
use serde_json::json;
use tokio_rusqlite::rusqlite::{Connection, params};

#[tokio::test]
async fn v16_business_rows_are_imported_once_without_changing_payloads_or_fork_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy.db");
    let db = legacy_database(&path);
    let session_id = "session";
    let initial = serde_json::to_string(&WorldState::default()).unwrap();
    let later = WorldState {
        through_time: Some("2026-10-01T12:01:00Z".into()),
        ..WorldState::default()
    };
    let snapshot = serde_json::to_string(&later).unwrap();
    let native = json!({"role":"model","parts":[{"text":"native","thoughtSignature":"preserved"}]})
        .to_string();
    seed_legacy(&db, session_id, &initial, &snapshot, &native);
    nekos_storage_migrate::apply(&path).unwrap();
    let storage = Storage::open(&path).await.unwrap();
    let current = storage.get_session(session_id).await.unwrap();
    assert_eq!(
        Repository::new(&storage)
            .world_state(&current)
            .await
            .unwrap(),
        later
    );
    assert_eq!(
        Repository::new(&storage)
            .load_context(session_id)
            .await
            .unwrap()
            .transcript[0]
            .narrative,
        "正文"
    );
    assert_eq!(
        Repository::new(&storage)
            .writer_response("old", "model")
            .await
            .unwrap()
            .unwrap()
            .parts[0]["thoughtSignature"],
        "preserved"
    );
    assert_eq!(
        Repository::new(&storage)
            .balance_labels("definitions", &["old".into()])
            .await
            .unwrap()
            .len(),
        1
    );
    let document = storage
        .document_at(&Boundary::from(&current), "nekos.world")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        document,
        Document::encode("nekos.world", 16, &later).unwrap()
    );
    let fork = Repository::new(&storage)
        .fork_before_validating_world(session_id, "old")
        .await
        .unwrap();
    assert_eq!(
        Repository::new(&storage).world_state(&fork).await.unwrap(),
        WorldState::default()
    );
    drop(storage);
    nekos_storage_migrate::apply(&path).unwrap();
    let reopened = Storage::open(&path).await.unwrap();
    assert_eq!(
        Repository::new(&reopened)
            .world_state(&current)
            .await
            .unwrap(),
        later
    );
    assert_eq!(
        db.query_row::<String, _, _>("SELECT state_json FROM world_snapshots", [], |r| r.get(0))
            .unwrap(),
        snapshot
    );
    assert_eq!(
        db.query_row::<String, _, _>("SELECT content_json FROM writer_responses", [], |r| r
            .get(0))
            .unwrap(),
        native
    );
    assert_eq!(
        db.query_row::<i64, _, _>(
            "SELECT count(*) FROM schema_migrations WHERE name='component-documents-v1'",
            [],
            |r| r.get(0)
        )
        .unwrap(),
        1
    );
}

fn seed_legacy(db: &Connection, session: &str, initial: &str, snapshot: &str, native: &str) {
    db.execute(
        "INSERT INTO activity_initial_states VALUES (?1,?2)",
        params![session, initial],
    )
    .unwrap();
    db.execute("INSERT INTO turns(id,session_id,request_id,turn_sequence,user_input,end_time,usage_json) VALUES ('old',?1,'request',1,'input','2026-10-01T12:01:00Z','[]')",[&session]).unwrap();
    db.execute(
        "UPDATE session_last_turns SET last_turn_id='old' WHERE session_id=?1",
        [&session],
    )
    .unwrap();
    db.execute(
        "INSERT INTO narrative_outputs VALUES ('old','正文','[]')",
        [],
    )
    .unwrap();
    db.execute("INSERT INTO world_snapshots VALUES ('old',?1)", [&snapshot])
        .unwrap();
    db.execute(
        "INSERT INTO writer_responses VALUES ('old','model',?1)",
        [&native],
    )
    .unwrap();
    db.execute(
        "INSERT INTO balance_labels VALUES ('old','definitions','[]')",
        [],
    )
    .unwrap();
}

#[tokio::test]
async fn failed_document_import_rolls_back_payloads_and_marker_then_can_be_retried() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("failed-import.db");
    let db = legacy_database(&path);
    let session_id = "session";
    let world = serde_json::to_string(&WorldState::default()).unwrap();
    let receipt = json!({"role":"model","parts":[{"text":"native"}]}).to_string();
    seed_legacy(&db, session_id, &world, &world, &receipt);
    db.execute_batch("CREATE TRIGGER reject_world_import BEFORE INSERT ON commit_documents WHEN NEW.kind='nekos.world' BEGIN SELECT RAISE(ABORT,'injected import failure'); END;").unwrap();
    assert!(nekos_storage_migrate::apply(&path).is_err());
    assert_eq!(
        db.query_row::<i64, _, _>("SELECT count(*) FROM commit_documents", [], |r| r.get(0))
            .unwrap(),
        0
    );
    assert_eq!(
        db.query_row::<i64, _, _>(
            "SELECT count(*) FROM schema_migrations WHERE name='component-documents-v1'",
            [],
            |r| r.get(0)
        )
        .unwrap(),
        0
    );
    assert_eq!(
        db.query_row::<String, _, _>("SELECT state_json FROM world_snapshots", [], |r| r.get(0))
            .unwrap(),
        world
    );
    db.execute_batch("DROP TRIGGER reject_world_import")
        .unwrap();
    nekos_storage_migrate::apply(&path).unwrap();
    let recovered = Storage::open(&path).await.unwrap();
    assert_eq!(
        Repository::new(&recovered)
            .load_context(session_id)
            .await
            .unwrap()
            .transcript[0]
            .narrative,
        "正文"
    );
    assert_eq!(
        db.query_row::<i64, _, _>("SELECT count(*) FROM commit_documents", [], |r| r.get(0))
            .unwrap(),
        3
    );
}

fn legacy_database(path: &std::path::Path) -> Connection {
    let db = Connection::open(path).unwrap();
    db.execute_batch(include_str!("fixtures/storage_legacy.sql"))
        .unwrap();
    db.execute_batch("INSERT INTO schema_migrations(name) VALUES ('narrative-newlines-and-history-v1'), ('inference-separation-v1'), ('canonical-scene-layout-v1');
        INSERT INTO sessions(id, player_character, initial_time) VALUES ('session', 'player', '2026-10-01T12:00:00Z');
        INSERT INTO session_last_turns(session_id) VALUES ('session');
        INSERT INTO character_canon(session_id, natural_language_text) VALUES ('session', 'canon');").unwrap();
    db
}
