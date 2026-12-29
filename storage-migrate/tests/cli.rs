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
        "INSERT INTO activity_initial_states VALUES('session',?1)",
        [include_str!("fixtures/planning/v16.json")],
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
        42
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
    assert!(db.prepare("SELECT * FROM scenes").is_err());
    assert!(db.prepare("SELECT * FROM character_canon").is_err());
    assert!(db.prepare("SELECT * FROM activity_planner_steps").is_err());
    assert_eq!(
        db.query_row::<(String, Option<String>, Option<String>, Option<String>), _, _>(
            "SELECT initial_time, scene_id, scene_title, scene_context FROM sessions WHERE id='session'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        )
        .unwrap(),
        (
            "time".into(),
            Some("scene".into()),
            Some("title".into()),
            Some("context".into()),
        )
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

         INSERT INTO initial_documents VALUES('fork','nekos.world',16,NULL);
         INSERT INTO turns(id,session_id,request_id,turn_sequence,user_input,end_time,usage_json)
           VALUES('turn','session','request',1,'input','time','[]');
",
    )
    .unwrap();
    for table in ["initial_documents", "commit_documents"] {
        let owner = if table == "initial_documents" {
            "session"
        } else {
            "turn"
        };
        db.execute(
            &format!("INSERT INTO {table} VALUES(?1,'nekos.world',16,?2)"),
            nekos_storage_schema::rusqlite::params![
                owner,
                include_str!("fixtures/planning/v16.json")
            ],
        )
        .unwrap();
    }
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
        let payload:String=db.query_row(&format!("SELECT payload_json FROM {table} WHERE kind='nekos.planning' AND payload_json IS NOT NULL AND version=42"),[],|r|r.get(0)).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&payload).unwrap()["version"],
            42
        );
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
           VALUES('attempt-1',0,'writer','openai-compatible','gpt-test','ok','{\"input_tokens\":0,\"cached_input_tokens\":0,\"output_tokens\":0,\"total_tokens\":0}');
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
    assert!(db.prepare("SELECT * FROM scenes").is_err());
    assert!(
        db.prepare("SELECT provider FROM generation_stages")
            .is_err()
    );
    assert_eq!(
        db.query_row::<i64, _, _>("SELECT count(*) FROM prepared_results", [], |r| r.get(0))
            .unwrap(),
        0
    );
    assert_eq!(
        db.query_row::<(String, Option<String>, Option<String>, Option<String>), _, _>(
            "SELECT initial_time, scene_id, scene_title, scene_context FROM sessions WHERE id='session'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        )
        .unwrap(),
        (
            "2026-10-01T08:00:00Z".into(),
            Some("scene".into()),
            Some("Morning".into()),
            Some("shop floor".into()),
        )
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
           VALUES('attempt-1',0,'writer','openai-compatible','gpt-test','ok','{\"input_tokens\":0,\"cached_input_tokens\":0,\"output_tokens\":0,\"total_tokens\":0}');",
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
           VALUES('attempt-1',0,'writer','openai-compatible','gpt-test','prompt','ok','{\"input_tokens\":0,\"cached_input_tokens\":0,\"output_tokens\":0,\"total_tokens\":0}');",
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

fn seed_current(path: &Path) -> Connection {
    let db = Connection::open(path).unwrap();
    db.execute_batch(SQL).unwrap();
    db.pragma_update(None, "user_version", VERSION).unwrap();
    db.execute_batch("INSERT INTO sessions(id,initial_time) VALUES('s','2026-10-01T00:00:00Z'); INSERT INTO session_last_turns VALUES('s',NULL);").unwrap();
    db
}

#[test]
fn current_layout_old_payload_is_audited_then_explicitly_migrated() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data.db");
    let db = seed_current(&path);
    db.execute(
        "INSERT INTO initial_documents VALUES('s','nekos.planning',26,?1)",
        [include_str!("fixtures/planning/v26.json")],
    )
    .unwrap();
    db.execute_batch("INSERT INTO initial_documents VALUES('s','nekos.narrative',2,'{\"narrative\":\"hello\"}'); INSERT INTO prepared_results VALUES('r','{}','{}'); INSERT INTO derived_documents VALUES('nekos.options','key','nekos.options',1,'{\"player_character\":\"player\",\"player_hint\":null,\"attempt_id\":\"a\",\"options\":[{\"input\":\"player: hello\",\"note\":null}]}'); INSERT INTO commit_documents SELECT 'missing','irrelevant',1,NULL WHERE 0;").unwrap();
    drop(db);
    let audit = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(audit.layout, DatabaseState::Current);
    assert!(audit.data_checked);
    assert_eq!(audit.legacy_records, 2);
    assert!(audit.issues.is_empty(), "{:?}", audit.issues);
    apply(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.query_row::<u32, _, _>(
            "SELECT version FROM initial_documents WHERE kind='nekos.planning'",
            [],
            |r| r.get(0)
        )
        .unwrap(),
        42
    );
    assert_eq!(
        db.query_row::<i64, _, _>("SELECT count(*) FROM prepared_results", [], |r| r.get(0))
            .unwrap(),
        0
    );
    assert_eq!(
        db.query_row::<i64, _, _>(
            "SELECT count(*) FROM derived_documents WHERE kind='nekos.options'",
            [],
            |r| r.get(0)
        )
        .unwrap(),
        1
    );
    assert_eq!(
        nekos_storage_migrate::audit(&path).unwrap().legacy_records,
        0
    );
    apply(&path).unwrap();
    assert_eq!(backup_paths(dir.path()).len(), 1);
}

#[test]
fn direction_upgrade_retains_idle_and_preserves_unavailable_and_tombstone_branches() {
    use serde_json::{Value, json};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("direction.db");
    let db = seed_current(&path);
    let mut record = json!({
        "status":"directed","viewpoint":"player","input_pages":1,
        "frames":[
            {"camera":"normal","cue":"cut","actors":[
                {"id":"a","x":25,"focus":true},{"id":"b","x":75,"focus":true}
            ]},
            {"camera":"near","cue":"cut","actors":[{"id":"a","x":50,"focus":true}]}
        ]
    });
    db.execute_batch(
        "INSERT INTO sessions(id,initial_time) VALUES('fork','2026-10-01T00:00:00Z');
         INSERT INTO turns(id,session_id,parent_turn_id,request_id,turn_sequence,user_input,end_time,usage_json)
         VALUES ('root','s',NULL,'r',1,'i','time','[]'),
                ('left','s','root','l',2,'i','time','[]'),
                ('right','fork','root','b',2,'i','time','[]'),
                ('reacting','fork','right','c',3,'i','time','[]');
         INSERT INTO commit_documents VALUES
                ('left','nekos.adv.direction',1,'{\"status\":\"unavailable\"}'),
                ('right','nekos.adv.direction',1,NULL);",
    ).unwrap();
    db.execute(
        "INSERT INTO commit_documents VALUES('root','nekos.adv.direction',1,?1)",
        [record.to_string()],
    )
    .unwrap();
    let mut reacting = json!({
        "status":"directed","viewpoint":"player","input_pages":0,
        "frames":[{"camera":"normal","cue":"cut","actors":[
            {"id":"a","x":25,"focus":true,"expression":{"initial":"neutral","after":null}},
            {"id":"b","x":75,"focus":true,"expression":{"initial":"sad","after":{
                "phrase":"给你的","target":"smile"
            }}}
        ]}]
    });
    db.execute(
        "INSERT INTO commit_documents VALUES('reacting','nekos.adv.direction',2,?1)",
        [reacting.to_string()],
    )
    .unwrap();
    drop(db);
    let audit = nekos_storage_migrate::audit(&path).unwrap();
    assert!(audit.issues.is_empty(), "{:?}", audit.issues);
    assert_eq!(audit.legacy_records, 4);
    apply(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    let read = |turn: &str| {
        db.query_row(
            "SELECT payload_json FROM commit_documents
             WHERE turn_id=?1 AND kind='nekos.adv.direction' AND version=6",
            [turn],
            |row| row.get::<_, Option<String>>(0),
        )
        .unwrap()
        .map(|raw| serde_json::from_str::<Value>(&raw).unwrap())
    };
    for frame in record["frames"].as_array_mut().unwrap() {
        frame["staging"] = Value::Null;
        frame["action"] = Value::Null;
        for actor in frame["actors"].as_array_mut().unwrap() {
            actor["expression"] = Value::Null;
        }
    }
    assert_eq!(read("root"), Some(record));
    assert_eq!(read("left"), Some(json!({"status":"unavailable"})));
    assert_eq!(read("right"), None);
    reacting["frames"][0]["staging"] = Value::Null;
    reacting["frames"][0]["action"] = Value::Null;
    reacting["frames"][0]["actors"][0]["expression"]["initial_eye"] = Value::Null;
    reacting["frames"][0]["actors"][0]["expression"]["after"] = json!([]);
    reacting["frames"][0]["actors"][1]["expression"]["initial_eye"] = Value::Null;
    reacting["frames"][0]["actors"][1]["expression"]["after"] =
        json!([{"phrase":"给你的","target":"smile","eye":null}]);
    assert_eq!(read("reacting"), Some(reacting));
    drop(db);
    apply(&path).unwrap();
    assert_eq!(backup_paths(dir.path()).len(), 1);
}

#[test]
fn scenery_upgrade_preserves_routes_predictions_assets_and_tombstones() {
    use serde_json::{Value, json};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scenery.db");
    let db = seed_current(&path);
    let mut record = json!({
        "route":{"status":"selected","start":"shop-day","pages":2,"input_pages":1,
            "changes":[{"page":2,"background":"local-shop-night"}]},
        "locations":{"predictions":["local-road"],"additions":[
            {"asset":"0193210b-abcd-7001-8000-000000000001","visual":{
                "id":"local-shop-night","title":"shop","space":"counter","condition":"night"}},
            {"asset":"0193210b-abcd-7001-8000-000000000002","visual":{
                "id":"local-road","title":"street","space":"sidewalk","condition":"night"}}
        ]}
    });
    db.execute_batch(
        "INSERT INTO turns(id,session_id,parent_turn_id,request_id,turn_sequence,user_input,end_time,usage_json)
         VALUES ('root','s',NULL,'r',1,'i','time','[]'),('child','s','root','c',2,'i','time','[]'),
                ('next','s','child','n',3,'i','time','[]');
         INSERT INTO commit_documents VALUES ('child','nekos.adv.scenery',1,NULL),
            ('next','nekos.adv.backgrounds',1,NULL);",
    ).unwrap();
    db.execute(
        "INSERT INTO commit_documents VALUES('root','nekos.adv.scenery',1,?1)",
        [record.to_string()],
    )
    .unwrap();
    drop(db);
    let before = std::fs::read(&path).unwrap();
    let audit = nekos_storage_migrate::audit(&path).unwrap();
    assert!(audit.issues.is_empty(), "{:?}", audit.issues);
    assert_eq!(audit.legacy_records, 3);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    apply(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    let read = |turn: &str, kind: &str, version: u32| {
        db.query_row(
            "SELECT payload_json FROM commit_documents
             WHERE turn_id=?1 AND kind=?2 AND version=?3",
            (turn, kind, version),
            |row| row.get::<_, Option<String>>(0),
        )
        .unwrap()
        .map(|raw| serde_json::from_str::<Value>(&raw).unwrap())
    };
    for place in record["locations"]["additions"].as_array_mut().unwrap() {
        place["visual"]["mode"] = json!("new_place");
        place["visual"]["reference"] = Value::Null;
    }
    record["route"]["changes"][0]["narrative"] = json!("continuous");
    assert_eq!(read("root", "nekos.adv.scenery", 3), Some(record));
    assert_eq!(read("child", "nekos.adv.scenery", 3), None);
    assert_eq!(read("next", "nekos.adv.backgrounds", 2), None);
    drop(db);
    let upgraded = std::fs::read(&path).unwrap();
    let audit = nekos_storage_migrate::audit(&path).unwrap();
    assert!(audit.issues.is_empty(), "{:?}", audit.issues);
    assert_eq!(audit.legacy_records, 0);
    apply(&path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), upgraded);
    assert_eq!(backup_paths(dir.path()).len(), 1);
}

#[test]
fn activity_reset_requires_explicit_flag_and_preserves_watermark() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reset.db");
    let db = seed_current(&path);
    // This fixed historical document has not yet undergone one-time fact verification.
    let mut value: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/planning/v26.json")).unwrap();
    value["drama"]["activities"]["recheck_required"] = serde_json::json!(true);
    value["drama"]["activities"]["through"] = serde_json::json!(9);
    db.execute(
        "INSERT INTO initial_documents VALUES('s','nekos.planning',26,?1)",
        [value.to_string()],
    )
    .unwrap();
    drop(db);
    assert!(format!("{:#}", apply(&path).unwrap_err()).contains("--reset-unverified-activities"));
    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.query_row::<u32, _, _>("SELECT version FROM initial_documents", [], |r| r.get(0))
            .unwrap(),
        26
    );
    drop(db);
    let report = nekos_storage_migrate::apply_with_options(
        &path,
        &nekos_storage_migrate::MigrationOptions {
            reset_unverified_activities: true,
            expression_renames: nekos_storage_migrate::ExpressionRenames::none(),
        },
    )
    .unwrap();
    assert_eq!(report.reset_locations.len(), 1);
    let db = Connection::open(&path).unwrap();
    let payload: String = db
        .query_row("SELECT payload_json FROM initial_documents", [], |r| {
            r.get(0)
        })
        .unwrap();
    let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(value["drama"]["activities"]["through"], 9);
    assert_eq!(value["drama"]["activities"]["turns"], serde_json::json!([]));
    assert!(
        value["drama"]["activities"]
            .get("recheck_required")
            .is_none()
    );
}

#[test]
fn usage_statistics_are_preserved_and_last_bad_record_rolls_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.db");
    let db = seed_current(&path);
    db.execute_batch("INSERT INTO turns(id,session_id,request_id,turn_sequence,user_input,end_time,usage_json) VALUES('t','s','r',1,'input','time','[{\"input_tokens\":12,\"cached_input_tokens\":3,\"output_tokens\":4,\"total_tokens\":16}]'); INSERT INTO generation_attempts(id,session_id,request_id,kind,status) VALUES('a','s','r','turn','running'); INSERT INTO generation_stages(attempt_id,stage_index,stage,backend,model,output,usage_json) VALUES('a',0,'writer','b','m','out','{\"input_tokens\":12,\"cached_input_tokens\":3,\"output_tokens\":4,\"total_tokens\":16}'); INSERT INTO initial_documents VALUES('s','nekos.narrative',1,'{\"narrative\":\"keep\",\"options\":[]}'); INSERT INTO initial_documents VALUES('s','nekos.unknown',1,'{}');").unwrap();
    drop(db);
    assert!(apply(&path).is_err());
    let db = Connection::open(&path).unwrap();
    let original: String = db
        .query_row("SELECT usage_json FROM turns", [], |r| r.get(0))
        .unwrap();
    assert!(!original.contains("reasoning_tokens"));
    assert_eq!(
        db.query_row::<u32, _, _>(
            "SELECT version FROM initial_documents WHERE kind='nekos.narrative'",
            [],
            |r| r.get(0)
        )
        .unwrap(),
        1
    );
    db.execute(
        "DELETE FROM initial_documents WHERE kind='nekos.unknown'",
        [],
    )
    .unwrap();
    drop(db);
    apply(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    let payload: String = db
        .query_row("SELECT usage_json FROM turns", [], |r| r.get(0))
        .unwrap();
    let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(value[0]["input_tokens"], 12);
    assert_eq!(value[0]["cached_input_tokens"], 3);
    assert_eq!(value[0]["output_tokens"], 4);
    assert_eq!(value[0]["total_tokens"], 16);
    assert_eq!(value[0]["reasoning_tokens"], 0);
    let stage: String = db
        .query_row("SELECT usage_json FROM generation_stages", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&stage).unwrap(),
        value[0]
    );
}

