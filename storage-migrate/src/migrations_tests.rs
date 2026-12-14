use super::*;

#[test]
fn request_scope_failure_rolls_back_and_restores_foreign_keys() {
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch(
        "PRAGMA foreign_keys=OFF;
            CREATE TABLE sessions(id TEXT PRIMARY KEY);
            CREATE TABLE turns(id TEXT PRIMARY KEY,session_id TEXT REFERENCES sessions(id),
                parent_turn_id TEXT REFERENCES turns(id),request_id TEXT NOT NULL UNIQUE,
                turn_sequence INTEGER NOT NULL,user_input TEXT NOT NULL,end_time TEXT NOT NULL,
                usage_json TEXT NOT NULL,created_at INTEGER NOT NULL);
            INSERT INTO turns VALUES('turn','missing',NULL,'request',1,'input','time','{}',0);
            PRAGMA foreign_keys=ON;",
    )
    .unwrap();
    assert!(migrate_request_id_scope(&mut db).is_err());
    assert!(db.is_autocommit());
    assert!(!table_exists(&db, "turns_new").unwrap());
    assert_eq!(
        db.query_row::<i64, _, _>("SELECT count(*) FROM turns", [], |r| r.get(0))
            .unwrap(),
        1
    );
    assert!(
        db.query_row::<bool, _, _>("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap()
    );
    db.execute("INSERT INTO sessions VALUES('missing')", [])
        .unwrap();
    migrate_request_id_scope(&mut db).unwrap();
    assert!(db.is_autocommit());
    assert!(
        !db.prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap()
    );
}

fn old_scene_database() -> rusqlite::Connection {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch("PRAGMA foreign_keys=ON;
            CREATE TABLE schema_migrations(name TEXT PRIMARY KEY);
            CREATE TABLE scenes(id TEXT PRIMARY KEY,title TEXT NOT NULL,character_canon TEXT NOT NULL,
                in_world_time TEXT NOT NULL,context TEXT NOT NULL,created_at INTEGER NOT NULL,
                initial_time TEXT NOT NULL,end_time TEXT NOT NULL);
            INSERT INTO scenes VALUES('old','title','canon','now','context',42,'start','finish');
            CREATE TABLE sessions(id TEXT PRIMARY KEY,scene_id TEXT REFERENCES scenes(id));
            INSERT INTO sessions VALUES('session','old');").unwrap();
    db
}

#[test]
fn scene_layout_is_canonical_preserves_history_and_references_and_runs_once() {
    let mut db = old_scene_database();
    migrate_scene_layout(&mut db).unwrap();
    assert!(!table_has_column(&db, "scenes", "initial_time").unwrap());
    assert!(!table_has_column(&db, "scenes", "end_time").unwrap());
    assert_eq!(
        db.query_row::<String, _, _>("SELECT end_time FROM scene_layout_backups", [], |r| r
            .get(0))
            .unwrap(),
        "finish"
    );
    assert_eq!(
        db.query_row::<String, _, _>(
            "SELECT s.in_world_time FROM scenes s JOIN sessions x ON x.scene_id=s.id",
            [],
            |r| r.get(0)
        )
        .unwrap(),
        "now"
    );
    db.execute("INSERT INTO scenes(id,title,character_canon,in_world_time,context) VALUES('new','new','canon','later','new context')",[]).unwrap();
    migrate_scene_layout(&mut db).unwrap();
    assert_eq!(
        db.query_row::<i64, _, _>("SELECT count(*) FROM scene_layout_backups", [], |r| r
            .get(0))
            .unwrap(),
        1
    );
    assert!(
        db.query_row::<bool, _, _>("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap()
    );
    assert!(
        !db.prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap()
    );
}

#[test]
fn scene_layout_failure_rolls_back_schema_backup_and_marker_and_restores_foreign_keys() {
    let mut db = old_scene_database();
    db.execute_batch("CREATE TRIGGER fail_scene_migration BEFORE INSERT ON schema_migrations
            WHEN NEW.name='canonical-scene-layout-v1' BEGIN SELECT RAISE(ABORT,'injected failure'); END;").unwrap();
    assert!(migrate_scene_layout(&mut db).is_err());
    assert!(table_has_column(&db, "scenes", "end_time").unwrap());
    assert!(!table_exists(&db, "scene_layout_backups").unwrap());
    assert!(!table_exists(&db, "scenes_current").unwrap());
    assert!(
        db.query_row::<bool, _, _>("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap()
    );
    assert_eq!(
        db.query_row::<i64, _, _>("SELECT count(*) FROM schema_migrations", [], |r| r.get(0))
            .unwrap(),
        0
    );
    db.execute_batch("DROP TRIGGER fail_scene_migration")
        .unwrap();
    migrate_scene_layout(&mut db).unwrap();
    assert!(!table_has_column(&db, "scenes", "end_time").unwrap());
}
