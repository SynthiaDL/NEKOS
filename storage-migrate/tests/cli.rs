use std::path::Path;
use std::process::Command;

use nekos_storage_migrate::{DatabaseState, apply, check};
use nekos_storage_schema::{SQL, VERSION, rusqlite::Connection};

fn backup_paths(directory: &Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            let name = path.to_string_lossy();
            name.contains(".pre-migration-") && name.ends_with(".sqlite3")
        })
        .collect()
}

#[test]
fn missing_database_is_never_created() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("missing.sqlite3");
    assert!(check(&path).is_err());
    assert!(apply(&path).is_err());
    let output = Command::new(env!("CARGO_BIN_EXE_nekos-storage-migrate"))
        .args(["check", "--database"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!path.exists());
    assert!(backup_paths(directory.path()).is_empty());
}

#[test]
fn rejected_databases_and_readonly_check_leave_bytes_unchanged() {
    let directory = tempfile::tempdir().unwrap();
    for (name, sql, expected) in [
        ("empty", "", DatabaseState::Empty),
        (
            "unknown",
            "CREATE TABLE unrelated(value TEXT)",
            DatabaseState::Unrecognized,
        ),
        (
            "fragment",
            "CREATE TABLE turns(id TEXT, session_id TEXT, request_id TEXT, turn_sequence INTEGER, user_input TEXT, end_time TEXT, usage_json TEXT)",
            DatabaseState::Unrecognized,
        ),
        (
            "newer",
            "PRAGMA user_version=100",
            DatabaseState::UnsupportedVersion(100),
        ),
        (
            "director",
            "CREATE TABLE director_decisions(id TEXT)",
            DatabaseState::RemovedDirector,
        ),
    ] {
        let path = directory.path().join(name);
        Connection::open(&path).unwrap().execute_batch(sql).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert_eq!(check(&path).unwrap(), expected);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert!(apply(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
    assert!(backup_paths(directory.path()).is_empty());
}

#[test]
fn current_database_apply_is_a_readonly_noop() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("current.sqlite3");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(SQL).unwrap();
    db.pragma_update(None, "user_version", VERSION).unwrap();
    drop(db);
    let before = std::fs::read(&path).unwrap();
    assert_eq!(check(&path).unwrap(), DatabaseState::Current);
    apply(&path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(backup_paths(directory.path()).is_empty());
}

#[test]
fn migration_keeps_consistent_original_backup_and_is_idempotent() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("legacy.sqlite3");
    let db = Connection::open(&path).unwrap();
    db.pragma_update(None, "journal_mode", "WAL").unwrap();
    db.execute_batch(include_str!("../../tests/fixtures/storage_legacy.sql"))
        .unwrap();
    db.execute(
        "INSERT INTO sessions(id,initial_time) VALUES('session','time')",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO activity_initial_states VALUES('session','{\"version\":15}')",
        [],
    )
    .unwrap();
    // Keep a connection open so committed data remains in the WAL during backup.
    assert_eq!(check(&path).unwrap(), DatabaseState::Legacy);
    apply(&path).unwrap();
    drop(db);
    assert_eq!(check(&path).unwrap(), DatabaseState::Current);
    let backups = backup_paths(directory.path());
    assert_eq!(backups.len(), 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&backups[0]).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let backup = Connection::open(&backups[0]).unwrap();
    assert_eq!(
        backup
            .query_row::<i32, _, _>("PRAGMA user_version", [], |row| row.get(0))
            .unwrap(),
        0
    );
    assert_eq!(
        backup
            .query_row::<String, _, _>("PRAGMA integrity_check", [], |row| row.get(0))
            .unwrap(),
        "ok"
    );
    assert_eq!(
        backup
            .query_row::<i64, _, _>("SELECT count(*) FROM initial_documents", [], |row| row
                .get(0))
            .unwrap(),
        0
    );
    let current = Connection::open(&path).unwrap();
    assert_eq!(
        current
            .query_row::<i32, _, _>(
                "SELECT version FROM initial_documents WHERE kind='nekos.planning'",
                [],
                |row| row.get(0)
            )
            .unwrap(),
        15
    );
    drop(current);
    apply(&path).unwrap();
    assert_eq!(backup_paths(directory.path()).len(), 1);
}

#[test]
fn failed_stage_keeps_backup_and_never_advances_layout_version() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("failure.sqlite3");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!("../../tests/fixtures/storage_legacy.sql"))
        .unwrap();
    db.execute_batch(
        "CREATE TRIGGER fail_migration BEFORE INSERT ON schema_migrations
        WHEN NEW.name='component-documents-v1' BEGIN SELECT RAISE(ABORT,'injected failure'); END;",
    )
    .unwrap();
    drop(db);
    let error = apply(&path).unwrap_err();
    let backups = backup_paths(directory.path());
    assert_eq!(backups.len(), 1);
    assert!(error.to_string().contains(backups[0].to_str().unwrap()));
    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.query_row::<i32, _, _>("PRAGMA user_version", [], |row| row.get(0))
            .unwrap(),
        0
    );
    assert_eq!(
        db.query_row::<i64, _, _>(
            "SELECT count(*) FROM schema_migrations WHERE name='component-documents-v1'",
            [],
            |row| row.get(0)
        )
        .unwrap(),
        0
    );
}