#[test]
fn future_mismatched_null_and_broken_graph_are_rejected() {
    for (version, payload) in [
        (43, "{}"),
        (42, "null"),
        (42, "{\"version\":41,\"background\":{}}"),
        (
            42,
            "{\"version\":42,\"background\":{},\"relationships\":{}}",
        ),
        (
            42,
            "{\"version\":42,\"through_time\":null,\"observed_through_turn_id\":null,\"background\":{\"actors\":{\"b\":{\"actor\":\"b\",\"location\":\"客厅\",\"action\":\"喝茶\"}},\"foreground\":[]},\"drama\":null,\"relationships\":{\"through\":0,\"last_advanced_turn\":0,\"groups\":{},\"choice\":null,\"trace\":null}}",
        ),
        (
            42,
            "{\"version\":42,\"through_time\":null,\"observed_through_turn_id\":null,\"background\":{\"actors\":{\"b\":{\"location\":\"客厅\",\"action\":\"喝茶\",\"offscreen_since\":\"2026-10-01T08:10:00Z\",\"updated_at\":\"2026-10-01T08:05:00Z\",\"prior_updates\":[]}},\"foreground\":[]},\"drama\":null,\"relationships\":{\"through\":0,\"last_advanced_turn\":0,\"groups\":{},\"choice\":null,\"trace\":null}}",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("invalid.db");
        let db = seed_current(&path);
        db.execute(
            "INSERT INTO initial_documents VALUES('s','nekos.planning',?1,?2)",
            nekos_storage_schema::rusqlite::params![version, payload],
        )
        .unwrap();
        drop(db);
        assert!(
            !nekos_storage_migrate::audit(&path)
                .unwrap()
                .issues
                .is_empty()
        );
        assert!(apply(&path).is_err());
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("graph.db");
    let db = seed_current(&path);
    db.execute_batch("INSERT INTO turns(id,session_id,parent_turn_id,request_id,turn_sequence,user_input,end_time,usage_json) VALUES('t','s','t','r',1,'i','time','[]')").unwrap();
    drop(db);
    assert!(
        format!("{:#}", nekos_storage_migrate::audit(&path).unwrap_err())
            .contains("invalid turn graph")
    );
}

#[test]
fn opaque_null_is_preserved_and_incomplete_current_backend_record_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("opaque.db");
    let db = seed_current(&path);
    db.execute_batch("INSERT INTO initial_documents VALUES('s','example.null',1,'null'); INSERT INTO backend_conversations(scope_key,backend,model,session_id,lane,state,record_json) VALUES('key','b','m','s','l','clean','{\"owner_id\":\"x\"}');").unwrap();
    drop(db);
    let report = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(report.opaque_documents.len(), 1);
    assert!(report.issues.iter().any(|s| s.contains("conversation")));
    assert!(apply(&path).is_err());
    let db = Connection::open(&path).unwrap();
    db.execute("DELETE FROM backend_conversations", []).unwrap();
    drop(db);
    apply(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.query_row::<String, _, _>("SELECT payload_json FROM initial_documents", [], |r| r
            .get(0))
            .unwrap(),
        "null"
    );
}

#[test]
fn version_six_invalidates_all_old_caches_and_reports_each_category() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v6.db");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!("../../tests/fixtures/storage_v6.sql"))
        .unwrap();
    db.execute_batch("INSERT INTO prepared_results VALUES('prepared','{}','{}'); INSERT INTO backend_prefix_caches VALUES('prefix','{\"name\":\"cache\",\"expires_at\":\"later\",\"cached_tokens\":1,\"message_count\":1,\"digest\":\"digest\"}'); INSERT INTO derived_documents VALUES('nekos.balance/old','key','nekos.balance',1,'[]'); INSERT INTO derived_documents VALUES('expression','key','nekos.expression-tasks',1,'{\"source\":\"text\",\"labels\":[]}');").unwrap();
    drop(db);
    let report = nekos_storage_migrate::apply_with_options(
        &path,
        &nekos_storage_migrate::MigrationOptions {
            reset_unverified_activities: false,
            expression_renames: nekos_storage_migrate::ExpressionRenames::none(),
        },
    )
    .unwrap();
    assert_eq!(report.invalidated_caches["prepared_results"], 1);
    assert_eq!(report.invalidated_caches["backend_prefix_caches"], 1);
    assert_eq!(report.invalidated_caches["expression_tasks"], 1);
    assert_eq!(report.invalidated_caches["balance"], 1);
    assert!(report.backup.is_some());
    assert_eq!(check(&path).unwrap(), DatabaseState::Current);
    let again = nekos_storage_migrate::apply_with_options(
        &path,
        &nekos_storage_migrate::MigrationOptions {
            reset_unverified_activities: false,
            expression_renames: nekos_storage_migrate::ExpressionRenames::none(),
        },
    )
    .unwrap();
    assert!(again.invalidated_caches.is_empty());
    assert!(again.backup.is_none());
}

#[test]
fn a_physical_legacy_commit_is_reported_as_one_reset_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reset-commit.db");
    let db = seed_current(&path);
    db.execute_batch("INSERT INTO turns(id,session_id,request_id,turn_sequence,user_input,end_time,usage_json) VALUES('t','s','r',1,'input','time','[]'); UPDATE session_last_turns SET last_turn_id='t' WHERE session_id='s';").unwrap();
    let mut value: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/planning/v18.json")).unwrap();
    value["drama"]["activities"]["through"] = serde_json::json!(1);
    db.execute(
        "INSERT INTO commit_documents VALUES('t','nekos.planning',18,?1)",
        [value.to_string()],
    )
    .unwrap();
    drop(db);
    let inspection = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(
        inspection.reset_required,
        vec!["commit_documents/t/nekos.planning"]
    );
    let report = nekos_storage_migrate::apply_with_options(
        &path,
        &nekos_storage_migrate::MigrationOptions {
            reset_unverified_activities: true,
            expression_renames: nekos_storage_migrate::ExpressionRenames::none(),
        },
    )
    .unwrap();
    assert_eq!(
        report.reset_locations,
        vec!["commit_documents/t/nekos.planning"]
    );
    assert_eq!(report.materialized_documents, 0);
}

