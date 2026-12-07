//! Business-neutral current SQLite layout and read-only compatibility inspection.

pub use rusqlite;

/// Database compatibility baseline, covering the layout and offline data migration milestone.
/// Stored document versions still evolve independently.
pub const VERSION: i32 = 15;
pub const SQL: &str = include_str!("current.sql");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatabaseState {
    Empty,
    Current,
    Legacy,
    UnsupportedVersion(i32),
    Unrecognized,
    RemovedDirector,
}

/// Inspect without changing database contents or connection pragmas.
///
/// Callers opening or checking a `DatabaseState::Current` database must also run [`validate`] so
/// they can classify missing/altered current-version tables as schema-incompatibility errors
/// rather than raw SQLite query errors.
pub fn inspect(db: &rusqlite::Connection) -> rusqlite::Result<DatabaseState> {
    let version: i32 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if table_exists(db, "director_decisions")? {
        return Ok(DatabaseState::RemovedDirector);
    }
    if version == VERSION {
        return Ok(DatabaseState::Current);
    }
    if matches!(version, 12..=14) {
        validate(db)?;
        return Ok(DatabaseState::Legacy);
    }
    if version == 11 {
        validate_v11(db)?;
        return Ok(DatabaseState::Legacy);
    }
    if version == 10 {
        validate_v10(db)?;
        return Ok(DatabaseState::Legacy);
    }
    if version == 9 {
        validate_v9(db)?;
        return Ok(DatabaseState::Legacy);
    }
    if version == 8 {
        validate_v8(db)?;
        return Ok(DatabaseState::Legacy);
    }
    if matches!(version, 6 | 7) {
        validate_v6_to_v7(db)?;
        return Ok(DatabaseState::Legacy);
    }
    if version == 5 {
        validate_v5(db)?;
        return Ok(DatabaseState::Legacy);
    }
    if version == 4 {
        validate_v4(db)?;
        return Ok(DatabaseState::Legacy);
    }
    if matches!(version, 2 | 3) {
        validate_v1_to_v3(db)?;
        return Ok(DatabaseState::Legacy);
    }
    if version == 1 {
        validate_v1_to_v3(db)?;
        db.prepare("SELECT character_canon FROM scenes LIMIT 0")?;
        db.prepare(
            "SELECT session_id, natural_language_text, updated_at FROM character_canon LIMIT 0",
        )?;
        return Ok(DatabaseState::Legacy);
    }
    if version != 0 {
        return Ok(DatabaseState::UnsupportedVersion(version));
    }
    let objects: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name NOT LIKE 'sqlite_%')",
        [],
        |row| row.get(0),
    )?;
    if !objects {
        return Ok(DatabaseState::Empty);
    }
    // Historical releases had no layout version. Identify their core table explicitly;
    // the migration stages then check the particular old columns they support.
    if table_exists(db, "turns")?
        && table_exists(db, "sessions")?
        && table_exists(db, "scenes")?
        && db.prepare("SELECT id, session_id, request_id, turn_sequence, user_input, end_time, usage_json FROM turns LIMIT 0").is_ok()
        && db.prepare("SELECT id FROM sessions LIMIT 0").is_ok()
        && db.prepare("SELECT id, title, character_canon FROM scenes LIMIT 0").is_ok()
    {
        return Ok(DatabaseState::Legacy);
    }
    Ok(DatabaseState::Unrecognized)
}

/// Check the current table/column contract without creating or repairing anything.
pub fn validate(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    if table_exists(db, "scenes")? {
        return Err(rusqlite::Error::InvalidQuery);
    }
    for query in [
        "SELECT run_key, request_json, output_json FROM prepared_results LIMIT 0",
        "SELECT id, player_character, initial_time, scene_id, scene_title, scene_context, parent_session_id, parent_session_last_turn_id, context_revision, created_at FROM sessions LIMIT 0",
        "SELECT id, session_id, parent_turn_id, request_id, turn_sequence, user_input, end_time, usage_json, created_at FROM turns LIMIT 0",
        "SELECT session_id, last_turn_id FROM session_last_turns LIMIT 0",
        "SELECT id, session_id, request_id, parent_turn_id, kind, status, error, linked_turn_id, created_at, finished_at FROM generation_attempts LIMIT 0",
        "SELECT attempt_id, stage_index, stage, backend, model, input, output, usage_json, duration_ms, request_attempts, retry_wait_ms, cli_version, instructions_bytes, session_reused, physical_input_tokens, context_window, cache_strategy, prefix_cache_key, compacted, created_at FROM generation_stages LIMIT 0",
        "SELECT scope_key, backend, model, session_id, lane, state, attempt_id, record_json, updated_at FROM backend_conversations LIMIT 0",
        "SELECT scope_key, record_json FROM backend_prefix_caches LIMIT 0",
        "SELECT turn_id, kind, version, payload_json FROM commit_documents LIMIT 0",
        "SELECT session_id, kind, version, payload_json FROM initial_documents LIMIT 0",
        "SELECT namespace, cache_key, kind, version, payload_json FROM derived_documents LIMIT 0",
    ] {
        db.prepare(query)?;
    }
    Ok(())
}