#[test]
fn version_marker_without_current_schema_is_rejected_without_repair() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("malformed.sqlite3");
    let db = Connection::open(&path).unwrap();
    db.pragma_update(None, "user_version", VERSION).unwrap();
    drop(db);
    let before = std::fs::read(&path).unwrap();
    assert!(check(&path).is_err());
    assert!(apply(&path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(backup_paths(directory.path()).is_empty());
}

#[test]
fn rejected_wal_database_does_not_checkpoint_on_close() {
    use nekos_storage_schema::rusqlite::config::DbConfig;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("unsupported.sqlite3");
    let wal = directory.path().join("unsupported.sqlite3-wal");
    let db = Connection::open(&path).unwrap();
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .unwrap();
    db.pragma_update(None, "journal_mode", "WAL").unwrap();
    db.execute_batch("CREATE TABLE unrelated(value TEXT); INSERT INTO unrelated VALUES('committed WAL'); PRAGMA user_version=100;").unwrap();
    drop(db);
    let main_before = std::fs::read(&path).unwrap();
    let wal_before = std::fs::read(&wal).unwrap();
    assert!(!wal_before.is_empty());
    assert_eq!(
        check(&path).unwrap(),
        DatabaseState::UnsupportedVersion(100)
    );
    assert!(apply(&path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), main_before);
    assert_eq!(std::fs::read(&wal).unwrap(), wal_before);
    assert!(backup_paths(directory.path()).is_empty());
}

fn seed_version_one(path: &Path) -> Connection {
    let db = Connection::open(path).unwrap();
    db.execute_batch(include_str!("../../tests/fixtures/storage_v1.sql"))
        .unwrap();
    db.execute_batch(
        "PRAGMA foreign_keys=ON;
        INSERT INTO scenes(id,title,character_canon,in_world_time,context,created_at)
            VALUES('scene','title','scene canon','time','context',42);
        INSERT INTO sessions(id,initial_time,scene_id) VALUES('session','time','scene');
        INSERT INTO character_canon(session_id,natural_language_text) VALUES('session','session canon');
        INSERT INTO session_last_turns(session_id) VALUES('session');
        INSERT INTO initial_documents VALUES('session','test.document',1,'{\"keep\":true}');
        INSERT INTO activity_planner_steps VALUES('prepared',0,'old request','old result');
        INSERT INTO backend_prefix_caches VALUES('prefix','old prefix');
        INSERT INTO backend_conversations(scope_key,backend,model,session_id,lane,state,record_json)
            VALUES('conversation','backend','model','session','lane','ready','old conversation');",
    )
    .unwrap();
    db
}

#[test]
fn version_one_removes_canon_preserves_other_data_and_original_backup() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("v1.sqlite3");
    drop(seed_version_one(&path));
    let before = std::fs::read(&path).unwrap();
    assert_eq!(check(&path).unwrap(), DatabaseState::Legacy);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    apply(&path).unwrap();
    assert_eq!(check(&path).unwrap(), DatabaseState::Current);
    let db = Connection::open(&path).unwrap();
    assert!(db.prepare("SELECT character_canon FROM scenes").is_err());
    assert!(db.prepare("SELECT in_world_time FROM scenes").is_err());
    assert!(db.prepare("SELECT * FROM character_canon").is_err());
    assert!(db.prepare("SELECT * FROM activity_planner_steps").is_err());
    assert_eq!(
        db.query_row::<(String, String), _, _>(
            "SELECT s.initial_time, s.context FROM scenes s JOIN sessions x ON x.scene_id=s.id",
            [],
            |row| Ok((row.get(0)?, row.get(1)?))
        )
        .unwrap(),
        ("time".into(), "context".into())
    );
    assert_eq!(
        db.query_row::<String, _, _>("SELECT payload_json FROM initial_documents", [], |row| row
            .get(0))
            .unwrap(),
        "{\"keep\":true}"
    );
    assert!(
        !db.prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap()
    );
    for table in [
        "prepared_results",
        "backend_conversations",
        "backend_prefix_caches",
    ] {
        assert_eq!(
            db.query_row::<i64, _, _>(&format!("SELECT count(*) FROM {table}"), [], |row| row
                .get(0))
                .unwrap(),
            0
        );
    }
    // Versioned upgrades never rerun the historical unversioned import stages.
    assert!(db.prepare("SELECT * FROM schema_migrations").is_err());
    assert!(db.prepare("SELECT * FROM narrative_outputs").is_err());
    let backups = backup_paths(directory.path());
    assert_eq!(backups.len(), 1);
    let backup = Connection::open(&backups[0]).unwrap();
    assert_eq!(check(&backups[0]).unwrap(), DatabaseState::Legacy);
    assert_eq!(
        backup
            .query_row::<String, _, _>("SELECT character_canon FROM scenes", [], |row| row.get(0))
            .unwrap(),
        "scene canon"
    );
    assert_eq!(
        backup
            .query_row::<String, _, _>(
                "SELECT natural_language_text FROM character_canon",
                [],
                |row| row.get(0)
            )
            .unwrap(),
        "session canon"
    );
    apply(&path).unwrap();
    assert_eq!(backup_paths(directory.path()).len(), 1);
}

