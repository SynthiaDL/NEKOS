use nekos::components::context::persistence::load_context;
use nekos::components::writing::persistence::writer_response;
use nekos::storage::Storage;
use std::path::Path;
use tokio_rusqlite::rusqlite::{Connection, params};

const MIGRATION: &str = "narrative-newlines-and-history-v1";
const ORIGINAL: &str = "巧克力：一。\\r\\n香草：二。\\n";
const NATIVE: &str = r#"{"role":"model","parts":[{"text":"old native output"}]}"#;

fn seeded_database(path: &Path, legacy: bool) -> String {
    let db = Connection::open(path).unwrap();
    db.execute_batch(include_str!("fixtures/storage_legacy.sql"))
        .unwrap();
    db.execute_batch("INSERT INTO schema_migrations(name) VALUES ('inference-separation-v1'), ('canonical-scene-layout-v1');
        INSERT INTO sessions(id, player_character, initial_time) VALUES ('session', '嘉祥', '2026-09-03T12:00:00+09:00');
        INSERT INTO session_last_turns(session_id) VALUES ('session');
        INSERT INTO character_canon(session_id, natural_language_text) VALUES ('session', 'canon');").unwrap();
    db.execute(
        "INSERT INTO activity_initial_states VALUES ('session', ?1)",
        [
            serde_json::to_string(&nekos::components::planning::state::PlanningState::default())
                .unwrap(),
        ],
    )
    .unwrap();
    if !legacy {
        db.execute(
            "INSERT INTO schema_migrations(name) VALUES (?1)",
            [MIGRATION],
        )
        .unwrap();
    }
    db.execute("INSERT INTO turns(id, session_id, request_id, turn_sequence, user_input, end_time, usage_json)
        VALUES ('turn', ?1, 'request', 1, 'input', '2026-09-03T12:01:00+09:00', '[]')", ["session"]).unwrap();
    db.execute(
        "UPDATE session_last_turns SET last_turn_id='turn' WHERE session_id=?1",
        ["session"],
    )
    .unwrap();
    db.execute(
        "INSERT INTO narrative_outputs VALUES ('turn', ?1, '[]')",
        [ORIGINAL],
    )
    .unwrap();
    db.execute(
        "INSERT INTO writer_responses VALUES ('turn', 'model', ?1)",
        [NATIVE],
    )
    .unwrap();
    db.execute("INSERT INTO world_snapshots SELECT 'turn', state_json FROM activity_initial_states WHERE session_id=?1", ["session"]).unwrap();
    db.execute("INSERT INTO writer_caches(session_id, model, fingerprint, anchor_turn_id, cache_name, expires_at, cached_tokens)
        VALUES (?1, 'model', 'fingerprint', 'turn', 'cache', '2099-01-01T00:00:00Z', 1)", ["session"]).unwrap();
    db.execute(
        "INSERT INTO activity_planner_steps VALUES ('key', 0, '{}', '{}')",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO corrector_threads(session_id, lane, thread_id, fingerprint, full_context)
        VALUES (?1, 'audit', 'thread', 'fingerprint', 1)",
        ["session"],
    )
    .unwrap();
    "session".into()
}

fn scalar(db: &Connection, sql: &str) -> i64 {
    db.query_row(sql, [], |row| row.get(0)).unwrap()
}
fn narrative(db: &Connection) -> String {
    db.query_row(
        "SELECT natural_language_text FROM narrative_outputs",
        [],
        |row| row.get(0),
    )
    .unwrap()
}

#[tokio::test]
async fn legacy_history_is_backed_up_normalized_and_invalidated_once() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("legacy.sqlite3");
    let session_id = seeded_database(&path, true);
    let db = Connection::open(&path).unwrap();
    let snapshot: String = db
        .query_row("SELECT state_json FROM world_snapshots", [], |r| r.get(0))
        .unwrap();
    nekos_storage_migrate::apply(&path).unwrap();
    let storage = Storage::open(&path).await.unwrap();
    assert_eq!(
        load_context(&storage, &session_id)
            .await
            .unwrap()
            .transcript[0]
            .narrative,
        "巧克力：一。\n香草：二。\n"
    );
    assert!(
        writer_response(&storage, "turn", "model")
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(scalar(&db, "SELECT count(*) FROM writer_caches"), 0);
    assert!(db.prepare("SELECT * FROM activity_planner_steps").is_err());
    assert_eq!(scalar(&db, "SELECT count(*) FROM prepared_results"), 0);
    assert_eq!(scalar(&db, "SELECT sum(active) FROM corrector_threads"), 0);
    let backup: String = db
        .query_row(
            "SELECT original_text FROM narrative_migration_backups WHERE migration_name=?1",
            [MIGRATION],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(backup, ORIGINAL);
    let backup: (String, String) = db
        .query_row(
            "SELECT model, content_json FROM writer_response_migration_backups",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(backup, ("model".into(), NATIVE.into()));
    assert_eq!(
        snapshot,
        db.query_row::<String, _, _>("SELECT state_json FROM world_snapshots", [], |r| r.get(0))
            .unwrap()
    );
    // Later literal text and newly established cache/thread state survive reopening.
    db.execute(
        "UPDATE narrative_outputs SET natural_language_text=?1",
        [ORIGINAL],
    )
    .unwrap();
    db.execute(
        "INSERT INTO writer_responses VALUES ('turn', 'model', ?1)",
        [NATIVE],
    )
    .unwrap();
    db.execute(
        "INSERT INTO prepared_results VALUES ('new', '{}', '{}')",
        [],
    )
    .unwrap();
    db.execute("UPDATE corrector_threads SET active=1", [])
        .unwrap();
    drop(storage);
    nekos_storage_migrate::apply(&path).unwrap();
    let _storage = Storage::open(&path).await.unwrap();
    assert_eq!(narrative(&db), ORIGINAL);
    assert_eq!(scalar(&db, "SELECT count(*) FROM writer_responses"), 1);
    assert_eq!(scalar(&db, "SELECT count(*) FROM prepared_results"), 1);
    assert_eq!(scalar(&db, "SELECT sum(active) FROM corrector_threads"), 1);
    assert_eq!(
        scalar(
            &db,
            "SELECT count(*) FROM schema_migrations WHERE name='narrative-newlines-and-history-v1'"
        ),
        1
    );
}

#[tokio::test]
async fn previously_marked_history_is_not_converted_again() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("fresh.sqlite3");
    seeded_database(&path, false);
    nekos_storage_migrate::apply(&path).unwrap();
    let _storage = Storage::open(&path).await.unwrap();
    let db = Connection::open(&path).unwrap();
    assert_eq!(narrative(&db), ORIGINAL);
    assert_eq!(scalar(&db, "SELECT count(*) FROM writer_responses"), 1);
    assert_eq!(scalar(&db, "SELECT count(*) FROM writer_caches"), 1);
    // The historical text marker preserves the text; layout v2 independently
    // invalidates prepared results because the context no longer includes canon.
    assert!(db.prepare("SELECT * FROM activity_planner_steps").is_err());
    assert_eq!(scalar(&db, "SELECT count(*) FROM prepared_results"), 0);
    assert_eq!(scalar(&db, "SELECT sum(active) FROM corrector_threads"), 1);
    assert_eq!(
        scalar(&db, "SELECT count(*) FROM narrative_migration_backups"),
        0
    );
}

#[tokio::test]
async fn migration_failure_rolls_back_data_backups_invalidation_and_marker() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("failure.sqlite3");
    seeded_database(&path, true);
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TRIGGER fail_invalidation BEFORE DELETE ON writer_caches
        BEGIN SELECT RAISE(ABORT, 'injected migration failure'); END;",
    )
    .unwrap();
    assert!(nekos_storage_migrate::apply(&path).is_err());
    assert_eq!(narrative(&db), ORIGINAL);
    for table in [
        "writer_responses",
        "writer_caches",
        "activity_planner_steps",
    ] {
        assert_eq!(scalar(&db, &format!("SELECT count(*) FROM {table}")), 1);
    }
    assert_eq!(scalar(&db, "SELECT sum(active) FROM corrector_threads"), 1);
    for table in [
        "narrative_migration_backups",
        "writer_response_migration_backups",
    ] {
        assert_eq!(scalar(&db, &format!("SELECT count(*) FROM {table}")), 0);
    }
    db.execute_batch("DROP TRIGGER fail_invalidation;").unwrap();
    nekos_storage_migrate::apply(&path).unwrap();
    let _storage = Storage::open(&path).await.unwrap();
    assert_eq!(narrative(&db), "巧克力：一。\n香草：二。\n");
    assert_eq!(
        db.query_row::<i64, _, _>(
            "SELECT count(*) FROM schema_migrations WHERE name=?1",
            params![MIGRATION],
            |r| r.get(0)
        )
        .unwrap(),
        1
    );
}