fn validate_v11(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    validate_v9(db)?;
    db.prepare(
        "SELECT cache_strategy, prefix_cache_key, compacted FROM generation_stages LIMIT 0",
    )?;
    Ok(())
}

fn validate_v10(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    validate_v9(db)?;
    db.prepare("SELECT ephemeral_base_key FROM generation_stages LIMIT 0")?;
    Ok(())
}

fn validate_v9(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    for query in [
        "SELECT run_key, request_json, output_json FROM prepared_results LIMIT 0",
        "SELECT id, title, initial_time, context, created_at FROM scenes LIMIT 0",
        "SELECT id, player_character, initial_time, scene_id, parent_session_id, parent_session_last_turn_id, context_revision, created_at FROM sessions LIMIT 0",
        "SELECT id, session_id, parent_turn_id, request_id, turn_sequence, user_input, end_time, usage_json, created_at FROM turns LIMIT 0",
        "SELECT session_id, last_turn_id FROM session_last_turns LIMIT 0",
        "SELECT id, session_id, request_id, parent_turn_id, kind, status, error, linked_turn_id, created_at, finished_at FROM generation_attempts LIMIT 0",
        "SELECT attempt_id, stage_index, stage, backend, model, input, output, usage_json, duration_ms, request_attempts, retry_wait_ms, cli_version, instructions_bytes, session_reused, physical_input_tokens, context_window, created_at FROM generation_stages LIMIT 0",
        "SELECT scope_key, backend, model, session_id, lane, state, attempt_id, record_json, updated_at FROM backend_conversations LIMIT 0",
        "SELECT scope_key, record_json FROM backend_prefix_caches LIMIT 0",
        "SELECT turn_id, kind, version, payload_json FROM commit_documents LIMIT 0",
        "SELECT session_id, kind, version, payload_json FROM initial_documents LIMIT 0",
        "SELECT namespace, cache_key, kind, version, payload_json FROM derived_documents LIMIT 0",
    ] {
        db.prepare(query)?;
    }
    Ok(())
}

fn validate_v8(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    for query in [
        "SELECT run_key, request_json, output_json FROM prepared_results LIMIT 0",
        "SELECT id, title, initial_time, context, created_at FROM scenes LIMIT 0",
        "SELECT id, player_character, initial_time, scene_id, parent_session_id, parent_session_last_turn_id, context_revision, created_at FROM sessions LIMIT 0",
        "SELECT id, session_id, parent_turn_id, request_id, turn_sequence, user_input, end_time, usage_json, created_at FROM turns LIMIT 0",
        "SELECT session_id, last_turn_id FROM session_last_turns LIMIT 0",
        "SELECT id, session_id, request_id, parent_turn_id, kind, status, error, linked_turn_id, created_at, finished_at FROM generation_attempts LIMIT 0",
        "SELECT attempt_id, stage_index, stage, backend, model, input, output, usage_json, duration_ms, request_attempts, retry_wait_ms, cli_version, instructions_bytes, session_reused, created_at FROM generation_stages LIMIT 0",
        "SELECT scope_key, backend, model, session_id, lane, state, attempt_id, record_json, updated_at FROM backend_conversations LIMIT 0",
        "SELECT scope_key, record_json FROM backend_prefix_caches LIMIT 0",
        "SELECT turn_id, kind, version, payload_json FROM commit_documents LIMIT 0",
        "SELECT session_id, kind, version, payload_json FROM initial_documents LIMIT 0",
        "SELECT namespace, cache_key, kind, version, payload_json FROM derived_documents LIMIT 0",
    ] {
        db.prepare(query)?;
    }
    Ok(())
}

fn validate_v6_to_v7(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    for query in [
        "SELECT run_key, request_json, output_json FROM prepared_results LIMIT 0",
        "SELECT id, title, initial_time, context, created_at FROM scenes LIMIT 0",
        "SELECT id, player_character, initial_time, scene_id, parent_session_id, parent_session_last_turn_id, context_revision, created_at FROM sessions LIMIT 0",
        "SELECT id, session_id, parent_turn_id, request_id, turn_sequence, user_input, end_time, usage_json, created_at FROM turns LIMIT 0",
        "SELECT session_id, last_turn_id FROM session_last_turns LIMIT 0",
        "SELECT id, session_id, request_id, parent_turn_id, kind, status, error, linked_turn_id, created_at, finished_at FROM generation_attempts LIMIT 0",
        "SELECT attempt_id, stage_index, stage, backend, model, input, output, usage_json, duration_ms, request_attempts, retry_wait_ms, created_at FROM generation_stages LIMIT 0",
        "SELECT scope_key, backend, model, session_id, lane, state, attempt_id, record_json, updated_at FROM backend_conversations LIMIT 0",
        "SELECT scope_key, record_json FROM backend_prefix_caches LIMIT 0",
        "SELECT turn_id, kind, version, payload_json FROM commit_documents LIMIT 0",
        "SELECT session_id, kind, version, payload_json FROM initial_documents LIMIT 0",
        "SELECT namespace, cache_key, kind, version, payload_json FROM derived_documents LIMIT 0",
    ] {
        db.prepare(query)?;
    }
    Ok(())
}