#[test]
fn version_one_failure_rolls_back_removed_fields_and_version() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("v1-failure.sqlite3");
    let db = seed_version_one(&path);
    db.execute_batch("PRAGMA foreign_keys=OFF; UPDATE sessions SET scene_id='missing';")
        .unwrap();
    drop(db);
    let error = apply(&path).unwrap_err();
    assert!(format!("{error:#}").contains("invalid foreign key references"));
    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.pragma_query_value::<i32, _>(None, "user_version", |row| row.get(0))
            .unwrap(),
        1
    );
    assert_eq!(
        db.query_row::<String, _, _>("SELECT character_canon FROM scenes", [], |row| row.get(0))
            .unwrap(),
        "scene canon"
    );
    assert_eq!(
        db.query_row::<String, _, _>(
            "SELECT natural_language_text FROM character_canon",
            [],
            |row| row.get(0)
        )
        .unwrap(),
        "session canon"
    );
    assert_eq!(
        db.query_row::<i64, _, _>("SELECT count(*) FROM activity_planner_steps", [], |row| row
            .get(0))
            .unwrap(),
        1
    );
    assert_eq!(backup_paths(directory.path()).len(), 1);
}

fn seed_version_two(path: &Path) -> Connection {
    let db = Connection::open(path).unwrap();
    db.execute_batch(include_str!("../../tests/fixtures/storage_v3.sql"))
        .unwrap();
    db.execute_batch(
        "PRAGMA user_version=2;
         INSERT INTO sessions(id,initial_time) VALUES('session','time');
         INSERT INTO sessions(id,initial_time,parent_session_id) VALUES('fork','time','session');
         INSERT INTO initial_documents VALUES('session','nekos.world',16,'{\"version\":16}');
         INSERT INTO initial_documents VALUES('fork','nekos.world',16,NULL);
         INSERT INTO turns(id,session_id,request_id,turn_sequence,user_input,end_time,usage_json)
           VALUES('turn','session','request',1,'input','time','{}');
         INSERT INTO commit_documents VALUES('turn','nekos.world',16,'{\"version\":16}');",
    )
    .unwrap();
    db
}

#[test]
fn version_two_renames_planning_documents_preserving_payloads_and_tombstones() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("v2.sqlite3");
    drop(seed_version_two(&path));
    assert_eq!(check(&path).unwrap(), DatabaseState::Legacy);
    apply(&path).unwrap();
    assert_eq!(check(&path).unwrap(), DatabaseState::Current);
    let db = Connection::open(&path).unwrap();
    for table in ["initial_documents", "commit_documents"] {
        assert!(
            !db.prepare(&format!("SELECT 1 FROM {table} WHERE kind='nekos.world'"))
                .unwrap()
                .exists([])
                .unwrap()
        );
        assert_eq!(db.query_row::<String, _, _>(
            &format!("SELECT payload_json FROM {table} WHERE kind='nekos.planning' AND payload_json IS NOT NULL AND version=16"),
            [], |row| row.get(0)).unwrap(), "{\"version\":16}");
    }
    assert!(db.prepare("SELECT 1 FROM initial_documents WHERE session_id='fork' AND kind='nekos.planning' AND payload_json IS NULL")
        .unwrap().exists([]).unwrap());
    let backups = backup_paths(directory.path());
    assert_eq!(backups.len(), 1);
    let backup = Connection::open(&backups[0]).unwrap();
    assert!(
        backup
            .prepare("SELECT 1 FROM initial_documents WHERE kind='nekos.world'")
            .unwrap()
            .exists([])
            .unwrap()
    );
    apply(&path).unwrap();
    assert_eq!(backup_paths(directory.path()).len(), 1);
}