#[test]
fn version_seven_adds_cli_audit_columns_to_generation_stages() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("v7.sqlite3");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!("../../tests/fixtures/storage_v6.sql"))
        .unwrap();
    db.pragma_update(None, "user_version", 7).unwrap();
    db.execute_batch(
        "PRAGMA foreign_keys=ON;
         INSERT INTO scenes(id,title,initial_time,context,created_at)
           VALUES('scene','Morning','2026-10-01T08:00:00Z','shop floor',100);
         INSERT INTO sessions(id,player_character,initial_time,scene_id)
           VALUES('session','嘉祥','2026-10-01T08:00:00Z','scene');
         INSERT INTO session_last_turns(session_id,last_turn_id) VALUES('session',NULL);
         INSERT INTO generation_attempts(id,session_id,request_id,kind,status)
           VALUES('attempt-1','session','req-1','turn','running');
         INSERT INTO generation_stages(attempt_id,stage_index,stage,backend,model,input,output,usage_json)
           VALUES('attempt-1',0,'writer','openai-compatible','gpt-test','prompt','ok','{\"input_tokens\":0,\"cached_input_tokens\":0,\"cache_write_input_tokens\":0,\"output_tokens\":0,\"visible_output_tokens\":0,\"reasoning_tokens\":0,\"total_tokens\":0}');",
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
    let historical: (Option<String>, Option<i64>, Option<i64>) = db
        .query_row(
            "SELECT cli_version, instructions_bytes, session_reused
             FROM generation_stages
             WHERE attempt_id='attempt-1' AND stage_index=0",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(historical, (None, None, None));

    db.execute(
        "INSERT INTO generation_stages
         (attempt_id,stage_index,stage,backend,model,input,output,usage_json,cli_version,instructions_bytes,session_reused)
         VALUES('attempt-1',1,'writer','claude-cli','sonnet','prompt','ok','{\"input_tokens\":0,\"cached_input_tokens\":0,\"cache_write_input_tokens\":0,\"output_tokens\":0,\"visible_output_tokens\":0,\"reasoning_tokens\":0,\"total_tokens\":0}','claude-code 1.2.3',2048,1)",
        [],
    )
    .unwrap();
    let inserted: (Option<String>, Option<i64>, Option<i64>) = db
        .query_row(
            "SELECT cli_version, instructions_bytes, session_reused
             FROM generation_stages
             WHERE attempt_id='attempt-1' AND stage_index=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        inserted,
        (Some("claude-code 1.2.3".into()), Some(2048), Some(1))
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

#[test]
fn migrates_planning_v27_to_v28_initializes_wish_fields() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v27.sqlite3");
    let db = seed_current(&path);
    db.execute(
        "INSERT INTO initial_documents VALUES('s','nekos.planning',27,?1)",
        [include_str!("fixtures/planning/v27.json")],
    )
    .unwrap();
    drop(db);

    apply(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.query_row::<u32, _, _>(
            "SELECT version FROM initial_documents WHERE kind='nekos.planning'",
            [],
            |r| r.get(0)
        )
        .unwrap(),
        42
    );
    let payload: String = db
        .query_row("SELECT payload_json FROM initial_documents", [], |r| {
            r.get(0)
        })
        .unwrap();
    let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(value["version"], 42);
    assert_eq!(value["drama"]["creative"]["wishes"], serde_json::json!([]));
    assert_eq!(
        value["drama"]["creative"]["selected_wish"],
        serde_json::Value::Null
    );
    assert_eq!(value["drama"]["creative"]["wish_pressure"], 0.0);
    assert_eq!(value["drama"]["creative"]["wish_cooldown_remaining"], 0);
    assert_eq!(
        value["drama"]["creative"]["last_wish_generation_turn"],
        serde_json::Value::Null
    );
}

#[test]
fn migrates_planning_v28_to_v29_initializes_hook_backoff() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v28.sqlite3");
    let db = seed_current(&path);
    let mut v28: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/planning/v28.json")).unwrap();
    v28["drama"]["creative"]["hooks"] = serde_json::json!([{
        "id": "hook-1",
        "event_id": "ev-1",
        "proposal": {
            "detail": "d",
            "existing_evidence": null,
            "future_direction": "f",
            "earliest_time": null,
            "required_conditions": [],
            "invalidating_conditions": []
        },
        "status": "ready",
        "evidence": [],
        "ready_since": 1,
        "created_turn": 1,
        "reason": "r"
    }]);
    db.execute(
        "INSERT INTO initial_documents VALUES('s','nekos.planning',28,?1)",
        [serde_json::to_string(&v28).unwrap()],
    )
    .unwrap();
    drop(db);

    apply(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    let payload: String = db
        .query_row("SELECT payload_json FROM initial_documents", [], |r| {
            r.get(0)
        })
        .unwrap();
    let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(value["version"], 42);
    assert_eq!(
        value["drama"]["creative"]["hooks"][0]["payoff_backoff_until_turn"],
        serde_json::Value::Null
    );
    assert!(value["drama"]["creative"]["hooks"][0].get("reason").is_none());
}

#[test]
fn migrates_planning_v29_to_v30_strips_wish_why_now_and_hook_reason() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v29.sqlite3");
    let db = seed_current(&path);
    let mut v29: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/planning/v29.json")).unwrap();
    v29["drama"]["creative"]["hooks"] = serde_json::json!([{
        "id": "hook-1",
        "event_id": "ev-1",
        "proposal": {
            "detail": "d",
            "existing_evidence": null,
            "future_direction": "f",
            "earliest_time": null,
            "required_conditions": [],
            "invalidating_conditions": []
        },
        "status": "ready",
        "evidence": [],
        "ready_since": 1,
        "payoff_backoff_until_turn": null,
        "created_turn": 1,
        "reason": "legacy hook reason"
    }]);
    v29["drama"]["creative"]["wishes"] = serde_json::json!([{
        "id": "wish-1",
        "owner": "椰子",
        "facet_id": "f1",
        "preferred_partner": "红豆",
        "wish": "一起喝热可可",
        "why_now": "legacy why_now",
        "origin_turn": 1,
        "status": "dormant",
        "surfaced_turn": null,
        "unperformed_attempts": 0,
        "closed_reason": null
    }]);
    let legacy_opening = serde_json::json!({
        "mode": "closing",
        "setup": "起手",
        "comic_mechanism": "legacy mech",
        "foil_or_ally": null,
        "key_line": "台词",
        "new_details": [],
        "actors": ["椰子"],
        "selection_actors": ["椰子"],
        "unresolved": "收束",
        "gag_premise": null
    });
    v29["drama"]["directions"] = serde_json::json!([{
        "direction": {
            "id": "d1",
            "selections": [],
            "created_turn": 1,
            "created_at": "2026-01-01T00:00:00Z",
            "status": "pending",
            "evidence": [],
            "reason": "r"
        },
        "opening": legacy_opening
    }]);
    v29["drama"]["ended"] = serde_json::json!([{
        "direction": {
            "direction": {
                "id": "d0",
                "selections": [],
                "created_turn": 0,
                "created_at": "2026-01-01T00:00:00Z",
                "status": "completed",
                "evidence": [],
                "reason": "r"
            },
            "opening": legacy_opening
        },
        "exit": "completed",
        "turn": 1,
        "reason": "done"
    }]);
    v29["drama"]["creative"]["selected_comedy_beat"] = serde_json::json!({
        "id": "beat-1",
        "kind": "reactive",
        "opening": legacy_opening
    });
    v29["drama"]["creative"]["selected_comedy_beat"]["opening"]["selection_actors"] =
        serde_json::json!([]);
    v29["drama"]["creative"]["proposal_rejections"] = serde_json::json!([{
        "turn": 1,
        "sources": ["audit"],
        "rejection": {
            "proposal_ref": "p1",
            "scope": "current_proposal",
            "faulty_premise": "bad",
            "basis": "basis"
        },
        "original": {
            "reference": "p1",
            "kind": "opening",
            "owner_id": "d1",
            "content": legacy_opening
        }
    }]);
    db.execute(
        "INSERT INTO initial_documents VALUES('s','nekos.planning',29,?1)",
        [serde_json::to_string(&v29).unwrap()],
    )
    .unwrap();
    drop(db);

    apply(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    let payload: String = db
        .query_row("SELECT payload_json FROM initial_documents", [], |r| {
            r.get(0)
        })
        .unwrap();
    let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(value["version"], 42);
    assert!(
        value["drama"]["creative"]["hooks"][0]
            .get("reason")
            .is_none()
    );
    assert!(
        value["drama"]["creative"]["wishes"][0]
            .get("why_now")
            .is_none()
    );
    assert!(value["drama"]["directions"][0].get("opening").is_none());
    assert!(
        value["drama"]["ended"][0]["direction"]
            .get("opening")
            .is_none()
    );
    assert!(value["drama"]["creative"]["selected_comedy_beat"].is_null());
    assert!(value["drama"]["creative"]["proposal_rejections"][0]["original"]["content"].get("comic_mechanism").is_none());
    assert_eq!(
        value["drama"]["creative"]["wishes"][0]["wish"],
        "一起喝热可可"
    );
}

#[test]
fn migrates_planning_v30_to_v31_strips_comic_mechanism() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v30.sqlite3");
    let db = seed_current(&path);
    let mut v30: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/planning/v30.json")).unwrap();
    let legacy_opening = serde_json::json!({
        "mode": "closing",
        "setup": "起手",
        "comic_mechanism": "v30 legacy mech",
        "foil_or_ally": null,
        "key_line": "台词",
        "new_details": [],
        "actors": ["椰子"],
        "selection_actors": ["椰子"],
        "unresolved": "收束",
        "gag_premise": null
    });
    v30["drama"]["ended"] = serde_json::json!([{
        "direction": {
            "direction": {
                "id": "d0",
                "selections": [],
                "created_turn": 0,
                "created_at": "2026-01-01T00:00:00Z",
                "status": "completed",
                "evidence": [],
                "reason": "r"
            },
            "opening": legacy_opening
        },
        "exit": "completed",
        "turn": 1,
        "reason": "done"
    }]);
    db.execute(
        "INSERT INTO initial_documents VALUES('s','nekos.planning',30,?1)",
        [serde_json::to_string(&v30).unwrap()],
    )
    .unwrap();
    drop(db);

    let before = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(before.legacy_records, 1);
    assert!(before.issues.is_empty(), "{:?}", before.issues);
    apply(&path).unwrap();
    let after = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(after.legacy_records, 0);
    assert!(after.issues.is_empty(), "{:?}", after.issues);
    let db = Connection::open(&path).unwrap();
    let payload: String = db
        .query_row("SELECT payload_json FROM initial_documents", [], |r| {
            r.get(0)
        })
        .unwrap();
    let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(value["version"], 42);
    assert!(
        value["drama"]["ended"][0]["direction"]
            .get("opening")
            .is_none()
    );
}

#[test]
fn migrates_planning_v31_to_v32_replaces_hook_condition_fields_with_trigger_window() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v31.sqlite3");
    let db = seed_current(&path);
    let mut v31: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/planning/v31.json")).unwrap();
    v31["drama"]["creative"]["hooks"] = serde_json::json!([
        {
            "id": "hook-req",
            "event_id": "ev-1",
            "proposal": {
                "detail": "茶几上的红黄猫头杯垫",
                "existing_evidence": {"turn": 1},
                "future_direction": "椰子拿给枫和桂看",
                "earliest_time": null,
                "required_conditions": ["枫与桂走出卧室", "回到二楼客厅"],
                "invalidating_conditions": ["杯垫已收起"]
            },
            "status": "established",
            "evidence": [{"turn": 1}],
            "ready_since": null,
            "payoff_backoff_until_turn": null,
            "created_turn": 1
        },
        {
            "id": "hook-fallback",
            "event_id": "ev-2",
            "proposal": {
                "detail": "歪了一点的猫耳发箍",
                "existing_evidence": null,
                "future_direction": "饭后收拾餐桌时提醒扶正",
                "earliest_time": null,
                "required_conditions": [],
                "invalidating_conditions": []
            },
            "status": "established",
            "evidence": [],
            "ready_since": null,
            "payoff_backoff_until_turn": null,
            "created_turn": 2
        }
    ]);
    v31["drama"]["creative"]["proposal_rejections"] = serde_json::json!([
        {
            "turn": 3,
            "sources": ["audit"],
            "rejection": {
                "proposal_ref": "setup:hook-req:turn-3",
                "scope": "current_proposal",
                "faulty_premise": "premise",
                "basis": "basis",
                "future_impact": null
            },
            "original": {
                "reference": "setup:hook-req:turn-3",
                "kind": "setup",
                "owner_id": "hook-req",
                "content": {
                    "detail": "被拒伏笔",
                    "existing_evidence": null,
                    "future_direction": "原未来方向",
                    "earliest_time": null,
                    "required_conditions": ["次日清晨"],
                    "invalidating_conditions": ["次日取消"]
                }
            }
        }
    ]);
    db.execute(
        "INSERT INTO initial_documents VALUES('s','nekos.planning',31,?1)",
        [serde_json::to_string(&v31).unwrap()],
    )
    .unwrap();
    drop(db);

    let before = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(before.legacy_records, 1);
    assert!(before.issues.is_empty(), "{:?}", before.issues);
    apply(&path).unwrap();
    let after = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(after.legacy_records, 0);
    assert!(after.issues.is_empty(), "{:?}", after.issues);
    let db = Connection::open(&path).unwrap();
    let payload: String = db
        .query_row("SELECT payload_json FROM initial_documents", [], |r| {
            r.get(0)
        })
        .unwrap();
    let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(value["version"], 42);
    let hooks = value["drama"]["creative"]["hooks"].as_array().unwrap();
    assert!(hooks[0].get("proposal").is_none());
    assert!(hooks[0].get("event_id").is_none());
    assert_eq!(hooks[0]["payoff_miss_count"], 0);
    assert_eq!(hooks[0]["created_at"], "2026-10-01T00:00:00Z");
    assert!(hooks[1].get("proposal").is_none());
    assert!(hooks[1].get("event_id").is_none());
    assert_eq!(hooks[1]["payoff_miss_count"], 0);
    assert_eq!(hooks[1]["created_at"], "2026-10-01T00:00:00Z");
    assert!(
        value["drama"]["creative"]["proposal_rejections"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn migrates_planning_v32_to_v33_removes_actual_events_and_backfills_hook_created_at() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v32.sqlite3");
    let db = seed_current(&path);
    db.execute_batch(
        "INSERT INTO turns(id,session_id,parent_turn_id,request_id,turn_sequence,user_input,end_time,usage_json)
           VALUES('t1','s',NULL,'r1',1,'u1','2026-10-19T08:15:00Z','[]');
         INSERT INTO turns(id,session_id,parent_turn_id,request_id,turn_sequence,user_input,end_time,usage_json)
           VALUES('t2','s','t1','r2',2,'u2','2026-10-19T09:30:00Z','[]');
         UPDATE session_last_turns SET last_turn_id='t2' WHERE session_id='s';",
    )
    .unwrap();
    let mut v32: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/planning/v32.json")).unwrap();
    v32["drama"]["creative"]["events"] = serde_json::json!([{
        "id": "e1",
        "source_direction": null,
        "actors": ["香草"],
        "cause": "c",
        "matter": "m",
        "changes": [],
        "unresolved": [],
        "player_dependency": null,
        "status": "active",
        "evidence": []
    }]);
    v32["drama"]["creative"]["setup_attempted"] = serde_json::json!(["e1"]);
    v32["drama"]["creative"]["hooks"] = serde_json::json!([
        {
            "id": "h1",
            "event_id": "e1",
            "proposal": {
                "detail": "发箍歪了",
                "existing_evidence": {"turn": 1},
                "trigger_window": "照镜子时",
                "earliest_time": null
            },
            "status": "established",
            "evidence": [{"turn": 1}],
            "ready_since": null,
            "payoff_backoff_until_turn": null,
            "created_turn": 1
        },
        {
            "id": "h2",
            "event_id": "e1",
            "proposal": {
                "detail": "新细节",
                "existing_evidence": null,
                "trigger_window": "稍后回房时",
                "earliest_time": null
            },
            "status": "established",
            "evidence": [{"turn": 2}],
            "ready_since": null,
            "payoff_backoff_until_turn": null,
            "created_turn": 99
        }
    ]);
    v32["drama"]["through_time"] = serde_json::json!("2026-10-19T09:30:00Z");
    db.execute(
        "INSERT INTO commit_documents VALUES('t2','nekos.planning',32,?1)",
        [serde_json::to_string(&v32).unwrap()],
    )
    .unwrap();
    drop(db);

    let before = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(before.legacy_records, 1);
    assert!(before.issues.is_empty(), "{:?}", before.issues);
    apply(&path).unwrap();
    let after = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(after.legacy_records, 0);
    assert!(after.issues.is_empty(), "{:?}", after.issues);

    let db = Connection::open(&path).unwrap();
    let (version, payload): (u32, String) = db
        .query_row(
            "SELECT version, payload_json FROM commit_documents WHERE turn_id='t2' AND kind='nekos.planning'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(version, 42);
    let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(value["version"], 42);
    let creative = &value["drama"]["creative"];
    assert!(creative.get("events").is_none());
    assert!(creative.get("setup_attempted").is_none());
    assert_eq!(creative["last_setup_turn"], serde_json::json!(2));
    let hooks = creative["hooks"].as_array().unwrap();
    assert!(hooks[0].get("event_id").is_none());
    assert!(hooks[0].get("proposal").is_none());
    assert_eq!(hooks[0]["payoff_miss_count"], 0);
    assert_eq!(hooks[0]["created_at"], "2026-10-19T08:15:00Z");
    assert!(hooks[1].get("event_id").is_none());
    assert!(hooks[1].get("proposal").is_none());
    assert_eq!(hooks[1]["payoff_miss_count"], 0);
    assert_eq!(hooks[1]["created_at"], "2026-10-19T09:30:00Z");
}

#[test]
fn migrates_planning_v33_to_v34_removes_trigger_window_and_initializes_payoff_miss_count() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v33.sqlite3");
    let db = seed_current(&path);
    let mut v33: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/planning/v33.json")).unwrap();
    v33["drama"]["creative"]["hooks"] = serde_json::json!([{
        "id": "hook-t96-97",
        "proposal": {
            "detail": "桂把确认奶油的约定记到打烊后",
            "existing_evidence": {"turn": 96},
            "trigger_window": "晚上打烊后众人回二楼休息时",
            "earliest_time": "2026-09-04T20:00:00+09:00"
        },
        "status": "established",
        "evidence": [{"turn": 96}],
        "ready_since": null,
        "payoff_backoff_until_turn": null,
        "created_turn": 97,
        "created_at": "2026-09-04T12:35:00+09:00"
    }]);
    v33["drama"]["creative"]["proposal_rejections"] = serde_json::json!([{
        "turn": 78,
        "sources": ["continuity_reality"],
        "rejection": {
            "proposal_ref": "setup:hook-t77-78:turn-78",
            "scope": "current_proposal",
            "faulty_premise": "premise",
            "basis": "basis",
            "future_impact": null
        },
        "original": {
            "reference": "setup:hook-t77-78:turn-78",
            "kind": "setup",
            "owner_id": "hook-t77-78",
            "content": {
                "detail": "被拒伏笔",
                "existing_evidence": null,
                "trigger_window": "稍后",
                "earliest_time": null
            }
        }
    }]);
    db.execute(
        "INSERT INTO initial_documents VALUES('s','nekos.planning',33,?1)",
        [serde_json::to_string(&v33).unwrap()],
    )
    .unwrap();
    drop(db);

    let before = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(before.legacy_records, 1);
    assert!(before.issues.is_empty(), "{:?}", before.issues);
    apply(&path).unwrap();
    let after = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(after.legacy_records, 0);
    assert!(after.issues.is_empty(), "{:?}", after.issues);

    let db = Connection::open(&path).unwrap();
    let (version, payload): (u32, String) = db
        .query_row(
            "SELECT version, payload_json FROM initial_documents WHERE session_id='s' AND kind='nekos.planning'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(version, 42);
    let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(value["version"], 42);
    let hook = &value["drama"]["creative"]["hooks"][0];
    assert!(hook.get("proposal").is_none());
    assert_eq!(hook["detail"], "桂把确认奶油的约定记到打烊后");
    assert_eq!(hook["earliest_time"], "2026-09-04T20:00:00+09:00");
    assert_eq!(hook["payoff_miss_count"], 0);
    assert!(
        value["drama"]["creative"]["proposal_rejections"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn migrates_planning_v34_to_v35_upgrades_comedy_opening_to_buildup_punch_aftershock() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v34.sqlite3");
    let db = seed_current(&path);
    let mut v34: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/planning/v34.json")).unwrap();
    let legacy_opening = |setup: &str, foil: serde_json::Value, key_line: &str, sel: serde_json::Value| {
        serde_json::json!({
            "mode": "closing",
            "setup": setup,
            "foil_or_ally": foil,
            "key_line": key_line,
            "new_details": [],
            "actors": ["香草", "时雨"],
            "selection_actors": sel,
            "unresolved": "收束",
            "gag_premise": null
        })
    };
    v34["drama"]["directions"] = serde_json::json!([{
        "direction": {
            "id": "dir-live",
            "selections": [],
            "created_turn": 2,
            "created_at": "2026-09-04T12:00:00+09:00",
            "status": "pending",
            "evidence": [],
            "reason": ""
        },
        "opening": legacy_opening("live-setup", serde_json::json!("live-foil"), "live-key", serde_json::json!(["香草"]))
    }]);
    v34["drama"]["ended"] = serde_json::json!([{
        "direction": {
            "direction": {
                "id": "dir-ended",
                "selections": [],
                "created_turn": 1,
                "created_at": "2026-09-04T11:00:00+09:00",
                "status": "completed",
                "evidence": [],
                "reason": ""
            },
            "opening": legacy_opening("ended-setup", serde_json::Value::Null, "ended-key", serde_json::json!(["香草"]))
        },
        "exit": "completed",
        "turn": 2,
        "reason": "done"
    }]);
    v34["drama"]["creative"]["selected_comedy_beat"] = serde_json::json!({
        "id": "reactive-turn-3",
        "kind": "reactive",
        "opening": legacy_opening("beat-setup", serde_json::json!("beat-foil"), "beat-key", serde_json::json!([]))
    });
    v34["drama"]["creative"]["proposal_rejections"] = serde_json::json!([{
        "turn": 3,
        "sources": ["continuity_reality"],
        "rejection": {
            "proposal_ref": "reactive:reactive-turn-3:turn-3",
            "scope": "current_proposal",
            "faulty_premise": "premise",
            "basis": "basis",
            "future_impact": null
        },
        "original": {
            "reference": "reactive:reactive-turn-3:turn-3",
            "kind": "reactive_comedy",
            "owner_id": "reactive-turn-3",
            "content": legacy_opening("rej-setup", serde_json::json!("rej-foil"), "rej-key", serde_json::json!([]))
        }
    }]);
    db.execute(
        "INSERT INTO initial_documents VALUES('s','nekos.planning',34,?1)",
        [serde_json::to_string(&v34).unwrap()],
    )
    .unwrap();
    drop(db);

    let before = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(before.legacy_records, 1);
    assert!(before.issues.is_empty(), "{:?}", before.issues);
    apply(&path).unwrap();
    let after = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(after.legacy_records, 0);
    assert!(after.issues.is_empty(), "{:?}", after.issues);

    let db = Connection::open(&path).unwrap();
    let (version, payload): (u32, String) = db
        .query_row(
            "SELECT version, payload_json FROM initial_documents WHERE session_id='s' AND kind='nekos.planning'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(version, 42);
    let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(value["version"], 42);
    let check_slot =
        |slot: &serde_json::Value, buildup: &str, punch: &str, aftershock: serde_json::Value| {
            assert_eq!(slot["buildup"], buildup);
            assert_eq!(slot["punch"], punch);
            assert_eq!(slot["aftershock"], aftershock);
            assert!(slot["unresolved"].is_null());
            assert!(slot.get("new_details").is_none());
            assert!(slot.get("setup").is_none());
            assert!(slot.get("foil_or_ally").is_none());
            assert!(slot.get("key_line").is_none());
        };
    assert!(value["drama"]["directions"][0].get("opening").is_none());
    assert!(
        value["drama"]["ended"][0]["direction"]
            .get("opening")
            .is_none()
    );
    assert!(value["drama"]["creative"]["selected_comedy_beat"].is_null());
    check_slot(&value["drama"]["creative"]["proposal_rejections"][0]["original"]["content"], "rej-setup", "rej-key", serde_json::json!("rej-foil"));
}

#[test]
fn migrates_planning_v35_to_v36_backfills_offscreen_timing_and_stint_trajectory_across_branches_and_jumps() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v35-backfill.sqlite3");
    let db = seed_current(&path);
    // seed_current creates session 's' with initial_time '2026-10-01T00:00:00Z'.
    let make_v35 = |through: Option<&str>, fg: &[&str], actors: &[(&str, &str, &str)]| {
        let mut doc: serde_json::Value =
            serde_json::from_str(include_str!("fixtures/planning/v35.json")).unwrap();
        doc["through_time"] = through.map_or(serde_json::Value::Null, |t| serde_json::json!(t));
        doc["background"]["foreground"] = serde_json::json!(fg);
        let mut map = serde_json::Map::new();
        for &(name, loc, act) in actors {
            map.insert(
                name.to_owned(),
                serde_json::json!({"actor": name, "location": loc, "action": act}),
            );
        }
        doc["background"]["actors"] = serde_json::Value::Object(map);
        serde_json::to_string(&doc).unwrap()
    };

    // Initial planning doc on 's' has actor '时雨' already offscreen at initial_time.
    db.execute(
        "INSERT INTO initial_documents VALUES('s','nekos.planning',35,?1)",
        [make_v35(
            None,
            &["草莓"],
            &[("时雨", "旗杆旁", "收好摊位旗帜")],
        )],
    )
    .unwrap();

    // Linear main trunk t1..t6 on session 's'.
    let main_turns = [
        ("t1", "s", None, 1, "2026-10-01T00:02:00Z"),
        ("t2", "s", Some("t1"), 2, "2026-10-01T00:05:00Z"),
        ("t3", "s", Some("t2"), 3, "2026-10-01T00:10:00Z"),
        ("t4", "s", Some("t3"), 4, "2026-10-01T00:12:00Z"),
        ("t5", "s", Some("t4"), 5, "2026-10-01T00:15:00Z"),
        ("t6", "s", Some("t5"), 6, "2026-10-01T01:05:00Z"),
    ];
    for (id, sid, parent, seq, end_time) in main_turns {
        db.execute(
            "INSERT INTO turns(id,session_id,parent_turn_id,request_id,turn_sequence,user_input,end_time,usage_json)
             VALUES(?1,?2,?3,?4,?5,'input',?6,'[]')",
            nekos_storage_schema::rusqlite::params![id, sid, parent, format!("r-{id}"), seq, end_time],
        )
        .unwrap();
    }

    // Forked sessions 's_fork' and 's_tomb' both branching off turn 't3'.
    for fork_sid in ["s_fork", "s_tomb"] {
        db.execute(
            "INSERT INTO sessions(id,player_character,initial_time,parent_session_id,parent_session_last_turn_id)
             VALUES(?1,'嘉祥','2026-10-01T00:00:00Z','s','t3')",
            [fork_sid],
        )
        .unwrap();
        db.execute(
            "INSERT INTO initial_documents VALUES(?1,'nekos.planning',35,?2)",
            nekos_storage_schema::rusqlite::params![
                fork_sid,
                make_v35(None, &["草莓"], &[("时雨", "旗杆旁", "收好摊位旗帜")]),
            ],
        )
        .unwrap();
    }
    let fork_turns = [
        ("t4b", "s_fork", Some("t3"), 4, "2026-10-01T00:14:00Z"),
        ("t5b", "s_fork", Some("t4b"), 5, "2026-10-01T00:18:00Z"),
        ("t6b", "s_fork", Some("t5b"), 6, "2026-10-01T00:22:00Z"),
        ("t4c", "s_tomb", Some("t3"), 4, "2026-10-01T00:13:00Z"),
        ("t5c", "s_tomb", Some("t4c"), 5, "2026-10-01T00:16:00Z"),
    ];
    for (id, sid, parent, seq, end_time) in fork_turns {
        db.execute(
            "INSERT INTO turns(id,session_id,parent_turn_id,request_id,turn_sequence,user_input,end_time,usage_json)
             VALUES(?1,?2,?3,?4,?5,'input',?6,'[]')",
            nekos_storage_schema::rusqlite::params![id, sid, parent, format!("r-{id}"), seq, end_time],
        )
        .unwrap();
    }
    db.execute(
        "INSERT INTO session_last_turns(session_id,last_turn_id) VALUES('s_fork','t6b'),('s_tomb','t5c')",
        [],
    )
    .unwrap();

    // t1 (normal, settled=00:00): 时雨 unchanged from initial; 草莓 enters offscreen.
    db.execute(
        "INSERT INTO commit_documents VALUES('t1','nekos.planning',35,?1)",
        [make_v35(
            Some("2026-10-01T00:00:00Z"),
            &[],
            &[
                ("时雨", "旗杆旁", "收好摊位旗帜"),
                ("草莓", "投沙包摊", "投出第一枚沙包"),
            ],
        )],
    )
    .unwrap();
    // t2 (normal, settled=00:02): 草莓 echoes identical (location, action) -> updated_at stays 00:00, prior_updates empty.
    db.execute(
        "INSERT INTO commit_documents VALUES('t2','nekos.planning',35,?1)",
        [make_v35(
            Some("2026-10-01T00:02:00Z"),
            &[],
            &[
                ("时雨", "旗杆旁", "收好摊位旗帜"),
                ("草莓", "投沙包摊", "投出第一枚沙包"),
            ],
        )],
    )
    .unwrap();
    // t3 (normal, settled=00:05): 草莓 advances action; 时雨 stays frozen since 00:00.
    db.execute(
        "INSERT INTO commit_documents VALUES('t3','nekos.planning',35,?1)",
        [make_v35(
            Some("2026-10-01T00:05:00Z"),
            &[],
            &[
                ("时雨", "旗杆旁", "收好摊位旗帜"),
                ("草莓", "投沙包摊", "赢下小灯塔挂件准备收袋"),
            ],
        )],
    )
    .unwrap();
    // t4 (normal, settled=00:10): 草莓 enters foreground -> removed from offscreen actors.
    db.execute(
        "INSERT INTO commit_documents VALUES('t4','nekos.planning',35,?1)",
        [make_v35(
            Some("2026-10-01T00:10:00Z"),
            &["草莓"],
            &[("时雨", "旗杆旁", "收好摊位旗帜")],
        )],
    )
    .unwrap();
    // t5 (normal, settled=00:12): 草莓 exits foreground again -> starts fresh stint at 00:12.
    db.execute(
        "INSERT INTO commit_documents VALUES('t5','nekos.planning',35,?1)",
        [make_v35(
            Some("2026-10-01T00:12:00Z"),
            &[],
            &[
                ("时雨", "旗杆旁", "收好摊位旗帜"),
                ("草莓", "长椅旁", "拆开小灯塔袋子看"),
            ],
        )],
    )
    .unwrap();
    // t6 (time jump! settled=01:00 > t5.end_time=00:15): resets both 时雨 and 草莓.
    db.execute(
        "INSERT INTO commit_documents VALUES('t6','nekos.planning',35,?1)",
        [make_v35(
            Some("2026-10-01T01:00:00Z"),
            &[],
            &[
                ("时雨", "咖啡厅门口", "点人数准备回店"),
                ("草莓", "咖啡厅门口", "抱着战利品袋子等集合"),
            ],
        )],
    )
    .unwrap();
    // Forked branch t4b (settled=00:10 == t3.end_time): 草莓 stays offscreen and moves to 套圈摊.
    db.execute(
        "INSERT INTO commit_documents VALUES('t4b','nekos.planning',35,?1)",
        [make_v35(
            Some("2026-10-01T00:10:00Z"),
            &[],
            &[
                ("时雨", "旗杆旁", "收好摊位旗帜"),
                ("草莓", "套圈摊", "拿套圈瞄准奖品"),
            ],
        )],
    )
    .unwrap();
    // t5b is SPARSE (no commit_documents row) -> t6b must inherit t4b's actors!
    // t6b (settled=00:18 == t5b.end_time): 草莓 advances again -> should have 2 prior_updates (t1 + t3 + t4b => 3!).
    db.execute(
        "INSERT INTO commit_documents VALUES('t6b','nekos.planning',35,?1)",
        [make_v35(
            Some("2026-10-01T00:18:00Z"),
            &[],
            &[
                ("时雨", "旗杆旁", "收好摊位旗帜"),
                ("草莓", "回程小径", "提着灯塔和套圈奖品走回来"),
            ],
        )],
    )
    .unwrap();
    // Tombstone branch: t4c has NULL payload tombstone -> t5c starts fresh without inheriting t3.
    db.execute(
        "INSERT INTO commit_documents VALUES('t4c','nekos.planning',35,NULL)",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO commit_documents VALUES('t5c','nekos.planning',35,?1)",
        [make_v35(
            Some("2026-10-01T00:13:00Z"),
            &[],
            &[("草莓", "投沙包摊", "赢下小灯塔挂件准备收袋")],
        )],
    )
    .unwrap();
    drop(db);

    let before = nekos_storage_migrate::audit(&path).unwrap();
    assert!(before.issues.is_empty(), "{:?}", before.issues);
    assert_eq!(before.legacy_records, 13);

    apply(&path).unwrap();
    let after = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(after.legacy_records, 0);
    assert!(after.issues.is_empty(), "{:?}", after.issues);

    // Idempotent second apply creates no extra backup.
    let backups_after_first = backup_paths(dir.path()).len();
    apply(&path).unwrap();
    assert_eq!(backup_paths(dir.path()).len(), backups_after_first);

    let db = Connection::open(&path).unwrap();
    let read_commit = |tid: &str| -> serde_json::Value {
        let (ver, raw): (u32, String) = db
            .query_row(
                "SELECT version, payload_json FROM commit_documents WHERE turn_id=?1 AND kind='nekos.planning'",
                [tid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(ver, 42);
        serde_json::from_str(&raw).unwrap()
    };

    // t2: identical echo kept updated_at=00:00 and empty prior_updates, stripped legacy "actor" key.
    let v_t2 = read_commit("t2");
    assert!(v_t2["background"]["actors"]["草莓"].get("actor").is_none());
    assert_eq!(v_t2["background"]["actors"]["草莓"]["offscreen_since"], "2026-10-01T00:00:00Z");
    assert_eq!(v_t2["background"]["actors"]["草莓"]["updated_at"], "2026-10-01T00:00:00Z");
    assert_eq!(v_t2["background"]["actors"]["草莓"]["prior_updates"], serde_json::json!([]));

    // t3: 草莓 records 1 prior_update from 00:00; 时雨 remains frozen at 00:00.
    let v_t3 = read_commit("t3");
    assert_eq!(v_t3["background"]["actors"]["草莓"]["offscreen_since"], "2026-10-01T00:00:00Z");
    assert_eq!(v_t3["background"]["actors"]["草莓"]["updated_at"], "2026-10-01T00:05:00Z");
    assert_eq!(
        v_t3["background"]["actors"]["草莓"]["prior_updates"],
        serde_json::json!([{"at": "2026-10-01T00:00:00Z", "location": "投沙包摊", "action": "投出第一枚沙包"}])
    );
    assert_eq!(v_t3["background"]["actors"]["时雨"]["offscreen_since"], "2026-10-01T00:00:00Z");
    assert_eq!(v_t3["background"]["actors"]["时雨"]["updated_at"], "2026-10-01T00:00:00Z");

    // t5: 草莓 returned from foreground at t4 and exited again -> fresh stint at 00:12.
    let v_t5 = read_commit("t5");
    assert_eq!(v_t5["background"]["actors"]["草莓"]["offscreen_since"], "2026-10-01T00:12:00Z");
    assert_eq!(v_t5["background"]["actors"]["草莓"]["updated_at"], "2026-10-01T00:12:00Z");
    assert_eq!(v_t5["background"]["actors"]["草莓"]["prior_updates"], serde_json::json!([]));
    assert_eq!(v_t5["background"]["actors"]["时雨"]["updated_at"], "2026-10-01T00:00:00Z");

    // t6: time jump resets both actors to 01:00 and clears prior_updates.
    let v_t6 = read_commit("t6");
    for name in ["时雨", "草莓"] {
        assert_eq!(v_t6["background"]["actors"][name]["offscreen_since"], "2026-10-01T01:00:00Z");
        assert_eq!(v_t6["background"]["actors"][name]["updated_at"], "2026-10-01T01:00:00Z");
        assert_eq!(v_t6["background"]["actors"][name]["prior_updates"], serde_json::json!([]));
    }

    // Forked branch t6b inherited t3 -> t4b -> sparse t5b -> t6b independently of main trunk t4..t6!
    let fork_tip = read_commit("t6b");
    assert_eq!(fork_tip["background"]["actors"]["草莓"]["offscreen_since"], "2026-10-01T00:00:00Z");
    assert_eq!(fork_tip["background"]["actors"]["草莓"]["updated_at"], "2026-10-01T00:18:00Z");
    assert_eq!(
        fork_tip["background"]["actors"]["草莓"]["prior_updates"],
        serde_json::json!([
            {"at": "2026-10-01T00:00:00Z", "location": "投沙包摊", "action": "投出第一枚沙包"},
            {"at": "2026-10-01T00:05:00Z", "location": "投沙包摊", "action": "赢下小灯塔挂件准备收袋"},
            {"at": "2026-10-01T00:10:00Z", "location": "套圈摊", "action": "拿套圈瞄准奖品"}
        ])
    );

    // Tombstone t4c upgraded to version 42 and cleared inherited actors for t5c.
    let tomb_ver: u32 = db
        .query_row(
            "SELECT version FROM commit_documents WHERE turn_id='t4c' AND kind='nekos.planning'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(tomb_ver, 42);
    let tombstone_descendant = read_commit("t5c");
    assert_eq!(tombstone_descendant["background"]["actors"]["草莓"]["offscreen_since"], "2026-10-01T00:13:00Z");
    assert_eq!(tombstone_descendant["background"]["actors"]["草莓"]["updated_at"], "2026-10-01T00:13:00Z");
    assert_eq!(tombstone_descendant["background"]["actors"]["草莓"]["prior_updates"], serde_json::json!([]));
}

fn historical_ready_hook() -> serde_json::Value {
    serde_json::json!({
        "id": "hook-1",
        "proposal": {"detail": "先前的约定", "earliest_time": null},
        "status": "ready", "evidence": [], "ready_since": 2,
        "payoff_backoff_until_turn": null, "payoff_miss_count": 0,
        "created_turn": 1, "created_at": "2026-09-04T10:00:00+09:00"
    })
}

#[test]
fn migrates_planning_v36_to_v37_strips_payoff_opening_unresolved_and_preserves_comedy_unresolved() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v36-payoff-unresolved.sqlite3");
    let db = seed_current(&path);
    let mut v36: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/planning/v36.json")).unwrap();
    v36["drama"]["creative"]["hooks"] = serde_json::json!([historical_ready_hook()]);
    v36["drama"]["creative"]["selected_payoff"] = serde_json::json!("hook-1");
    v36["drama"]["creative"]["payoff_opening"] = serde_json::json!({
        "beginning": "巧克力拿起柜台上的旧糖纸问起刚才的糖盒",
        "new_details": ["糖纸边角卷起"],
        "actors": ["巧克力", "香草"],
        "selection_actors": ["巧克力"],
        "unresolved": "巧克力怎么处理这张糖纸"
    });
    v36["drama"]["creative"]["proposal_rejections"] = serde_json::json!([
        {
            "turn": 5,
            "sources": ["continuity_reality"],
            "rejection": {
                "proposal_ref": "payoff:hook-1:turn-5",
                "scope": "current_proposal",
                "faulty_premise": "premise",
                "basis": "basis",
                "future_impact": null
            },
            "original": {
                "reference": "payoff:hook-1:turn-5",
                "kind": "payoff",
                "owner_id": "hook-1",
                "content": {
                    "beginning": "旧回收开端",
                    "new_details": [],
                    "actors": ["巧克力"],
                    "selection_actors": ["巧克力"],
                    "unresolved": "旧未决事项"
                }
            }
        },
        {
            "turn": 5,
            "sources": ["continuity_reality"],
            "rejection": {
                "proposal_ref": "opening:dir-1:turn-5",
                "scope": "current_proposal",
                "faulty_premise": "premise",
                "basis": "basis",
                "future_impact": null
            },
            "original": {
                "reference": "opening:dir-1:turn-5",
                "kind": "opening",
                "owner_id": "dir-1",
                "content": {
                    "mode": "volley",
                    "buildup": "起手",
                    "punch": "爆点",
                    "aftershock": null,
                    "new_details": [],
                    "actors": ["巧克力", "香草"],
                    "selection_actors": ["巧克力"],
                    "unresolved": "香草怎么拆台",
                    "gag_premise": null
                }
            }
        }
    ]);
    db.execute(
        "INSERT INTO initial_documents VALUES('s','nekos.planning',36,?1)",
        [serde_json::to_string(&v36).unwrap()],
    )
    .unwrap();
    drop(db);

    let before = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(before.legacy_records, 1);
    assert!(before.issues.is_empty(), "{:?}", before.issues);
    apply(&path).unwrap();
    let after = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(after.legacy_records, 0);
    assert!(after.issues.is_empty(), "{:?}", after.issues);

    let db = Connection::open(&path).unwrap();
    let (version, payload): (u32, String) = db
        .query_row(
            "SELECT version, payload_json FROM initial_documents WHERE session_id='s' AND kind='nekos.planning'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(version, 42);
    let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(value["version"], 42);
    assert_eq!(value["drama"]["creative"]["selected_payoff"], "hook-1");
    assert!(value["drama"]["creative"].get("payoff_opening").is_none());
    let rejections = value["drama"]["creative"]["proposal_rejections"]
        .as_array()
        .unwrap();
    assert!(
        rejections[0]["original"]["content"]
            .get("unresolved")
            .is_none()
    );
    assert!(
        rejections[0]["original"]["content"]
            .get("new_details")
            .is_none()
    );
    assert_eq!(rejections[0]["original"]["content"]["source"], "archived");
    assert_eq!(rejections[0]["original"]["content"]["cue"], "旧回收开端");
    assert_eq!(rejections[1]["original"]["content"]["unresolved"], "香草怎么拆台");
    assert!(rejections[1]["original"]["content"].get("new_details").is_none());

    // Current format rejects legacy payoff_opening carrying unresolved.
    let bad_path = dir.path().join("v37-legacy-payoff-unresolved.sqlite3");
    let bad_db = seed_current(&bad_path);
    let mut bad_v37 = v36;
    bad_v37["version"] = serde_json::json!(37);
    bad_db
        .execute(
            "INSERT INTO initial_documents VALUES('s','nekos.planning',37,?1)",
            [serde_json::to_string(&bad_v37).unwrap()],
        )
        .unwrap();
    drop(bad_db);
    assert!(!nekos_storage_migrate::audit(&bad_path).unwrap().issues.is_empty());
    assert!(apply(&bad_path).is_err());
}

#[test]
fn migrates_planning_v37_to_v38_clears_closing_unresolved_strips_new_details_and_renames_payoff_cue() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v37-to-v38.sqlite3");
    let db = seed_current(&path);
    let mut v37: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/planning/v37.json")).unwrap();
    let comedy_v37 = |mode: &str, unresolved: &str, sel: serde_json::Value| {
        serde_json::json!({
            "mode": mode,
            "buildup": "蓄势",
            "punch": "爆点",
            "aftershock": "补刀",
            "new_details": ["冗余细节"],
            "actors": ["巧克力", "香草"],
            "selection_actors": sel,
            "unresolved": unresolved,
            "gag_premise": if mode == "volley" { serde_json::json!("前提") } else { serde_json::Value::Null }
        })
    };
    v37["drama"]["directions"] = serde_json::json!([{
        "direction": {
            "id": "dir-live",
            "selections": [],
            "created_turn": 2,
            "created_at": "2026-09-04T12:00:00+09:00",
            "status": "pending",
            "evidence": [],
            "reason": ""
        },
        "opening": comedy_v37("closing", "本拍收束", serde_json::json!(["巧克力"]))
    }]);
    v37["drama"]["ended"] = serde_json::json!([{
        "direction": {
            "direction": {
                "id": "dir-ended",
                "selections": [],
                "created_turn": 1,
                "created_at": "2026-09-04T11:00:00+09:00",
                "status": "completed",
                "evidence": [],
                "reason": ""
            },
            "opening": comedy_v37("volley", "香草如何接招", serde_json::json!(["巧克力"]))
        },
        "exit": "completed",
        "turn": 2,
        "reason": "done"
    }]);
    v37["drama"]["creative"]["hooks"] = serde_json::json!([historical_ready_hook()]);
    v37["drama"]["creative"]["selected_payoff"] = serde_json::json!("hook-1");
    v37["drama"]["creative"]["payoff_opening"] = serde_json::json!({
        "beginning": "草莓借茶单话题问闻茶叶",
        "new_details": ["茶罐盖微松"],
        "actors": ["草莓", "枫"],
        "selection_actors": ["草莓"]
    });
    v37["drama"]["creative"]["selected_comedy_beat"] = serde_json::json!({
        "id": "escalation-turn-3",
        "kind": "escalation",
        "gag_id": "gag-1",
        "opening": comedy_v37("closing", "本拍收束", serde_json::json!([]))
    });
    v37["drama"]["creative"]["proposal_rejections"] = serde_json::json!([
        {
            "turn": 3,
            "sources": ["continuity_reality"],
            "rejection": {
                "proposal_ref": "payoff:hook-1:turn-3",
                "scope": "current_proposal",
                "faulty_premise": "premise",
                "basis": "basis",
                "future_impact": null
            },
            "original": {
                "reference": "payoff:hook-1:turn-3",
                "kind": "payoff",
                "owner_id": "hook-1",
                "content": {
                    "beginning": "被拒切入",
                    "new_details": ["旧细节"],
                    "actors": ["草莓"],
                    "selection_actors": ["草莓"]
                }
            }
        },
        {
            "turn": 3,
            "sources": ["continuity_reality"],
            "rejection": {
                "proposal_ref": "reactive:reactive-turn-3:turn-3",
                "scope": "current_proposal",
                "faulty_premise": "premise",
                "basis": "basis",
                "future_impact": null
            },
            "original": {
                "reference": "reactive:reactive-turn-3:turn-3",
                "kind": "reactive_comedy",
                "owner_id": "reactive-turn-3",
                "content": comedy_v37("closing", "强行岔开", serde_json::json!([]))
            }
        }
    ]);
    db.execute(
        "INSERT INTO initial_documents VALUES('s','nekos.planning',37,?1)",
        [serde_json::to_string(&v37).unwrap()],
    )
    .unwrap();
    drop(db);

    let before = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(before.legacy_records, 1);
    assert!(before.issues.is_empty(), "{:?}", before.issues);
    apply(&path).unwrap();
    let after = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(after.legacy_records, 0);
    assert!(after.issues.is_empty(), "{:?}", after.issues);

    let db = Connection::open(&path).unwrap();
    let (version, payload): (u32, String) = db
        .query_row(
            "SELECT version, payload_json FROM initial_documents WHERE session_id='s' AND kind='nekos.planning'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(version, 42);
    let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(value["version"], 42);
    assert!(value["drama"]["directions"][0].get("opening").is_none());
    assert!(
        value["drama"]["ended"][0]["direction"]
            .get("opening")
            .is_none()
    );
    assert_eq!(value["drama"]["creative"]["selected_payoff"], "hook-1");
    assert!(value["drama"]["creative"].get("payoff_opening").is_none());
    assert!(value["drama"]["creative"]["selected_comedy_beat"]["opening"]["unresolved"].is_null());
    assert!(
        value["drama"]["creative"]["selected_comedy_beat"]["opening"]
            .get("new_details")
            .is_none()
    );
    let rejections = value["drama"]["creative"]["proposal_rejections"]
        .as_array()
        .unwrap();
    assert_eq!(rejections[0]["original"]["content"]["source"], "archived");
    assert_eq!(rejections[0]["original"]["content"]["cue"], "被拒切入");
    assert!(rejections[0]["original"]["content"].get("beginning").is_none());
    assert!(rejections[0]["original"]["content"].get("new_details").is_none());
    assert!(rejections[1]["original"]["content"]["unresolved"].is_null());
    assert!(rejections[1]["original"]["content"].get("new_details").is_none());

    // Current format rejects closing comedy with non-null unresolved, legacy new_details, or legacy beginning.
    for (name, mut invalid) in [
        ("v38-closing-unresolved.sqlite3", value.clone()),
        ("v38-new-details.sqlite3", value.clone()),
        ("v38-payoff-beginning.sqlite3", value),
    ] {
        match name {
            "v38-closing-unresolved.sqlite3" => {
                invalid["drama"]["creative"]["selected_comedy_beat"]["opening"]["unresolved"] =
                    serde_json::json!("残留敞口");
            }
            "v38-new-details.sqlite3" => {
                invalid["drama"]["creative"]["selected_comedy_beat"]["opening"]["new_details"] =
                    serde_json::json!([]);
            }
            _ => {
                invalid["drama"]["creative"]["proposal_rejections"][0]["original"]["content"]["beginning"] =
                    serde_json::json!("旧字段");
            }
        }
        let bad_path = dir.path().join(name);
        let bad_db = seed_current(&bad_path);
        bad_db
            .execute(
                "INSERT INTO initial_documents VALUES('s','nekos.planning',42,?1)",
                [serde_json::to_string(&invalid).unwrap()],
            )
            .unwrap();
        drop(bad_db);
        assert!(!nekos_storage_migrate::audit(&bad_path).unwrap().issues.is_empty());
        assert!(apply(&bad_path).is_err());
    }
}

#[test]
fn migrates_planning_v38_to_v39_removes_proposed_hooks_setup_rejections_and_flattens_hook_fields() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v38-to-v39.sqlite3");
    let db = seed_current(&path);
    let mut v38: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/planning/v38.json")).unwrap();
    v38["drama"]["creative"]["hooks"] = serde_json::json!([
        {
            "id": "hook-proposed",
            "proposal": {
                "detail": "巧克力嘴角沾了巧克力酱",
                "existing_evidence": null,
                "earliest_time": null
            },
            "status": "proposed",
            "evidence": [],
            "ready_since": null,
            "payoff_backoff_until_turn": null,
            "payoff_miss_count": 0,
            "created_turn": 4,
            "created_at": "2026-09-04T12:00:00+09:00"
        },
        {
            "id": "hook-established",
            "proposal": {
                "detail": "枫约回店后拿茶叶给草莓闻香",
                "existing_evidence": {"turn": 2},
                "earliest_time": "2026-09-04T15:00:00+09:00"
            },
            "status": "established",
            "evidence": [{"turn": 2}],
            "ready_since": null,
            "payoff_backoff_until_turn": null,
            "payoff_miss_count": 0,
            "created_turn": 3,
            "created_at": "2026-09-04T11:30:00+09:00"
        },
        {
            "id": "hook-invalidated-null",
            "proposal": {
                "detail": "旧空杯水渍",
                "existing_evidence": null,
                "earliest_time": null
            },
            "status": "invalidated",
            "evidence": [],
            "ready_since": null,
            "payoff_backoff_until_turn": null,
            "payoff_miss_count": 0,
            "created_turn": 2,
            "created_at": "2026-09-04T11:00:00+09:00"
        }
    ]);
    v38["drama"]["creative"]["proposal_rejections"] = serde_json::json!([
        {
            "turn": 4,
            "sources": ["continuity_reality"],
            "rejection": {
                "proposal_ref": "setup:hook-proposed:turn-4",
                "scope": "current_proposal",
                "faulty_premise": "premise",
                "basis": "basis",
                "future_impact": null
            },
            "original": {
                "reference": "setup:hook-proposed:turn-4",
                "kind": "setup",
                "owner_id": "hook-proposed",
                "content": {
                    "detail": "巧克力嘴角沾了巧克力酱",
                    "existing_evidence": null,
                    "earliest_time": null
                }
            }
        },
        {
            "turn": 3,
            "sources": ["continuity_reality"],
            "rejection": {
                "proposal_ref": "payoff:hook-established:turn-3",
                "scope": "current_proposal",
                "faulty_premise": "premise",
                "basis": "basis",
                "future_impact": null
            },
            "original": {
                "reference": "payoff:hook-established:turn-3",
                "kind": "payoff",
                "owner_id": "hook-established",
                "content": {
                    "cue": "草莓借茶单话题问闻茶叶",
                    "actors": ["草莓", "枫"],
                    "selection_actors": ["草莓"]
                }
            }
        }
    ]);
    db.execute(
        "INSERT INTO initial_documents VALUES('s','nekos.planning',38,?1)",
        [serde_json::to_string(&v38).unwrap()],
    )
    .unwrap();
    drop(db);

    let before = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(before.legacy_records, 1);
    assert!(before.issues.is_empty(), "{:?}", before.issues);
    apply(&path).unwrap();
    let after = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(after.legacy_records, 0);
    assert!(after.issues.is_empty(), "{:?}", after.issues);

    let db = Connection::open(&path).unwrap();
    let (version, payload): (u32, String) = db
        .query_row(
            "SELECT version, payload_json FROM initial_documents WHERE session_id='s' AND kind='nekos.planning'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(version, 42);
    let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(value["version"], 42);
    let hooks = value["drama"]["creative"]["hooks"].as_array().unwrap();
    assert_eq!(hooks.len(), 2);
    assert_eq!(hooks[0]["id"], "hook-established");
    assert_eq!(hooks[0]["detail"], "枫约回店后拿茶叶给草莓闻香");
    assert_eq!(hooks[0]["earliest_time"], "2026-09-04T15:00:00+09:00");
    assert!(hooks[0].get("proposal").is_none());
    assert_eq!(hooks[1]["id"], "hook-invalidated-null");
    assert_eq!(hooks[1]["detail"], "旧空杯水渍");
    assert!(hooks[1]["earliest_time"].is_null());
    let rejections = value["drama"]["creative"]["proposal_rejections"]
        .as_array()
        .unwrap();
    assert_eq!(rejections.len(), 1);
    assert_eq!(rejections[0]["original"]["kind"], "payoff");

    // Current format rejects proposed hooks, nested hook proposal, and setup proposal rejections.
    for (name, mut invalid) in [
        ("v42-proposed-hook.sqlite3", value.clone()),
        ("v42-nested-proposal.sqlite3", value.clone()),
        ("v42-setup-rejection.sqlite3", value),
    ] {
        match name {
            "v42-proposed-hook.sqlite3" => {
                invalid["drama"]["creative"]["hooks"][0]["status"] = serde_json::json!("proposed");
            }
            "v42-nested-proposal.sqlite3" => {
                invalid["drama"]["creative"]["hooks"][0]["proposal"] = serde_json::json!({
                    "detail": "旧格式",
                    "existing_evidence": null,
                    "earliest_time": null
                });
            }
            _ => {
                invalid["drama"]["creative"]["proposal_rejections"][0]["original"]["kind"] =
                    serde_json::json!("setup");
            }
        }
        let bad_path = dir.path().join(name);
        let bad_db = seed_current(&bad_path);
        bad_db
            .execute(
                "INSERT INTO initial_documents VALUES('s','nekos.planning',42,?1)",
                [serde_json::to_string(&invalid).unwrap()],
            )
            .unwrap();
        drop(bad_db);
        assert!(!nekos_storage_migrate::audit(&bad_path).unwrap().issues.is_empty());
        assert!(apply(&bad_path).is_err());
    }
}

#[test]
fn comedy_upgrade_keeps_active_gags_and_does_not_invent_first_beat_permissions() {
    use serde_json::{Value, json};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("comedy.sqlite3");
    let db = seed_current(&path);
    let mut doc: Value = serde_json::from_str(include_str!("fixtures/planning/v40.json")).unwrap();
    db.execute(
        "INSERT INTO initial_documents VALUES('s','nekos.planning',40,?1)",
        [doc.to_string()],
    )
    .unwrap();
    let mut previous = None;
    let mut expected = Vec::new();
    for turn in 1..=3 {
        let id = format!("t{turn}");
        db.execute(
            "INSERT INTO turns(id,session_id,parent_turn_id,request_id,turn_sequence,user_input,end_time,usage_json)
             VALUES(?1,'s',?2,?1,?3,'','2026-10-01T01:00:00Z','[]')",
            rusqlite::params![&id, previous, turn],
        ).unwrap();
        let c = &mut doc["drama"]["creative"];
        c["pending_reactive_review"] = json!(turn == 1);
        c["selected_comedy_beat"] = json!({
            "id": id, "kind": "reactive",
            "opening": {
                "mode": "closing", "buildup": "比划一条尾巴", "punch": "按长度分蛋糕",
                "aftershock": null, "actors": ["香草"], "selection_actors": [],
                "unresolved": null, "gag_premise": null
            }
        });
        if turn == 2 {
            c["selected_comedy_beat"]["opening"]["mode"] = json!("volley");
            c["selected_comedy_beat"]["opening"]["unresolved"] = json!("等嘉祥回答");
            c["selected_comedy_beat"]["opening"]["gag_premise"] = json!("尾巴归香草");
            c["running_gag"] = json!({
                "id":"g", "origin":"reactive_comedy", "premise":"尾巴归香草",
                "actors":["香草"], "current_beat":0, "prior_beats":[],
                "pending_beat_review":true, "pending_resolution":false, "status":"proposed",
                "end_reason":null, "source_turn":2
            });
        }
        if turn == 3 {
            c["selected_comedy_beat"]["kind"] = json!("escalation");
            c["selected_comedy_beat"]["gag_id"] = json!("g");
            c["running_gag"]["status"] = json!("active");
            c["running_gag"]["prior_beats"] = json!(["香草预订尾巴"]);
            c["running_gag"]["current_beat"] = json!(1);
            c["running_gag"]["pending_resolution"] = json!(true);
        }
        let selected = if turn == 3 {
            c["selected_comedy_beat"].clone()
        } else {
            Value::Null
        };
        expected.push((id.clone(), c["running_gag"].clone(), selected));
        db.execute(
            "INSERT INTO commit_documents VALUES(?1,'nekos.planning',40,?2)",
            rusqlite::params![id, doc.to_string()],
        )
        .unwrap();
        previous = Some(id);
    }
    db.execute("UPDATE session_last_turns SET last_turn_id='t3'", [])
        .unwrap();
    drop(db);
    let audit = nekos_storage_migrate::audit(&path).unwrap();
    assert!(audit.issues.is_empty(), "{audit:?}");
    assert_eq!(audit.legacy_records, 4);
    apply(&path).unwrap();
    apply(&path).unwrap();
    assert_eq!(backup_paths(dir.path()).len(), 1);
    let db = Connection::open(&path).unwrap();
    let raw: String = db
        .query_row("SELECT payload_json FROM initial_documents", [], |r| {
            r.get(0)
        })
        .unwrap();
    let initial: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(initial["drama"]["creative"]["gag_discovery_blocked"], false);
    for (id, gag, selected) in expected {
        let raw: String = db
            .query_row(
                "SELECT payload_json FROM commit_documents WHERE turn_id=?1 AND version=42",
                [&id],
                |r| r.get(0),
            )
            .unwrap();
        let value: Value = serde_json::from_str(&raw).unwrap();
        let c = &value["drama"]["creative"];
        assert_eq!(c["gag_discovery_blocked"], true);
        assert!(c.get("comedy_permission").is_some_and(Value::is_null));
        assert!(c.get("pending_reactive_review").is_none());
        assert_eq!(c["running_gag"], gag);
        assert_eq!(c["selected_comedy_beat"], selected);
    }
}

#[test]
fn comedy_upgrade_rejects_invalid_legacy_beats_and_current_permissions() {
    use serde_json::{Value, json};
    for (version, key, bad, reason) in [
        (
            40,
            "selected_comedy_beat",
            json!({"id":"r", "kind":"reactive","opening":{}}),
            "comedy opening",
        ),
        (
            40,
            "pending_reactive_review",
            json!("true"),
            "v40 comedy state",
        ),
        (
            42,
            "selected_comedy_beat",
            json!({"id":"r", "kind":"reactive","opening":{}}),
            "selected_comedy_beat",
        ),
        (
            42,
            "comedy_permission",
            json!({"kind":"facet","actors":[],"single_beat":false}),
            "comedy permission",
        ),
        (
            42,
            "comedy_permission",
            json!({"kind":"reactive","interaction_targets":["桂","桂"]}),
            "comedy permission",
        ),
        (
            42,
            "pending_reactive_review",
            Value::Null,
            "current comedy state",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("invalid.sqlite3");
        let db = seed_current(&path);
        let fixture = if version == 40 {
            include_str!("fixtures/planning/v40.json")
        } else {
            include_str!("fixtures/planning/v42.json")
        };
        let mut doc: Value = serde_json::from_str(fixture).unwrap();
        doc["drama"]["creative"][key] = bad;
        db.execute(
            "INSERT INTO initial_documents VALUES('s','nekos.planning',?1,?2)",
            rusqlite::params![version, doc.to_string()],
        )
        .unwrap();
        drop(db);
        let audit = nekos_storage_migrate::audit(&path).unwrap();
        assert!(
            audit.issues.iter().any(|s| s.contains(reason)),
            "{key}: {audit:?}"
        );
        assert!(apply(&path).is_err());
    }
}

#[test]
fn environment_upgrade_preserves_design_and_rejects_conflicting_copies() {
    use serde_json::{Value, json};
    for consistent in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pending-environment.sqlite3");
        let db = seed_current(&path);
        let mut doc: Value =
            serde_json::from_str(include_str!("fixtures/planning/v41.json")).unwrap();
        let creative = &mut doc["drama"]["creative"];
        let selected = json!({"id":"env-7","trigger_kind":"mid_scene","departure_tier":"offbeat",
            "source_turn":7,"condition":"silver kite","sensory_details":["flutter"]});
        creative["selected_environment"] = selected.clone();
        creative["pending_environment_review"] = json!({
            "id":"env-7","turn":7,"trigger_kind":"mid_scene","departure_tier":"offbeat",
            "condition": if consistent {"silver kite"} else {"different"}});
        db.execute(
            "INSERT INTO initial_documents VALUES('s','nekos.planning',41,?1)",
            [doc.to_string()],
        )
        .unwrap();
        drop(db);
        if !consistent {
            let audit = nekos_storage_migrate::audit(&path).unwrap();
            assert!(
                audit
                    .issues
                    .iter()
                    .any(|s| s.contains("pending environment")),
                "{audit:?}"
            );
            assert!(apply(&path).is_err());
            continue;
        }
        apply(&path).unwrap();
        let db = Connection::open(&path).unwrap();
        let (version, raw): (u32, String) = db
            .query_row(
                "SELECT version,payload_json FROM initial_documents WHERE kind='nekos.planning'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(version, 42);
        let upgraded: Value = serde_json::from_str(&raw).unwrap();
        let result = &upgraded["drama"]["creative"];
        assert_eq!(result["selected_environment"], selected);
        let pending = &result["pending_environment_review"];
        assert_eq!(pending["turn"], 7);
        assert!(pending.get("condition").is_none());
        assert_eq!(result["recent_realized_environments"], json!([]));
    }
}

#[test]
fn planning_upgrade_rolls_back_document_rewrites_if_cache_cleanup_fails() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rollback.sqlite3");
    let db = seed_current(&path);
    let old = include_str!("fixtures/planning/v39.json");
    db.execute(
        "INSERT INTO initial_documents VALUES('s','nekos.planning',39,?1)",
        [old],
    )
    .unwrap();
    db.execute_batch(
        "INSERT INTO prepared_results VALUES('old','{}','{}');
         CREATE TRIGGER abort_cleanup BEFORE DELETE ON prepared_results
         WHEN (SELECT version FROM initial_documents WHERE kind='nekos.planning')=42
         BEGIN SELECT RAISE(ABORT,'injected cache cleanup failure'); END;",
    )
    .unwrap();
    drop(db);
    let err = apply(&path).unwrap_err();
    assert!(format!("{err:#}").contains("injected cache cleanup failure"));
    assert_eq!(backup_paths(dir.path()).len(), 1);
    let db = Connection::open(&path).unwrap();
    let stored: (u32, String) = db
        .query_row(
            "SELECT version,payload_json FROM initial_documents",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(stored, (39, old.to_owned()));
    let key: String = db
        .query_row("SELECT run_key FROM prepared_results", [], |r| r.get(0))
        .unwrap();
    assert_eq!(key, "old");
}

#[test]
fn planning_upgrade_preserves_rolls_when_rewriting_the_envelope() {
    use serde_json::{Value, json};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sampled.sqlite3");
    let db = seed_current(&path);
    let mut old: Value = serde_json::from_str(include_str!("fixtures/planning/v39.json")).unwrap();
    let roll = 0.215_151_190_809_449_22_f64;
    old["drama"]["last_trace"] = json!({"environment": {"roll": roll}});
    db.execute(
        "INSERT INTO initial_documents VALUES('s','nekos.planning',39,?1)",
        [old.to_string()],
    )
    .unwrap();
    drop(db);
    apply(&path).unwrap();
    let upgraded: String = Connection::open(&path)
        .unwrap()
        .query_row("SELECT payload_json FROM initial_documents", [], |r| {
            r.get(0)
        })
        .unwrap();
    let value: Value = serde_json::from_str(&upgraded).unwrap();
    assert_eq!(value["drama"]["last_trace"], old["drama"]["last_trace"]);
    apply(&path).unwrap();
    assert_eq!(backup_paths(dir.path()).len(), 1);
}

#[test]
fn payoff_migration_rejects_partial_or_invalid_input_before_removing_the_cue() {
    use serde_json::{Value, json};
    let mut old: Value = serde_json::from_str(include_str!("fixtures/planning/v39.json")).unwrap();
    let creative = &mut old["drama"]["creative"];
    creative["hooks"] = json!([{
        "id": "h", "status": "ready", "detail": "合奏", "earliest_time": null,
        "created_at": "2026-10-01T00:01:00Z", "created_turn": 1, "ready_since": 2,
        "payoff_miss_count": 1, "payoff_backoff_until_turn": null, "evidence": []
    }]);
    creative["selected_payoff"] = json!("h");
    creative["payoff_opening"] = json!({"cue":"合奏", "actors":["桂"], "selection_actors":["桂"]});
    for (field, value, reason) in [
        ("/selected_payoff", Value::Null, "incomplete v39"),
        ("/payoff_opening", Value::Null, "incomplete v39"),
        (
            "/payoff_opening/cue",
            json!(" "),
            "invalid payoff opening fields",
        ),
        ("/selected_payoff", json!("absent"), "one ready hook"),
        ("/hooks/0/status", json!("established"), "one ready hook"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("invalid-payoff.sqlite3");
        let mut invalid = old.clone();
        *invalid["drama"]["creative"].pointer_mut(field).unwrap() = value;
        let db = seed_current(&path);
        db.execute(
            "INSERT INTO initial_documents VALUES('s','nekos.planning',39,?1)",
            [invalid.to_string()],
        )
        .unwrap();
        drop(db);
        let audit = nekos_storage_migrate::audit(&path).unwrap();
        assert!(
            audit.issues.iter().any(|issue| issue.contains(reason)),
            "{field}: {audit:?}"
        );
        assert!(apply(&path).is_err());
        let stored: (u32, String) = Connection::open(&path)
            .unwrap()
            .query_row(
                "SELECT version,payload_json FROM initial_documents",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(stored, (39, invalid.to_string()));
    }
}

#[test]
fn current_payoff_rejections_keep_writer_and_archive_distinct() {
    use serde_json::{Value, json};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("current-payoff.sqlite3");
    let db = seed_current(&path);
    let mut current: Value =
        serde_json::from_str(include_str!("fixtures/planning/v42.json")).unwrap();
    current["drama"]["creative"]["proposal_rejections"] = json!([{
        "turn": 5, "sources":["verification"],
        "rejection":{"proposal_ref":"payoff:h:turn-5","scope":"current_proposal",
                     "faulty_premise":"未答复","basis":"未确认","future_impact":null},
        "original":{"reference":"payoff:h:turn-5","kind":"payoff","owner_id":"h",
                    "content":{"source":"writer"}}
    }]);
    db.execute(
        "INSERT INTO initial_documents VALUES('s','nekos.planning',42,?1)",
        [current.to_string()],
    )
    .unwrap();
    drop(db);
    apply(&path).unwrap();
    assert!(backup_paths(dir.path()).is_empty());
    for (field, value, reason) in [
        ("/payoff_opening", Value::Null, "retired payoff_opening"),
        (
            "/proposal_rejections/0/original/content/source",
            json!("archived"),
            "invalid payoff",
        ),
        (
            "/proposal_rejections/0/original/content/source",
            json!("other"),
            "invalid payoff",
        ),
        (
            "/proposal_rejections/0/original/content/cue",
            json!("过期提示"),
            "unexpected writer",
        ),
    ] {
        let mut invalid = current.clone();
        let (parent, key) = field.rsplit_once('/').unwrap();
        invalid["drama"]["creative"].pointer_mut(parent).unwrap()[key] = value;
        Connection::open(&path)
            .unwrap()
            .execute(
                "UPDATE initial_documents SET payload_json=?1",
                [invalid.to_string()],
            )
            .unwrap();
        let audit = nekos_storage_migrate::audit(&path).unwrap();
        assert!(
            audit.issues.iter().any(|issue| issue.contains(reason)),
            "{field}: {audit:?}"
        );
    }
}

#[test]
fn version_eight_adds_context_audit_columns_to_generation_stages() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("v8.sqlite3");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!("../../tests/fixtures/storage_v6.sql"))
        .unwrap();
    db.execute_batch(
        "ALTER TABLE generation_stages ADD COLUMN cli_version TEXT;
         ALTER TABLE generation_stages ADD COLUMN instructions_bytes INTEGER;
         ALTER TABLE generation_stages ADD COLUMN session_reused INTEGER;",
    )
    .unwrap();
    db.pragma_update(None, "user_version", 8).unwrap();
    db.execute_batch(
        "PRAGMA foreign_keys=ON;
         INSERT INTO scenes(id,title,initial_time,context,created_at)
           VALUES('scene','Morning','2026-10-01T08:00:00Z','shop floor',100);
         INSERT INTO sessions(id,player_character,initial_time,scene_id)
           VALUES('session','嘉祥','2026-10-01T08:00:00Z','scene');
         INSERT INTO session_last_turns(session_id,last_turn_id) VALUES('session',NULL);
         INSERT INTO generation_attempts(id,session_id,request_id,kind,status)
           VALUES('attempt-1','session','req-1','turn','running');
         INSERT INTO generation_stages(attempt_id,stage_index,stage,backend,model,input,output,usage_json,cli_version,instructions_bytes,session_reused)
           VALUES('attempt-1',0,'writer','codex-app-server','gpt-6.1-sol','prompt','ok','{\"input_tokens\":100,\"cached_input_tokens\":0,\"cache_write_input_tokens\":0,\"output_tokens\":20,\"visible_output_tokens\":20,\"reasoning_tokens\":0,\"total_tokens\":120}','codex-cli 0.171.0',1024,1);",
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
    let historical: (Option<i64>, Option<i64>) = db
        .query_row(
            "SELECT physical_input_tokens, context_window
             FROM generation_stages
             WHERE attempt_id='attempt-1' AND stage_index=0",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(historical, (None, None));

    db.execute(
        "INSERT INTO generation_stages
         (attempt_id,stage_index,stage,backend,model,input,output,usage_json,cli_version,instructions_bytes,session_reused,physical_input_tokens,context_window)
         VALUES('attempt-1',1,'writer','codex-app-server','gpt-6.1-sol','prompt','ok','{\"input_tokens\":400000,\"cached_input_tokens\":0,\"cache_write_input_tokens\":0,\"output_tokens\":20,\"visible_output_tokens\":20,\"reasoning_tokens\":0,\"total_tokens\":400020}','codex-cli 0.171.0',1024,1,400000,450000)",
        [],
    )
    .unwrap();
    let inserted: (Option<i64>, Option<i64>) = db
        .query_row(
            "SELECT physical_input_tokens, context_window
             FROM generation_stages
             WHERE attempt_id='attempt-1' AND stage_index=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(inserted, (Some(400_000), Some(450_000)));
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

#[test]
fn v9_base_audit_migration_preserves_unknown_stage_identity() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy.sqlite");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!("../../tests/fixtures/storage_v6.sql"))
        .unwrap();
    db.execute_batch(
        r#"ALTER TABLE generation_stages ADD COLUMN cli_version TEXT;
         ALTER TABLE generation_stages ADD COLUMN instructions_bytes INTEGER;
         ALTER TABLE generation_stages ADD COLUMN session_reused INTEGER;
         ALTER TABLE generation_stages ADD COLUMN physical_input_tokens INTEGER;
         ALTER TABLE generation_stages ADD COLUMN context_window INTEGER;
         PRAGMA user_version=9;
         INSERT INTO sessions (id, player_character, initial_time) VALUES ('s','嘉祥','now');
         INSERT INTO generation_attempts (id,session_id,request_id,kind,status)
           VALUES ('old-sync','s','r','prewarm','completed');
         INSERT INTO generation_stages (attempt_id,stage_index,stage,backend,model,output,usage_json,session_reused)
           VALUES ('old-sync',0,'ephemeral_base_sync','codex-app-server','model','ok',
             '{"input_tokens":10,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":1,"visible_output_tokens":1,"reasoning_tokens":0,"total_tokens":11}',0);"#
    ).unwrap();
    drop(db);
    assert_eq!(check(&path).unwrap(), DatabaseState::Legacy);
    apply(&path).unwrap();
    assert_eq!(check(&path).unwrap(), DatabaseState::Current);
    let db = Connection::open(path).unwrap();
    assert!(
        db.prepare("SELECT ephemeral_base_key FROM generation_stages")
            .is_err()
    );
    let migrated: (Option<String>, Option<String>, Option<i64>) = db
        .query_row(
            "SELECT prefix_cache_key, cache_strategy, compacted FROM generation_stages WHERE attempt_id='old-sync'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(migrated, (None, None, None));
    apply(dir.path().join("legacy.sqlite")).unwrap();
    assert_eq!(backup_paths(dir.path()).len(), 1);
}

#[test]
fn v10_to_v11_preserves_prefix_cache_key_replaces_index_and_clears_ephemeral_caches() {
    type StageAuditRow = (i64, Option<String>, Option<String>, Option<i64>);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v10.sqlite3");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!("../../tests/fixtures/storage_v6.sql"))
        .unwrap();
    db.execute_batch(
        r#"ALTER TABLE generation_stages ADD COLUMN cli_version TEXT;
         ALTER TABLE generation_stages ADD COLUMN instructions_bytes INTEGER;
         ALTER TABLE generation_stages ADD COLUMN session_reused INTEGER;
         ALTER TABLE generation_stages ADD COLUMN physical_input_tokens INTEGER;
         ALTER TABLE generation_stages ADD COLUMN context_window INTEGER;
         ALTER TABLE generation_stages ADD COLUMN ephemeral_base_key TEXT;
         CREATE INDEX idx_generation_stages_base_sync
             ON generation_stages(ephemeral_base_key, created_at, attempt_id, stage_index)
             WHERE ephemeral_base_key IS NOT NULL;
         PRAGMA user_version = 10;
         INSERT INTO sessions (id, player_character, initial_time) VALUES ('s', '嘉祥', 'now');
         INSERT INTO session_last_turns (session_id, last_turn_id) VALUES ('s', NULL);
         INSERT INTO generation_attempts (id, session_id, request_id, kind, status)
             VALUES ('a1', 's', 'r1', 'prewarm', 'completed');
         INSERT INTO generation_stages
             (attempt_id, stage_index, stage, backend, model, output, usage_json, session_reused, ephemeral_base_key)
             VALUES
             ('a1', 0, 'ephemeral_base_sync', 'codex-app-server', 'model', 'ok',
              '{"input_tokens":10,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":1,"visible_output_tokens":1,"reasoning_tokens":0,"total_tokens":11}',
              0, 'base-key-1'),
             ('a1', 1, 'writer', 'openai-compatible', 'model', 'ok',
              '{"input_tokens":20,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":2,"visible_output_tokens":2,"reasoning_tokens":0,"total_tokens":22}',
              NULL, NULL);
         INSERT INTO backend_conversations
             (scope_key, backend, model, session_id, lane, state, record_json)
             VALUES
             ('conv-1', 'codex-app-server', 'model', 's', 'writer', 'clean',
              '{"owner_id":"owner-1","key":"conv-1","backend":"codex-app-server","model":"model","authority":{"session_id":"s","lane":"writer","context_revision":0,"parent_turn_id":null,"attempt_id":null,"request_id":"r1","committed_turn_ids":[]},"invocation_id":"inv-1","fingerprint":"fp-1","backend_identity":"id-1","handle":"h1","state":"clean","history_count":1,"history_digest":"d1","calls":1,"seed_chars":100,"cold_input_tokens":50,"last_input_tokens":60,"growth_tokens":10}');
         INSERT INTO backend_prefix_caches (scope_key, record_json)
             VALUES
             ('prefix-1', '{"name":"cachedContents/old","expires_at":"2026-12-02T00:00:00Z","cached_tokens":100,"message_count":2,"digest":"digest-1"}');"#,
    )
    .unwrap();
    drop(db);

    let before = std::fs::read(&path).unwrap();
    assert_eq!(check(&path).unwrap(), DatabaseState::Legacy);
    let audited = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(audited.layout, DatabaseState::Legacy);
    assert!(audited.data_checked);
    assert!(audited.issues.is_empty(), "{:?}", audited.issues);
    assert_eq!(audited.legacy_records, 2);
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let report = nekos_storage_migrate::apply_with_options(
        &path,
        &nekos_storage_migrate::MigrationOptions {
            reset_unverified_activities: false,
            expression_renames: nekos_storage_migrate::ExpressionRenames::none(),
        },
    )
    .unwrap();
    assert_eq!(report.invalidated_caches["backend_conversations"], 1);
    assert_eq!(report.invalidated_caches["backend_prefix_caches"], 1);
    assert!(report.backup.is_some());
    assert_eq!(check(&path).unwrap(), DatabaseState::Current);

    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.pragma_query_value::<i32, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        VERSION
    );
    assert!(
        db.prepare("SELECT ephemeral_base_key FROM generation_stages")
            .is_err()
    );
    let rows: Vec<StageAuditRow> = db
        .prepare(
            "SELECT stage_index, prefix_cache_key, cache_strategy, compacted
             FROM generation_stages WHERE attempt_id='a1' ORDER BY stage_index",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        rows,
        vec![
            (0, Some("base-key-1".into()), None, None),
            (1, None, None, None),
        ]
    );
    let old_index_exists: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name='idx_generation_stages_base_sync')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let new_index_exists: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name='idx_generation_stages_prefix_cache')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(!old_index_exists);
    assert!(new_index_exists);
    for table in ["backend_conversations", "backend_prefix_caches"] {
        assert_eq!(
            db.query_row::<i64, _, _>(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap(),
            0,
            "{table} should be cleared"
        );
    }
    assert!(
        !db.prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap()
    );

    let backups = backup_paths(dir.path());
    assert_eq!(backups.len(), 1);
    assert_eq!(check(&backups[0]).unwrap(), DatabaseState::Legacy);
    let backup = Connection::open(&backups[0]).unwrap();
    assert_eq!(
        backup
            .query_row::<Option<String>, _, _>(
                "SELECT ephemeral_base_key FROM generation_stages WHERE attempt_id='a1' AND stage_index=0",
                [],
                |r| r.get(0),
            )
            .unwrap(),
        Some("base-key-1".into())
    );
    drop(backup);
    drop(db);

    let after = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(after.layout, DatabaseState::Current);
    assert_eq!(after.legacy_records, 0);
    assert!(after.issues.is_empty(), "{:?}", after.issues);
    apply(&path).unwrap();
    assert_eq!(backup_paths(dir.path()).len(), 1);
}

#[test]
fn current_v11_backend_cache_records_audit_cleanly_and_invalid_prefix_cache_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v11-caches.sqlite3");
    let db = seed_current(&path);
    db.execute_batch(
        r#"INSERT INTO backend_conversations
             (scope_key, backend, model, session_id, lane, state, record_json)
             VALUES
             ('conv-1', 'claude-cli', 'sonnet', 's', 'writer', 'clean',
              '{"owner_id":"owner-1","key":"conv-1","backend":"claude-cli","model":"sonnet","authority":{"session_id":"s","lane":"writer","context_revision":0,"parent_turn_id":null,"attempt_id":null,"request_id":"r1","committed_turn_ids":[]},"invocation_id":"inv-1","fingerprint":"fp-1","backend_identity":"id-1","handle":"h1","state":"clean","anchor_entry_id":"e1","synced_entry_ids":["e1"],"history_count":1,"history_digest":"d1","calls":1,"compaction_generation":0,"last_input_tokens":100,"last_used_at":1764640000}');
           INSERT INTO backend_prefix_caches (scope_key, record_json)
             VALUES
             ('implicit-1', '{"kind":"implicit_anchor","anchor_entry_id":"e1","active_turns":2,"compaction_generation":1,"last_input_tokens":200,"last_used_at":1764640000}'),
             ('explicit-1', '{"kind":"explicit_remote","name":"cachedContents/1","expires_at":"2026-12-02T01:00:00Z","cached_tokens":500,"anchor_entry_id":null,"synced_entry_ids":["e1"],"message_count":1,"digest":"d1","compaction_generation":0,"last_input_tokens":null}');"#,
    )
    .unwrap();
    drop(db);

    let before = std::fs::read(&path).unwrap();
    let audit = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(audit.layout, DatabaseState::Current);
    assert_eq!(audit.legacy_records, 0);
    assert!(audit.issues.is_empty(), "{:?}", audit.issues);
    apply(&path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(backup_paths(dir.path()).is_empty());

    let db = Connection::open(&path).unwrap();
    db.execute(
        "INSERT INTO backend_prefix_caches VALUES ('broken', '{\"kind\":\"unknown\"}')",
        [],
    )
    .unwrap();
    drop(db);
    let broken = nekos_storage_migrate::audit(&path).unwrap();
    assert!(broken.issues.iter().any(|issue| issue.contains("broken")));
    assert!(apply(&path).is_err());
}

#[test]
fn v11_to_v12_snapshots_scenes_onto_sessions_and_removes_scenes_table() {
    type SessionSnapshotRow = (
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v11.sqlite3");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!("../../tests/fixtures/storage_v6.sql"))
        .unwrap();
    db.execute_batch(
        r#"ALTER TABLE generation_stages ADD COLUMN cli_version TEXT;
         ALTER TABLE generation_stages ADD COLUMN instructions_bytes INTEGER;
         ALTER TABLE generation_stages ADD COLUMN session_reused INTEGER;
         ALTER TABLE generation_stages ADD COLUMN physical_input_tokens INTEGER;
         ALTER TABLE generation_stages ADD COLUMN context_window INTEGER;
         ALTER TABLE generation_stages ADD COLUMN cache_strategy TEXT;
         ALTER TABLE generation_stages ADD COLUMN prefix_cache_key TEXT;
         ALTER TABLE generation_stages ADD COLUMN compacted INTEGER;
         CREATE INDEX idx_generation_stages_prefix_cache
             ON generation_stages(prefix_cache_key, created_at, attempt_id, stage_index)
             WHERE prefix_cache_key IS NOT NULL;
         PRAGMA user_version = 11;
         INSERT INTO scenes(id, title, initial_time, context) VALUES
             ('morning', 'Morning Cafe', '2026-09-04T08:00:00+09:00', 'Fresh coffee on the counter.'),
             ('unused', 'Unused Scene', '2026-09-05T08:00:00+09:00', 'Not referenced by any session.');
         INSERT INTO sessions(id, player_character, initial_time, scene_id) VALUES
             ('s1', '嘉祥', '2026-09-04T08:00:00+09:00', 'morning'),
             ('s3', '嘉祥', '2026-09-04T09:00:00+09:00', NULL);
         INSERT INTO sessions(id, player_character, initial_time, scene_id, parent_session_id) VALUES
             ('s2', '嘉祥', '2026-09-04T08:00:00+09:00', 'morning', 's1');
         INSERT INTO session_last_turns(session_id, last_turn_id) VALUES
             ('s1', NULL), ('s2', NULL), ('s3', NULL);
         INSERT INTO initial_documents(session_id, kind, version, payload_json) VALUES
             ('s1', 'test.doc', 1, '{"ok":true}');"#,
    )
    .unwrap();
    drop(db);

    let before = std::fs::read(&path).unwrap();
    assert_eq!(check(&path).unwrap(), DatabaseState::Legacy);
    let audited = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(audited.layout, DatabaseState::Legacy);
    assert!(audited.data_checked);
    assert!(audited.issues.is_empty(), "{:?}", audited.issues);
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let report = nekos_storage_migrate::apply_with_options(
        &path,
        &nekos_storage_migrate::MigrationOptions {
            reset_unverified_activities: false,
            expression_renames: nekos_storage_migrate::ExpressionRenames::none(),
        },
    )
    .unwrap();
    assert!(report.backup.is_some());
    assert_eq!(check(&path).unwrap(), DatabaseState::Current);

    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.pragma_query_value::<i32, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        VERSION
    );
    assert!(db.prepare("SELECT * FROM scenes").is_err());
    let rows: Vec<SessionSnapshotRow> = db
        .prepare(
            "SELECT id, scene_id, scene_title, scene_context, parent_session_id
             FROM sessions ORDER BY id",
        )
        .unwrap()
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        rows,
        vec![
            (
                "s1".into(),
                Some("morning".into()),
                Some("Morning Cafe".into()),
                Some("Fresh coffee on the counter.".into()),
                None,
            ),
            (
                "s2".into(),
                Some("morning".into()),
                Some("Morning Cafe".into()),
                Some("Fresh coffee on the counter.".into()),
                Some("s1".into()),
            ),
            ("s3".into(), None, None, None, None),
        ]
    );
    assert!(
        !db.prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap()
    );
    drop(db);

    apply(&path).unwrap();
    assert_eq!(backup_paths(dir.path()).len(), 1);
}

#[test]
fn v11_to_v12_rejects_dangling_scene_reference_and_rolls_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v11-dangling.sqlite3");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!("../../tests/fixtures/storage_v6.sql"))
        .unwrap();
    db.execute_batch(
        "ALTER TABLE generation_stages ADD COLUMN cli_version TEXT;
         ALTER TABLE generation_stages ADD COLUMN instructions_bytes INTEGER;
         ALTER TABLE generation_stages ADD COLUMN session_reused INTEGER;
         ALTER TABLE generation_stages ADD COLUMN physical_input_tokens INTEGER;
         ALTER TABLE generation_stages ADD COLUMN context_window INTEGER;
         ALTER TABLE generation_stages ADD COLUMN cache_strategy TEXT;
         ALTER TABLE generation_stages ADD COLUMN prefix_cache_key TEXT;
         ALTER TABLE generation_stages ADD COLUMN compacted INTEGER;
         PRAGMA user_version = 11;
         PRAGMA foreign_keys = OFF;
         INSERT INTO sessions(id, player_character, initial_time, scene_id) VALUES
             ('s1', '嘉祥', '2026-09-04T08:00:00+09:00', 'missing-scene');
         INSERT INTO session_last_turns(session_id, last_turn_id) VALUES ('s1', NULL);",
    )
    .unwrap();
    drop(db);

    let err = apply(&path).unwrap_err();
    assert!(format!("{err:#}").contains("invalid foreign key references"));
    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.pragma_query_value::<i32, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        11
    );
    assert!(db.prepare("SELECT * FROM scenes").is_ok());
}

#[test]
fn v12_and_v13_to_v14_retires_legacy_antigravity_and_strips_sealed_prefix_count() {
    // 1. Direct v13 -> v14 upgrade: strips sealed_prefix_count from Codex/Claude (preserving warm
    //    sessions) and removes retired legacy stream-json Antigravity rows.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v13.sqlite3");
    let db = seed_current(&path);
    db.pragma_update(None, "user_version", 13).unwrap();
    db.execute_batch(
        r#"INSERT INTO backend_conversations
             (scope_key, backend, model, session_id, lane, state, record_json)
           VALUES
             ('agy-live', 'antigravity', 'gemini-4-neon-low', 's', 'writer', 'clean',
              '{"owner_id":"owner-1","key":"agy-live","backend":"antigravity","model":"gemini-4-neon-low","authority":{"session_id":"s","lane":"writer","context_revision":0,"parent_turn_id":null,"attempt_id":null,"request_id":"r1","committed_turn_ids":[]},"invocation_id":"inv-1","fingerprint":"fp-1","backend_identity":"id-1","handle":"conv-1","state":"clean","anchor_entry_id":"e1","synced_entry_ids":["e1"],"history_count":2,"history_digest":"d1","calls":1,"compaction_generation":0,"sealed_prefix_count":12,"last_input_tokens":100,"last_used_at":1764640000}'),
             ('agy-inflight', 'antigravity', 'gemini-4-neon-low', 's', 'options', 'in_flight',
              '{"owner_id":"owner-1","key":"agy-inflight","backend":"antigravity","model":"gemini-4-neon-low","authority":{"session_id":"s","lane":"options","context_revision":0,"parent_turn_id":null,"attempt_id":null,"request_id":"r2","committed_turn_ids":[]},"invocation_id":"inv-2","fingerprint":"fp-2","backend_identity":"id-1","handle":null,"state":"in_flight","anchor_entry_id":null,"synced_entry_ids":[],"history_count":0,"history_digest":"","calls":0,"compaction_generation":0,"sealed_prefix_count":null,"last_input_tokens":null,"last_used_at":null}'),
             ('codex-live', 'codex-app-server', 'gpt-6.2-sol', 's', 'audit', 'clean',
              '{"owner_id":"owner-1","key":"codex-live","backend":"codex-app-server","model":"gpt-6.2-sol","authority":{"session_id":"s","lane":"audit","context_revision":0,"parent_turn_id":null,"attempt_id":null,"request_id":"r3","committed_turn_ids":[]},"invocation_id":"inv-3","fingerprint":"fp-3","backend_identity":"id-2","handle":"thr-1","state":"clean","anchor_entry_id":"e1","synced_entry_ids":["e1"],"history_count":1,"history_digest":"d2","calls":1,"compaction_generation":0,"sealed_prefix_count":null,"last_input_tokens":200,"last_used_at":1764640000}');"#,
    )
    .unwrap();
    drop(db);

    let audited = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(audited.layout, DatabaseState::Legacy);
    assert_eq!(audited.legacy_records, 3);
    assert!(audited.issues.is_empty(), "{:?}", audited.issues);

    let report = nekos_storage_migrate::apply_with_options(
        &path,
        &nekos_storage_migrate::MigrationOptions {
            reset_unverified_activities: false,
            expression_renames: nekos_storage_migrate::ExpressionRenames::none(),
        },
    )
    .unwrap();
    assert_eq!(report.changed_records, 3);
    assert_eq!(
        report.invalidated_caches.get("backend_conversations"),
        Some(&2)
    );
    assert_eq!(check(&path).unwrap(), DatabaseState::Current);

    let db = Connection::open(&path).unwrap();
    let remaining: Vec<(String, String)> = db
        .prepare("SELECT scope_key, record_json FROM backend_conversations ORDER BY scope_key")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].0, "codex-live");
    let parsed: serde_json::Value = serde_json::from_str(&remaining[0].1).unwrap();
    assert!(parsed.get("sealed_prefix_count").is_none());
    assert_eq!(parsed["handle"], "thr-1");

    let post_audit = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(post_audit.layout, DatabaseState::Current);
    assert_eq!(post_audit.legacy_records, 0);
    assert!(post_audit.issues.is_empty(), "{:?}", post_audit.issues);

    // 2. Chained v12 -> v14 upgrade produces the same clean v14 result.
    let v12_path = dir.path().join("v12.sqlite3");
    let db = seed_current(&v12_path);
    db.pragma_update(None, "user_version", 12).unwrap();
    db.execute_batch(
        r#"INSERT INTO backend_conversations
             (scope_key, backend, model, session_id, lane, state, record_json)
           VALUES
             ('agy-live', 'antigravity', 'gemini-4-neon-low', 's', 'writer', 'clean',
              '{"owner_id":"owner-1","key":"agy-live","backend":"antigravity","model":"gemini-4-neon-low","authority":{"session_id":"s","lane":"writer","context_revision":0,"parent_turn_id":null,"attempt_id":null,"request_id":"r1","committed_turn_ids":[]},"invocation_id":"inv-1","fingerprint":"fp-1","backend_identity":"id-1","handle":"conv-1","state":"clean","anchor_entry_id":"e1","synced_entry_ids":["e1"],"history_count":2,"history_digest":"d1","calls":1,"compaction_generation":0,"last_input_tokens":100,"last_used_at":1764640000}'),
             ('codex-live', 'codex-app-server', 'gpt-6.2-sol', 's', 'audit', 'clean',
              '{"owner_id":"owner-1","key":"codex-live","backend":"codex-app-server","model":"gpt-6.2-sol","authority":{"session_id":"s","lane":"audit","context_revision":0,"parent_turn_id":null,"attempt_id":null,"request_id":"r3","committed_turn_ids":[]},"invocation_id":"inv-3","fingerprint":"fp-3","backend_identity":"id-2","handle":"thr-1","state":"clean","anchor_entry_id":"e1","synced_entry_ids":["e1"],"history_count":1,"history_digest":"d2","calls":1,"compaction_generation":0,"last_input_tokens":200,"last_used_at":1764640000}');"#,
    )
    .unwrap();
    drop(db);
    nekos_storage_migrate::apply(&v12_path).unwrap();
    let v12_post = nekos_storage_migrate::audit(&v12_path).unwrap();
    assert_eq!(v12_post.layout, DatabaseState::Current);
    assert_eq!(v12_post.legacy_records, 0);
    assert!(v12_post.issues.is_empty(), "{:?}", v12_post.issues);
}

#[test]
fn v14_to_v15_clears_implicit_cross_session_and_rejects_unknown_cache_strategy() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v14.sqlite3");
    let db = seed_current(&path);
    db.pragma_update(None, "user_version", 14).unwrap();
    db.execute_batch(
        r#"INSERT INTO generation_attempts(id, session_id, request_id, kind, status)
             VALUES ('a1', 's', 'r1', 'turn', 'completed');
           INSERT INTO generation_stages
             (attempt_id, stage_index, stage, backend, model, output, usage_json, cache_strategy)
           VALUES
             ('a1', 0, 'writer', 'http-legacy', 'm1', 'out0',
              '{"input_tokens":10,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":5,"visible_output_tokens":5,"reasoning_tokens":0,"total_tokens":15}',
              'implicit_cross_session'),
             ('a1', 1, 'writer', 'codex-app-server', 'm2', 'out1',
              '{"input_tokens":10,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":5,"visible_output_tokens":5,"reasoning_tokens":0,"total_tokens":15}',
              'explicit_cross_session'),
             ('a1', 2, 'writer', 'claude-code', 'm3', 'out2',
              '{"input_tokens":10,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":5,"visible_output_tokens":5,"reasoning_tokens":0,"total_tokens":15}',
              'single_session_only'),
             ('a1', 3, 'writer', 'local', 'm4', 'out3',
              '{"input_tokens":10,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":5,"visible_output_tokens":5,"reasoning_tokens":0,"total_tokens":15}',
              NULL);"#,
    )
    .unwrap();
    drop(db);

    assert_eq!(check(&path).unwrap(), DatabaseState::Legacy);
    let audited = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(audited.layout, DatabaseState::Legacy);
    assert_eq!(audited.legacy_records, 1);
    assert_eq!(
        audited.legacy_locations,
        vec!["generation_stages/a1/0/cache_strategy"]
    );
    assert!(audited.issues.is_empty(), "{:?}", audited.issues);

    let report = nekos_storage_migrate::apply_with_options(
        &path,
        &nekos_storage_migrate::MigrationOptions {
            reset_unverified_activities: false,
            expression_renames: nekos_storage_migrate::ExpressionRenames::none(),
        },
    )
    .unwrap();
    assert_eq!(report.changed_records, 1);
    assert!(report.backup.is_some());
    assert_eq!(check(&path).unwrap(), DatabaseState::Current);

    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.pragma_query_value::<i32, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        VERSION
    );
    let strategies: Vec<(i64, Option<String>)> = db
        .prepare("SELECT stage_index, cache_strategy FROM generation_stages ORDER BY stage_index")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        strategies,
        vec![
            (0, None),
            (1, Some("explicit_cross_session".into())),
            (2, Some("single_session_only".into())),
            (3, None),
        ]
    );
    drop(db);

    let post_audit = nekos_storage_migrate::audit(&path).unwrap();
    assert_eq!(post_audit.layout, DatabaseState::Current);
    assert_eq!(post_audit.legacy_records, 0);
    assert!(post_audit.issues.is_empty(), "{:?}", post_audit.issues);

    // Repeating apply on migrated v15 DB is a no-op.
    let noop = nekos_storage_migrate::apply_with_options(
        &path,
        &nekos_storage_migrate::MigrationOptions {
            reset_unverified_activities: false,
            expression_renames: nekos_storage_migrate::ExpressionRenames::none(),
        },
    )
    .unwrap();
    assert_eq!(noop.changed_records, 0);
    assert!(noop.backup.is_none());

    // An unrecognized non-null cache_strategy on v14 must fail and roll back cleanly.
    let bad_path = dir.path().join("v14-bad.sqlite3");
    let db = seed_current(&bad_path);
    db.pragma_update(None, "user_version", 14).unwrap();
    db.execute_batch(
        r#"INSERT INTO generation_attempts(id, session_id, request_id, kind, status)
             VALUES ('a1', 's', 'r1', 'turn', 'completed');
           INSERT INTO generation_stages
             (attempt_id, stage_index, stage, backend, model, output, usage_json, cache_strategy)
           VALUES
             ('a1', 0, 'writer', 'http-legacy', 'm1', 'out0',
              '{"input_tokens":10,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":5,"visible_output_tokens":5,"reasoning_tokens":0,"total_tokens":15}',
              'implicit_cross_session'),
             ('a1', 1, 'writer', 'unknown', 'm2', 'out1',
              '{"input_tokens":10,"cached_input_tokens":0,"cache_write_input_tokens":0,"output_tokens":5,"visible_output_tokens":5,"reasoning_tokens":0,"total_tokens":15}',
              'bogus_strategy');"#,
    )
    .unwrap();
    drop(db);

    let bad_audit = nekos_storage_migrate::audit(&bad_path).unwrap();
    assert_eq!(bad_audit.layout, DatabaseState::Legacy);
    assert_eq!(bad_audit.issues.len(), 1);
    assert!(apply(&bad_path).is_err());

    let db = Connection::open(&bad_path).unwrap();
    assert_eq!(
        db.pragma_query_value::<i32, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        14
    );
    let restored: String = db
        .query_row(
            "SELECT cache_strategy FROM generation_stages WHERE attempt_id='a1' AND stage_index=0",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(restored, "implicit_cross_session");
}

#[test]
fn cli_rename_expression_rewrites_all_targets_preserves_caches_and_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rename-expr.sqlite3");
    let db = seed_current(&path);
    db.execute_batch(
        r#"INSERT INTO turns(id,session_id,request_id,turn_sequence,user_input,end_time,usage_json)
             VALUES('t1','s','r1',1,'input','time','[]'),
                   ('t2','s','r2',2,'input2','time2','[]');
           UPDATE session_last_turns SET last_turn_id='t2' WHERE session_id='s';
           INSERT INTO commit_documents(turn_id,kind,version,payload_json) VALUES
             ('t1','nekos.adv.direction',6,'{"status":"directed","viewpoint":"player","input_pages":0,"frames":[{"staging":null,"camera":"normal","action":null,"cue":"cut","actors":[{"id":"a","x":50,"focus":true,"expression":{"initial":"old_one","initial_eye":"star_eyes","after":[{"phrase":"你好","target":"old_two","eye":null},{"phrase":"再见","target":"old_one","eye":null}]}}]}]}'),
             ('t2','nekos.adv.direction',6,'{"status":"directed","viewpoint":"player","input_pages":0,"frames":[{"staging":null,"camera":"normal","action":null,"cue":"hold","actors":[{"id":"a","x":50,"focus":true,"expression":null}]}]}');
           INSERT INTO backend_prefix_caches VALUES('keep-cache','{"kind":"implicit_anchor","anchor_entry_id":"e1","active_turns":1,"compaction_generation":0,"last_input_tokens":100,"last_used_at":1764640000}');"#,
    )
    .unwrap();
    drop(db);

    let before = std::fs::read(&path).unwrap();
    let check_out = Command::new(env!("CARGO_BIN_EXE_nekos-storage-migrate"))
        .args([
            "check",
            "--database",
            path.to_str().unwrap(),
            "--rename-expression",
            "old_one=new_one",
            "--rename-expression",
            "old_two=new_two",
        ])
        .output()
        .unwrap();
    assert!(check_out.status.success(), "{check_out:?}");
    let stdout = String::from_utf8(check_out.stdout).unwrap();
    assert!(stdout.contains("1 historical records"), "{stdout}");
    assert!(stdout.contains("commit_documents/t1/nekos.adv.direction"), "{stdout}");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(backup_paths(dir.path()).is_empty());

    let apply_out = Command::new(env!("CARGO_BIN_EXE_nekos-storage-migrate"))
        .args([
            "apply",
            "--database",
            path.to_str().unwrap(),
            "--rename-expression",
            "old_one=new_one",
            "--rename-expression",
            "old_two=new_two",
        ])
        .output()
        .unwrap();
    assert!(apply_out.status.success(), "{apply_out:?}");
    let apply_stdout = String::from_utf8(apply_out.stdout).unwrap();
    assert!(apply_stdout.contains("1 records migrated"), "{apply_stdout}");
    assert_eq!(backup_paths(dir.path()).len(), 1);

    let db = Connection::open(&path).unwrap();
    let migrated: serde_json::Value = serde_json::from_str(
        &db.query_row::<String, _, _>(
            "SELECT payload_json FROM commit_documents WHERE turn_id='t1' AND kind='nekos.adv.direction'",
            [],
            |r| r.get(0),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        migrated["frames"][0]["actors"][0]["expression"],
        serde_json::json!({"initial":"new_one","initial_eye":"star_eyes","after":[
            {"phrase":"你好","target":"new_two","eye":null},{"phrase":"再见","target":"new_one","eye":null}
        ]})
    );
    // Warm caches unrelated to ADV direction stay intact.
    let cache_count: i64 = db
        .query_row("SELECT count(*) FROM backend_prefix_caches", [], |r| r.get(0))
        .unwrap();
    assert_eq!(cache_count, 1);
    drop(db);

    // Repeating apply with the exact same renames is a read-only no-op.
    let after_first = std::fs::read(&path).unwrap();
    let repeat_out = Command::new(env!("CARGO_BIN_EXE_nekos-storage-migrate"))
        .args([
            "apply",
            "--database",
            path.to_str().unwrap(),
            "--rename-expression",
            "old_one=new_one",
            "--rename-expression",
            "old_two=new_two",
        ])
        .output()
        .unwrap();
    assert!(repeat_out.status.success(), "{repeat_out:?}");
    assert!(String::from_utf8(repeat_out.stdout).unwrap().contains("0 records migrated"));
    assert_eq!(std::fs::read(&path).unwrap(), after_first);
    assert_eq!(backup_paths(dir.path()).len(), 1);
}