fn validate_v5(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    for query in [
        "SELECT run_key, request_json, output_json FROM prepared_results LIMIT 0",
        "SELECT id, title, initial_time, context, created_at FROM scenes LIMIT 0",
        "SELECT id, player_character, initial_time, scene_id, parent_session_id, parent_session_last_turn_id, context_revision, created_at FROM sessions LIMIT 0",
        "SELECT id, session_id, parent_turn_id, request_id, turn_sequence, user_input, end_time, usage_json, created_at FROM turns LIMIT 0",
        "SELECT session_id, last_turn_id FROM session_last_turns LIMIT 0",
        "SELECT id, session_id, request_id, parent_turn_id, status, error, linked_turn_id, created_at, finished_at FROM generation_attempts LIMIT 0",
        "SELECT attempt_id, stage_index, stage, backend, model, input, output, usage_json, duration_ms, request_attempts, retry_wait_ms, created_at FROM generation_stages LIMIT 0",
        "SELECT scope_key, backend, model, session_id, lane, state, attempt_id, record_json, updated_at FROM backend_conversations LIMIT 0",
        "SELECT scope_key, record_json FROM backend_prefix_caches LIMIT 0",
        "SELECT turn_id, kind, version, payload_json FROM commit_documents LIMIT 0",
        "SELECT session_id, kind, version, payload_json FROM initial_documents LIMIT 0",
        "SELECT namespace, cache_key, kind, version, payload_json FROM derived_documents LIMIT 0",
    ] {
        db.prepare(query)?;
    }
    Ok(())
}

fn validate_v4(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    for query in [
        "SELECT run_key, request_json, output_json FROM prepared_results LIMIT 0",
        "SELECT id, title, initial_time, context, created_at FROM scenes LIMIT 0",
        "SELECT id, player_character, initial_time, scene_id, parent_session_id, parent_session_last_turn_id, context_revision, created_at FROM sessions LIMIT 0",
        "SELECT id, session_id, parent_turn_id, request_id, turn_sequence, user_input, end_time, usage_json, created_at FROM turns LIMIT 0",
        "SELECT session_id, last_turn_id FROM session_last_turns LIMIT 0",
        "SELECT id, session_id, request_id, parent_turn_id, status, error, linked_turn_id, created_at, finished_at FROM generation_attempts LIMIT 0",
        "SELECT attempt_id, stage_index, stage, backend, model, output, usage_json, duration_ms, request_attempts, retry_wait_ms, created_at FROM generation_stages LIMIT 0",
        "SELECT scope_key, backend, model, session_id, lane, state, attempt_id, record_json, updated_at FROM backend_conversations LIMIT 0",
        "SELECT scope_key, record_json FROM backend_prefix_caches LIMIT 0",
        "SELECT turn_id, kind, version, payload_json FROM commit_documents LIMIT 0",
        "SELECT session_id, kind, version, payload_json FROM initial_documents LIMIT 0",
        "SELECT namespace, cache_key, kind, version, payload_json FROM derived_documents LIMIT 0",
    ] {
        db.prepare(query)?;
    }
    Ok(())
}

fn validate_v1_to_v3(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    for query in [
        "SELECT run_key, step_index, request_json, output_json FROM activity_planner_steps LIMIT 0",
        "SELECT id, title, in_world_time, context, created_at FROM scenes LIMIT 0",
        "SELECT id, player_character, initial_time, scene_id, parent_session_id, parent_session_last_turn_id, context_revision, created_at FROM sessions LIMIT 0",
        "SELECT id, session_id, parent_turn_id, request_id, turn_sequence, user_input, end_time, usage_json, created_at FROM turns LIMIT 0",
        "SELECT session_id, last_turn_id FROM session_last_turns LIMIT 0",
        "SELECT id, session_id, request_id, parent_turn_id, status, error, linked_turn_id, created_at, finished_at FROM generation_attempts LIMIT 0",
        "SELECT attempt_id, stage_index, stage, provider, model, output, usage_json, duration_ms, request_attempts, retry_wait_ms, created_at FROM generation_stages LIMIT 0",
        "SELECT scope_key, backend, model, session_id, lane, state, attempt_id, record_json, updated_at FROM backend_conversations LIMIT 0",
        "SELECT scope_key, record_json FROM backend_prefix_caches LIMIT 0",
        "SELECT turn_id, kind, version, payload_json FROM commit_documents LIMIT 0",
        "SELECT session_id, kind, version, payload_json FROM initial_documents LIMIT 0",
        "SELECT namespace, cache_key, kind, version, payload_json FROM derived_documents LIMIT 0",
    ] {
        db.prepare(query)?;
    }
    Ok(())
}

fn table_exists(db: &rusqlite::Connection, table: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        [table],
        |row| row.get(0),
    )
}

#[cfg(test)]
mod tests {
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
}