#[test]
fn planning_kind_collision_rolls_back_all_renames_and_version() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("collision.sqlite3");
    let db = seed_version_two(&path);
    db.execute_batch("INSERT INTO commit_documents VALUES('turn','nekos.planning',16,'{}');")
        .unwrap();
    drop(db);
    assert!(apply(&path).is_err());
    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.pragma_query_value::<i32, _>(None, "user_version", |row| row.get(0))
            .unwrap(),
        2
    );
    assert_eq!(
        db.query_row::<i64, _, _>(
            "SELECT count(*) FROM initial_documents WHERE kind='nekos.world'",
            [],
            |row| row.get(0)
        )
        .unwrap(),
        2
    );
    assert_eq!(
        db.query_row::<i64, _, _>("SELECT count(*) FROM commit_documents", [], |row| row
            .get(0))
            .unwrap(),
        2
    );
}

#[test]
fn version_three_upgrades_prepared_results_scene_initial_time_and_stage_backend() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("v3.sqlite3");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!("../../tests/fixtures/storage_v3.sql"))
        .unwrap();
    db.execute_batch(
        "PRAGMA foreign_keys=ON;
         INSERT INTO scenes(id,title,in_world_time,context,created_at)
           VALUES('scene','Morning','2026-10-01T08:00:00Z','shop floor',100);
         INSERT INTO sessions(id,player_character,initial_time,scene_id)
           VALUES('session','嘉祥','2026-10-01T08:00:00Z','scene');
         INSERT INTO session_last_turns(session_id,last_turn_id) VALUES('session',NULL);
         INSERT INTO generation_attempts(id,session_id,request_id,status)
           VALUES('attempt-1','session','req-1','running');
         INSERT INTO generation_stages(attempt_id,stage_index,stage,provider,model,output,usage_json)
           VALUES('attempt-1',0,'writer','openai-compatible','gpt-test','ok','{}');
         INSERT INTO activity_planner_steps(run_key,step_index,request_json,output_json)
           VALUES('run-1',0,'{\"req\":1}','{\"out\":1}'),
                 ('run-1',1,'{\"req\":2}','{\"out\":2}');",
    )
    .unwrap();
    drop(db);

    let before = std::fs::read(&path).unwrap();
    assert_eq!(check(&path).unwrap(), DatabaseState::Legacy);
    assert_eq!(std::fs::read(&path).unwrap(), before);

    apply(&path).unwrap();
    assert_eq!(check(&path).unwrap(), DatabaseState::Current);

    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.pragma_query_value::<i32, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        VERSION
    );
    assert!(db.prepare("SELECT * FROM activity_planner_steps").is_err());
    assert!(db.prepare("SELECT in_world_time FROM scenes").is_err());
    assert!(
        db.prepare("SELECT provider FROM generation_stages")
            .is_err()
    );
    assert_eq!(
        db.query_row::<(String, String), _, _>(
            "SELECT request_json, output_json FROM prepared_results WHERE run_key='run-1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap(),
        ("{\"req\":1}".into(), "{\"out\":1}".into())
    );
    assert_eq!(
        db.query_row::<i64, _, _>("SELECT count(*) FROM prepared_results", [], |r| r.get(0))
            .unwrap(),
        1
    );
    assert_eq!(
        db.query_row::<String, _, _>(
            "SELECT initial_time FROM scenes WHERE id='scene'",
            [],
            |r| { r.get(0) }
        )
        .unwrap(),
        "2026-10-01T08:00:00Z"
    );
    assert_eq!(
        db.query_row::<String, _, _>(
            "SELECT backend FROM generation_stages WHERE attempt_id='attempt-1' AND stage_index=0",
            [],
            |r| r.get(0),
        )
        .unwrap(),
        "openai-compatible"
    );

    let backups = backup_paths(directory.path());
    assert_eq!(backups.len(), 1);
    assert_eq!(check(&backups[0]).unwrap(), DatabaseState::Legacy);
    let backup = Connection::open(&backups[0]).unwrap();
    assert_eq!(
        backup
            .query_row::<i64, _, _>("SELECT count(*) FROM activity_planner_steps", [], |r| r
                .get(0))
            .unwrap(),
        2
    );
    drop(db);
    apply(&path).unwrap();
    assert_eq!(backup_paths(directory.path()).len(), 1);
}

