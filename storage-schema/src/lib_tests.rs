use super::*;

#[test]
fn current_v12_and_legacy_v11_layouts_are_classified_strictly() {
    let current = rusqlite::Connection::open_in_memory().unwrap();
    current.execute_batch(SQL).unwrap();
    current.pragma_update(None, "user_version", VERSION).unwrap();
    assert_eq!(inspect(&current).unwrap(), DatabaseState::Current);
    validate(&current).unwrap();

    for legacy_version in [12, 13, 14] {
        current
            .pragma_update(None, "user_version", legacy_version)
            .unwrap();
        assert_eq!(inspect(&current).unwrap(), DatabaseState::Legacy);
    }
    current.pragma_update(None, "user_version", VERSION).unwrap();

    let v11 = rusqlite::Connection::open_in_memory().unwrap();
    v11.execute_batch(SQL).unwrap();
    v11.execute_batch(
        "CREATE TABLE scenes (
                 id TEXT PRIMARY KEY,
                 title TEXT NOT NULL CHECK (length(trim(title)) > 0),
                 initial_time TEXT NOT NULL,
                 context TEXT NOT NULL,
                 created_at INTEGER NOT NULL DEFAULT (unixepoch())
             );
             DROP TABLE sessions;
             CREATE TABLE sessions (
                 id TEXT PRIMARY KEY,
                 player_character TEXT NOT NULL DEFAULT '',
                 context_revision INTEGER NOT NULL DEFAULT 0,
                 initial_time TEXT NOT NULL,
                 scene_id TEXT REFERENCES scenes(id),
                 parent_session_id TEXT REFERENCES sessions(id),
                 parent_session_last_turn_id TEXT REFERENCES turns(id),
                 created_at INTEGER NOT NULL DEFAULT (unixepoch())
             );",
    )
    .unwrap();
    v11.pragma_update(None, "user_version", 11).unwrap();
    assert_eq!(inspect(&v11).unwrap(), DatabaseState::Legacy);
    assert!(validate(&v11).is_err());

    v11.pragma_update(None, "user_version", VERSION).unwrap();
    assert_eq!(inspect(&v11).unwrap(), DatabaseState::Current);
    assert!(validate(&v11).is_err());

    let v10 = rusqlite::Connection::open_in_memory().unwrap();
    v10.execute_batch(SQL).unwrap();
    v10.execute_batch(
        "CREATE TABLE scenes (
                 id TEXT PRIMARY KEY,
                 title TEXT NOT NULL CHECK (length(trim(title)) > 0),
                 initial_time TEXT NOT NULL,
                 context TEXT NOT NULL,
                 created_at INTEGER NOT NULL DEFAULT (unixepoch())
             );
             DROP TABLE sessions;
             CREATE TABLE sessions (
                 id TEXT PRIMARY KEY,
                 player_character TEXT NOT NULL DEFAULT '',
                 context_revision INTEGER NOT NULL DEFAULT 0,
                 initial_time TEXT NOT NULL,
                 scene_id TEXT REFERENCES scenes(id),
                 parent_session_id TEXT REFERENCES sessions(id),
                 parent_session_last_turn_id TEXT REFERENCES turns(id),
                 created_at INTEGER NOT NULL DEFAULT (unixepoch())
             );
             DROP INDEX idx_generation_stages_prefix_cache;
             ALTER TABLE generation_stages DROP COLUMN cache_strategy;
             ALTER TABLE generation_stages DROP COLUMN compacted;
             ALTER TABLE generation_stages RENAME COLUMN prefix_cache_key TO ephemeral_base_key;",
    )
    .unwrap();
    v10.pragma_update(None, "user_version", 10).unwrap();
    assert_eq!(inspect(&v10).unwrap(), DatabaseState::Legacy);
    assert!(validate(&v10).is_err());

    v10.execute_batch("ALTER TABLE generation_stages DROP COLUMN ephemeral_base_key;")
        .unwrap();
    v10.pragma_update(None, "user_version", 10).unwrap();
    assert!(inspect(&v10).is_err());
}