#[test]
fn version_four_adds_input_column_to_generation_stages() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("v4.sqlite3");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!("../../tests/fixtures/storage_v4.sql"))
        .unwrap();
    db.execute_batch(
        "PRAGMA foreign_keys=ON;
         INSERT INTO scenes(id,title,initial_time,context,created_at)
           VALUES('scene','Morning','2026-10-01T08:00:00Z','shop floor',100);
         INSERT INTO sessions(id,player_character,initial_time,scene_id)
           VALUES('session','嘉祥','2026-10-01T08:00:00Z','scene');
         INSERT INTO session_last_turns(session_id,last_turn_id) VALUES('session',NULL);
         INSERT INTO generation_attempts(id,session_id,request_id,status)
           VALUES('attempt-1','session','req-1','running');
         INSERT INTO generation_stages(attempt_id,stage_index,stage,backend,model,output,usage_json)
           VALUES('attempt-1',0,'writer','openai-compatible','gpt-test','ok','{}');",
    )
    .unwrap();
    drop(db);

    let before = std::fs::read(&path).unwrap();
    assert_eq!(check(&path).unwrap(), DatabaseState::Legacy);
    assert_eq!(std::fs::read(&path).unwrap(), before);

    apply(&path).unwrap();
    assert_eq!(check(&path).unwrap(), DatabaseState::Current);

    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.pragma_query_value::<i32, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        VERSION
    );
    assert_eq!(
        db.query_row::<Option<String>, _, _>(
            "SELECT input FROM generation_stages WHERE attempt_id='attempt-1' AND stage_index=0",
            [],
            |r| r.get(0),
        )
        .unwrap(),
        None
    );

    let backups = backup_paths(directory.path());
    assert_eq!(backups.len(), 1);
    assert_eq!(check(&backups[0]).unwrap(), DatabaseState::Legacy);
    drop(db);
    apply(&path).unwrap();
    assert_eq!(backup_paths(directory.path()).len(), 1);
}

#[test]
fn version_five_adds_kind_column_to_generation_attempts() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("v5.sqlite3");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!("../../tests/fixtures/storage_v5.sql"))
        .unwrap();
    db.execute_batch(
        "PRAGMA foreign_keys=ON;
         INSERT INTO scenes(id,title,initial_time,context,created_at)
           VALUES('scene','Morning','2026-10-01T08:00:00Z','shop floor',100);
         INSERT INTO sessions(id,player_character,initial_time,scene_id)
           VALUES('session','嘉祥','2026-10-01T08:00:00Z','scene');
         INSERT INTO session_last_turns(session_id,last_turn_id) VALUES('session',NULL);
         INSERT INTO generation_attempts(id,session_id,request_id,status)
           VALUES('attempt-1','session','req-1','running');
         INSERT INTO generation_stages(attempt_id,stage_index,stage,backend,model,input,output,usage_json)
           VALUES('attempt-1',0,'writer','openai-compatible','gpt-test','prompt','ok','{}');",
    )
    .unwrap();
    drop(db);

    let before = std::fs::read(&path).unwrap();
    assert_eq!(check(&path).unwrap(), DatabaseState::Legacy);
    assert_eq!(std::fs::read(&path).unwrap(), before);

    apply(&path).unwrap();
    assert_eq!(check(&path).unwrap(), DatabaseState::Current);

    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.pragma_query_value::<i32, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        VERSION
    );
    assert_eq!(
        db.query_row::<String, _, _>(
            "SELECT kind FROM generation_attempts WHERE id='attempt-1'",
            [],
            |r| r.get(0),
        )
        .unwrap(),
        "turn"
    );
    assert!(
        !db.prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap()
    );

    let backups = backup_paths(directory.path());
    assert_eq!(backups.len(), 1);
    assert_eq!(check(&backups[0]).unwrap(), DatabaseState::Legacy);
    drop(db);
    apply(&path).unwrap();
    assert_eq!(backup_paths(directory.path()).len(), 1);
}
