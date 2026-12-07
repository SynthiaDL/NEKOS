//! Offline migrations for supported historical NEKOS SQLite databases.
use nekos_storage_schema::rusqlite;
use std::collections::BTreeMap;

pub(crate) fn migrate(db: &mut rusqlite::Connection) -> rusqlite::Result<()> {
    let legacy_history = table_exists(db, "narrative_outputs")?;
    db.execute_batch(
        "PRAGMA journal_mode = WAL;
     PRAGMA synchronous = FULL;
     PRAGMA foreign_keys = ON;
     CREATE TABLE IF NOT EXISTS activity_initial_states (
         session_id TEXT PRIMARY KEY REFERENCES sessions(id), state_json TEXT NOT NULL
     );
     CREATE TABLE IF NOT EXISTS world_snapshots (
         turn_id TEXT PRIMARY KEY REFERENCES turns(id), state_json TEXT NOT NULL
     );
     CREATE TABLE IF NOT EXISTS activity_planner_steps (
         run_key TEXT NOT NULL, step_index INTEGER NOT NULL,
         request_json TEXT NOT NULL, output_json TEXT NOT NULL,
         PRIMARY KEY(run_key, step_index)
     );
     CREATE TABLE IF NOT EXISTS scenes (
         id TEXT PRIMARY KEY,
         title TEXT NOT NULL CHECK (length(trim(title)) > 0),
         character_canon TEXT NOT NULL,
         in_world_time TEXT NOT NULL,
         context TEXT NOT NULL,
         created_at INTEGER NOT NULL DEFAULT (unixepoch())
     );
     CREATE TABLE IF NOT EXISTS sessions (
         id TEXT PRIMARY KEY,
         player_character TEXT NOT NULL DEFAULT '',
         initial_time TEXT NOT NULL,
         scene_id TEXT REFERENCES scenes(id),
         parent_session_id TEXT REFERENCES sessions(id),
         parent_session_last_turn_id TEXT REFERENCES turns(id),
         created_at INTEGER NOT NULL DEFAULT (unixepoch())
     );
     CREATE TABLE IF NOT EXISTS corrector_threads (
         id INTEGER PRIMARY KEY AUTOINCREMENT,
         session_id TEXT NOT NULL REFERENCES sessions(id),
         lane TEXT NOT NULL,
         thread_id TEXT NOT NULL,
         fingerprint TEXT NOT NULL,
         full_context INTEGER NOT NULL,
         last_synced_turn_id TEXT REFERENCES turns(id),
         state TEXT NOT NULL DEFAULT 'clean',
         pending_attempt_id TEXT,
         pending_turn_id TEXT REFERENCES turns(id),
         cold_seed_tokens INTEGER NOT NULL DEFAULT 0,
         last_input_tokens INTEGER NOT NULL DEFAULT 0,
         last_cached_input_tokens INTEGER NOT NULL DEFAULT 0,
         last_cache_write_input_tokens INTEGER NOT NULL DEFAULT 0,
         ewma_new_tokens INTEGER NOT NULL DEFAULT 0,
         active INTEGER NOT NULL DEFAULT 1,
         created_at INTEGER NOT NULL DEFAULT (unixepoch()),
         updated_at INTEGER NOT NULL DEFAULT (unixepoch())
     );
     CREATE UNIQUE INDEX IF NOT EXISTS idx_corrector_threads_active
       ON corrector_threads(session_id, lane) WHERE active = 1;
     CREATE TABLE IF NOT EXISTS turns (
         id TEXT PRIMARY KEY,
         session_id TEXT NOT NULL REFERENCES sessions(id),
         parent_turn_id TEXT REFERENCES turns(id),
         request_id TEXT NOT NULL,
         turn_sequence INTEGER NOT NULL CHECK (turn_sequence > 0),
         user_input TEXT NOT NULL,
         end_time TEXT NOT NULL,
         usage_json TEXT NOT NULL,
         created_at INTEGER NOT NULL DEFAULT (unixepoch()),
         UNIQUE(session_id, request_id),
         UNIQUE(session_id, turn_sequence)
     );
     CREATE TABLE IF NOT EXISTS session_last_turns (
         session_id TEXT PRIMARY KEY REFERENCES sessions(id),
         last_turn_id TEXT REFERENCES turns(id)
     );
     CREATE TABLE IF NOT EXISTS narrative_outputs (
         turn_id TEXT PRIMARY KEY REFERENCES turns(id),
         natural_language_text TEXT NOT NULL CHECK (length(trim(natural_language_text)) > 0),
         options_json TEXT NOT NULL
     );
     CREATE TABLE IF NOT EXISTS character_canon (
         session_id TEXT PRIMARY KEY REFERENCES sessions(id),
         natural_language_text TEXT NOT NULL,
         updated_at INTEGER NOT NULL DEFAULT (unixepoch())
     );
     CREATE TABLE IF NOT EXISTS generation_attempts (
         id TEXT PRIMARY KEY,
         session_id TEXT NOT NULL REFERENCES sessions(id),
         request_id TEXT NOT NULL,
         parent_turn_id TEXT REFERENCES turns(id),
         status TEXT NOT NULL,
         error TEXT,
         linked_turn_id TEXT REFERENCES turns(id),
         created_at INTEGER NOT NULL DEFAULT (unixepoch()),
         finished_at INTEGER
     );
     CREATE TABLE IF NOT EXISTS generation_stages (
         attempt_id TEXT NOT NULL REFERENCES generation_attempts(id),
         stage_index INTEGER NOT NULL,
         stage TEXT NOT NULL,
         provider TEXT NOT NULL,
         model TEXT NOT NULL,
         output TEXT NOT NULL,
         usage_json TEXT NOT NULL,
         duration_ms INTEGER NOT NULL DEFAULT 0,
         request_attempts INTEGER NOT NULL DEFAULT 0,
         retry_wait_ms INTEGER NOT NULL DEFAULT 0,
         created_at INTEGER NOT NULL DEFAULT (unixepoch()),
         PRIMARY KEY(attempt_id, stage_index)
     );
     CREATE TABLE IF NOT EXISTS writer_caches (
         id INTEGER PRIMARY KEY AUTOINCREMENT,
         session_id TEXT NOT NULL REFERENCES sessions(id),
         model TEXT NOT NULL,
         fingerprint TEXT NOT NULL,
         anchor_turn_id TEXT REFERENCES turns(id),
         cache_name TEXT NOT NULL UNIQUE,
         expires_at TEXT NOT NULL,
         cached_tokens INTEGER NOT NULL,
         created_at INTEGER NOT NULL DEFAULT (unixepoch())
     );
     CREATE TABLE IF NOT EXISTS writer_responses (
         turn_id TEXT PRIMARY KEY REFERENCES turns(id),
         model TEXT NOT NULL,
         content_json TEXT NOT NULL
     );
     CREATE INDEX IF NOT EXISTS idx_turns_parent ON turns(parent_turn_id);
     CREATE TABLE IF NOT EXISTS balance_labels (
         turn_id TEXT NOT NULL REFERENCES turns(id),
         version TEXT NOT NULL,
         labels_json TEXT NOT NULL,
         PRIMARY KEY(turn_id, version)
     );",
    )?;
    migrate_legacy_columns(db)?;
    migrate_request_id_scope(db)?;
    migrate_generation_stage_metrics(db)?;
    for column in ["usage_calls", "seed_input_chars", "ewma_growth_tokens"] {
        if !table_has_column(db, "corrector_threads", column)? {
            db.execute(
                &format!(
                    "ALTER TABLE corrector_threads ADD COLUMN {column} INTEGER NOT NULL DEFAULT 0"
                ),
                [],
            )?;
        }
    }
    if !table_has_column(db, "corrector_threads", "backend")? {
        db.execute("ALTER TABLE corrector_threads ADD COLUMN backend TEXT NOT NULL DEFAULT 'codex-app-server'", [])?;
    }
    db.execute_batch("DROP INDEX IF EXISTS idx_corrector_threads_active;
    CREATE UNIQUE INDEX idx_corrector_threads_active ON corrector_threads(session_id, lane, backend) WHERE active = 1;")?;
    migrate_legacy_scene_context(db)?;
    migrate_legacy_session_times(db)?;
    migrate_narrative_history(db, legacy_history)?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS backend_conversations (
    scope_key TEXT PRIMARY KEY,backend TEXT NOT NULL,model TEXT NOT NULL,session_id TEXT NOT NULL,lane TEXT NOT NULL,state TEXT NOT NULL,attempt_id TEXT,record_json TEXT NOT NULL,updated_at INTEGER NOT NULL DEFAULT(unixepoch()));
    CREATE INDEX IF NOT EXISTS backend_conversations_attempt ON backend_conversations(attempt_id);
    CREATE TABLE IF NOT EXISTS backend_prefix_caches(scope_key TEXT PRIMARY KEY,record_json TEXT NOT NULL);")?;
    let migrated: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM schema_migrations WHERE name='inference-separation-v1')",
        [],
        |r| r.get(0),
    )?;
    if !migrated {
        let tx = db.transaction()?;
        tx.execute_batch("UPDATE corrector_threads SET active=0,state='stale'; INSERT INTO schema_migrations(name) VALUES('inference-separation-v1');")?;
        tx.commit()?;
    }

    db.execute_batch(
        "DROP TABLE IF EXISTS simulator_timeline_entries;
     DROP TABLE IF EXISTS scene_timeline_entries;
     DROP TABLE IF EXISTS compacted_states;",
    )?;
    migrate_scene_layout(db)?;
    migrate_documents(db)?;
    Ok(())
}

fn migrate_legacy_columns(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    if !table_has_column(db, "scenes", "in_world_time")? {
        db.execute(
            "ALTER TABLE scenes ADD COLUMN in_world_time TEXT NOT NULL DEFAULT ''",
            [],
        )?;
    }
    if !table_has_column(db, "scenes", "context")? {
        db.execute(
            "ALTER TABLE scenes ADD COLUMN context TEXT NOT NULL DEFAULT ''",
            [],
        )?;
    }
    if !table_has_column(db, "sessions", "scene_id")? {
        db.execute(
            "ALTER TABLE sessions ADD COLUMN scene_id TEXT REFERENCES scenes(id)",
            [],
        )?;
    }
    if !table_has_column(db, "sessions", "player_character")? {
        db.execute(
            "ALTER TABLE sessions ADD COLUMN player_character TEXT NOT NULL DEFAULT ''",
            [],
        )?;
    }
    if !table_has_column(db, "sessions", "initial_time")? {
        db.execute(
            "ALTER TABLE sessions ADD COLUMN initial_time TEXT NOT NULL DEFAULT ''",
            [],
        )?;
    }
    if !table_has_column(db, "sessions", "context_revision")? {
        db.execute(
            "ALTER TABLE sessions ADD COLUMN context_revision INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    Ok(())
}

fn migrate_request_id_scope(db: &mut rusqlite::Connection) -> rusqlite::Result<()> {
    let create_sql: String = db.query_row(
        "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'turns'",
        [],
        |row| row.get(0),
    )?;
    let normalized = create_sql
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    if !normalized.contains("request_id text not null unique") {
        return Ok(());
    }

    let foreign_keys: bool = db.query_row("PRAGMA foreign_keys", [], |row| row.get(0))?;
    db.pragma_update(None, "foreign_keys", false)?;
    let result = (|| {
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE turns_new (
             id TEXT PRIMARY KEY,
             session_id TEXT NOT NULL REFERENCES sessions(id),
             parent_turn_id TEXT REFERENCES turns_new(id),
             request_id TEXT NOT NULL,
             turn_sequence INTEGER NOT NULL CHECK (turn_sequence > 0),
             user_input TEXT NOT NULL,
             end_time TEXT NOT NULL,
             usage_json TEXT NOT NULL,
             created_at INTEGER NOT NULL DEFAULT (unixepoch()),
             UNIQUE(session_id, request_id),
             UNIQUE(session_id, turn_sequence)
         );
         INSERT INTO turns_new
             (id, session_id, parent_turn_id, request_id, turn_sequence, user_input,
              end_time, usage_json, created_at)
         SELECT id, session_id, parent_turn_id, request_id, turn_sequence, user_input,
                end_time, usage_json, created_at
         FROM turns;
         DROP TABLE turns;
         ALTER TABLE turns_new RENAME TO turns;
         CREATE INDEX idx_turns_parent ON turns(parent_turn_id);
",
        )?;
        if tx.prepare("PRAGMA foreign_key_check")?.exists([])? {
            return Err(rusqlite::Error::InvalidQuery);
        }
        tx.commit()
    })();
    let restored = db.pragma_update(None, "foreign_keys", foreign_keys);
    result.and(restored)
}

fn migrate_generation_stage_metrics(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    for (column, definition) in [
        ("duration_ms", "INTEGER NOT NULL DEFAULT 0"),
        ("request_attempts", "INTEGER NOT NULL DEFAULT 0"),
        ("retry_wait_ms", "INTEGER NOT NULL DEFAULT 0"),
    ] {
        if !table_has_column(db, "generation_stages", column)? {
            db.execute(
                &format!("ALTER TABLE generation_stages ADD COLUMN {column} {definition}"),
                [],
            )?;
        }
    }
    Ok(())
}

fn migrate_legacy_scene_context(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    if table_has_column(db, "scenes", "end_time")? {
        db.execute(
            "UPDATE scenes SET in_world_time = end_time WHERE in_world_time = ''",
            [],
        )?;
    }
    if !table_exists(db, "scene_timeline_entries")? {
        return Ok(());
    }
    let mut contexts = BTreeMap::<String, String>::new();
    let mut statement = db.prepare(
        "SELECT scene_id, entry_type, value FROM scene_timeline_entries ORDER BY scene_id, entry_index",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    for row in rows {
        let (scene_id, kind, value) = row?;
        let context = contexts.entry(scene_id).or_default();
        if kind == "time" {
            if !context.is_empty() {
                context.push('\n');
            }
            context.push_str("### 时间：");
            context.push_str(&value);
            context.push_str("\n\n世界：\n");
        } else {
            context.push_str(&value);
            context.push('\n');
        }
    }
    drop(statement);
    for (scene_id, context) in contexts {
        db.execute(
            "UPDATE scenes SET context = ?2 WHERE id = ?1 AND context = ''",
            rusqlite::params![scene_id, context],
        )?;
    }
    Ok(())
}

fn migrate_legacy_session_times(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    if table_exists(db, "compacted_states")? {
        db.execute(
            "UPDATE sessions
             SET initial_time = COALESCE(
                 (SELECT in_world_time FROM compacted_states
                  WHERE compacted_states.session_id = sessions.id
                  ORDER BY through_turn_sequence LIMIT 1),
                 initial_time
             )
             WHERE initial_time = ''",
            [],
        )?;
    }
    db.execute(
        "UPDATE sessions
         SET initial_time = COALESCE(
             (SELECT in_world_time FROM scenes WHERE scenes.id = sessions.scene_id),
             (SELECT end_time FROM turns WHERE turns.session_id = sessions.id ORDER BY turn_sequence LIMIT 1),
             initial_time
         )
         WHERE initial_time = ''",
        [],
    )?;
    Ok(())
}

fn migrate_narrative_history(db: &mut rusqlite::Connection, legacy: bool) -> rusqlite::Result<()> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
             name TEXT PRIMARY KEY, applied_at INTEGER NOT NULL DEFAULT (unixepoch())
         );
         CREATE TABLE IF NOT EXISTS narrative_migration_backups (
             migration_name TEXT NOT NULL, turn_id TEXT NOT NULL,
             original_text TEXT NOT NULL, PRIMARY KEY(migration_name, turn_id)
         );
         CREATE TABLE IF NOT EXISTS writer_response_migration_backups (
             migration_name TEXT NOT NULL, turn_id TEXT NOT NULL,
             model TEXT NOT NULL, content_json TEXT NOT NULL,
             PRIMARY KEY(migration_name, turn_id)
         );",
    )?;
    let applied: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM schema_migrations WHERE name=?1)",
        [NARRATIVE_HISTORY_MIGRATION],
        |row| row.get(0),
    )?;
    if !applied {
        if legacy {
            tx.execute(
                "INSERT INTO narrative_migration_backups(migration_name, turn_id, original_text)
                 SELECT ?1, turn_id, natural_language_text FROM narrative_outputs
                 WHERE instr(natural_language_text, '\\n') > 0",
                [NARRATIVE_HISTORY_MIGRATION],
            )?;
            tx.execute(
                "INSERT INTO writer_response_migration_backups(migration_name, turn_id, model, content_json)
                 SELECT ?1, turn_id, model, content_json FROM writer_responses",
                [NARRATIVE_HISTORY_MIGRATION],
            )?;
            tx.execute_batch(
                "UPDATE narrative_outputs SET natural_language_text = replace(
                     replace(natural_language_text, '\\r\\n', char(10)), '\\n', char(10)
                 ) WHERE instr(natural_language_text, '\\n') > 0;
                 DELETE FROM writer_responses;
                 DELETE FROM writer_caches;
                 DELETE FROM activity_planner_steps;
                 UPDATE corrector_threads SET active=0, updated_at=unixepoch() WHERE active=1;",
            )?;
        }
        tx.execute(
            "INSERT INTO schema_migrations(name) VALUES (?1)",
            [NARRATIVE_HISTORY_MIGRATION],
        )?;
    }
    tx.commit()
}

pub(super) fn table_exists(db: &rusqlite::Connection, table: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table],
        |row| row.get(0),
    )
}

pub(super) fn table_has_column(
    db: &rusqlite::Connection,
    table: &str,
    column: &str,
) -> rusqlite::Result<bool> {
    if !table_exists(db, table)? {
        return Ok(false);
    }
    let mut statement = db.prepare(&format!("PRAGMA table_info({table})"))?;
    let columns = statement
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(columns.iter().any(|candidate| candidate == column))
}

const NARRATIVE_HISTORY_MIGRATION: &str = "narrative-newlines-and-history-v1";

/// Compatibility import only. Active storage code never interprets these business payloads.
fn migrate_documents(db: &mut rusqlite::Connection) -> rusqlite::Result<()> {
    let migrated: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM schema_migrations WHERE name='component-documents-v1')",
        [],
        |r| r.get(0),
    )?;
    if migrated {
        return Ok(());
    }
    let tx = db.transaction()?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS commit_documents (
        turn_id TEXT NOT NULL REFERENCES turns(id),kind TEXT NOT NULL,version INTEGER NOT NULL CHECK(version>0),payload_json TEXT,
        PRIMARY KEY(turn_id,kind));
        CREATE TABLE IF NOT EXISTS initial_documents (
        session_id TEXT NOT NULL REFERENCES sessions(id),kind TEXT NOT NULL,version INTEGER NOT NULL CHECK(version>0),payload_json TEXT,
        PRIMARY KEY(session_id,kind));
        CREATE TABLE IF NOT EXISTS derived_documents (
        namespace TEXT NOT NULL,cache_key TEXT NOT NULL,kind TEXT NOT NULL,version INTEGER NOT NULL CHECK(version>0),payload_json TEXT NOT NULL,
        PRIMARY KEY(namespace,cache_key));")?;
    tx.execute_batch("INSERT OR IGNORE INTO commit_documents(turn_id,kind,version,payload_json)
        SELECT turn_id,'nekos.narrative',1,json_object('narrative',natural_language_text,'options',json(options_json)) FROM narrative_outputs;
        INSERT OR IGNORE INTO commit_documents(turn_id,kind,version,payload_json)
        SELECT turn_id,'nekos.response.writer',1,json_object('model',model,'message',json(content_json)) FROM writer_responses;
        INSERT OR IGNORE INTO commit_documents(turn_id,kind,version,payload_json)
        SELECT turn_id,'nekos.world',CASE WHEN json_valid(state_json) THEN max(1,coalesce(json_extract(state_json,'$.version'),16)) ELSE 16 END,state_json FROM world_snapshots;
        INSERT OR IGNORE INTO initial_documents(session_id,kind,version,payload_json)
        SELECT session_id,'nekos.world',CASE WHEN json_valid(state_json) THEN max(1,coalesce(json_extract(state_json,'$.version'),16)) ELSE 16 END,state_json FROM activity_initial_states;
        INSERT OR IGNORE INTO derived_documents(namespace,cache_key,kind,version,payload_json)
        SELECT 'nekos.balance/' || version,turn_id,'nekos.balance',1,labels_json FROM balance_labels;
        INSERT INTO schema_migrations(name) VALUES('component-documents-v1');")?;
    tx.commit()
}

/// Bring migrated databases to the same scene layout as fresh databases.
/// Keep an exact historical table copy; daily writes never inspect old columns.
fn migrate_scene_layout(db: &mut rusqlite::Connection) -> rusqlite::Result<()> {
    const NAME: &str = "canonical-scene-layout-v1";
    let applied: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM schema_migrations WHERE name=?1)",
        [NAME],
        |r| r.get(0),
    )?;
    if applied {
        return Ok(());
    }
    let old = table_has_column(db, "scenes", "initial_time")?
        || table_has_column(db, "scenes", "end_time")?;
    // Dropping the parent table requires temporarily disabling FK enforcement.
    // Check all references before commit and restore the setting on every exit.
    let foreign_keys: bool = db.query_row("PRAGMA foreign_keys", [], |r| r.get(0))?;
    db.pragma_update(None, "foreign_keys", false)?;
    let result = (|| {
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if old {
            tx.execute_batch("CREATE TABLE scene_layout_backups AS SELECT * FROM scenes;
                CREATE TABLE scenes_current (
                    id TEXT PRIMARY KEY, title TEXT NOT NULL CHECK(length(trim(title))>0),
                    character_canon TEXT NOT NULL, in_world_time TEXT NOT NULL,
                    context TEXT NOT NULL, created_at INTEGER NOT NULL DEFAULT(unixepoch())
                );
                INSERT INTO scenes_current(id,title,character_canon,in_world_time,context,created_at)
                    SELECT id,title,character_canon,in_world_time,context,created_at FROM scenes;
                DROP TABLE scenes;
                ALTER TABLE scenes_current RENAME TO scenes;")?;
            if tx.prepare("PRAGMA foreign_key_check")?.exists([])? {
                return Err(rusqlite::Error::InvalidQuery);
            }
        }
        tx.execute("INSERT INTO schema_migrations(name) VALUES(?1)", [NAME])?;
        tx.commit()
    })();
    let restored = db.pragma_update(None, "foreign_keys", foreign_keys);
    result.and(restored)
}

pub(crate) fn migrate_v7_to_v8(tx: &rusqlite::Connection) -> rusqlite::Result<()> {
    tx.execute_batch(
        "ALTER TABLE generation_stages ADD COLUMN cli_version TEXT;
         ALTER TABLE generation_stages ADD COLUMN instructions_bytes INTEGER;
         ALTER TABLE generation_stages ADD COLUMN session_reused INTEGER;",
    )
}

pub(crate) fn migrate_v8_to_v9(tx: &rusqlite::Connection) -> rusqlite::Result<()> {
    tx.execute_batch(
        "ALTER TABLE generation_stages ADD COLUMN physical_input_tokens INTEGER;
         ALTER TABLE generation_stages ADD COLUMN context_window INTEGER;",
    )
}

pub(crate) fn migrate_v9_to_v10(tx: &rusqlite::Connection) -> rusqlite::Result<()> {
    tx.execute_batch("ALTER TABLE generation_stages ADD COLUMN ephemeral_base_key TEXT")
}

pub(crate) fn migrate_v10_to_v11(tx: &rusqlite::Connection) -> rusqlite::Result<()> {
    tx.execute_batch(
        "DROP INDEX IF EXISTS idx_generation_stages_base_sync;
         ALTER TABLE generation_stages RENAME COLUMN ephemeral_base_key TO prefix_cache_key;
         ALTER TABLE generation_stages ADD COLUMN cache_strategy TEXT;
         ALTER TABLE generation_stages ADD COLUMN compacted INTEGER;
         CREATE INDEX IF NOT EXISTS idx_generation_stages_prefix_cache
             ON generation_stages(prefix_cache_key, created_at, attempt_id, stage_index)
             WHERE prefix_cache_key IS NOT NULL;
         DELETE FROM backend_conversations;
         DELETE FROM backend_prefix_caches;",
    )
}

pub(crate) fn migrate_v11_to_v12(tx: &rusqlite::Connection) -> rusqlite::Result<()> {
    tx.execute_batch(
        "CREATE TABLE sessions_new (
             id TEXT PRIMARY KEY,
             player_character TEXT NOT NULL DEFAULT '',
             context_revision INTEGER NOT NULL DEFAULT 0,
             initial_time TEXT NOT NULL,
             scene_id TEXT,
             scene_title TEXT,
             scene_context TEXT,
             parent_session_id TEXT REFERENCES sessions_new(id),
             parent_session_last_turn_id TEXT REFERENCES turns(id),
             created_at INTEGER NOT NULL DEFAULT (unixepoch()),
             CHECK (
                 (scene_id IS NULL AND scene_title IS NULL AND scene_context IS NULL)
                 OR (
                     scene_id IS NOT NULL AND length(trim(scene_id)) > 0
                     AND scene_title IS NOT NULL AND length(trim(scene_title)) > 0
                     AND scene_context IS NOT NULL
                 )
             )
         );
         INSERT INTO sessions_new
             (id, player_character, context_revision, initial_time,
              scene_id, scene_title, scene_context,
              parent_session_id, parent_session_last_turn_id, created_at)
         SELECT
             s.id, s.player_character, s.context_revision, s.initial_time,
             s.scene_id, sc.title, sc.context,
             s.parent_session_id, s.parent_session_last_turn_id, s.created_at
         FROM sessions s
         LEFT JOIN scenes sc ON sc.id = s.scene_id;
         DROP TABLE sessions;
         ALTER TABLE sessions_new RENAME TO sessions;
         DROP TABLE scenes;",
    )
}

pub(crate) fn migrate_v12_to_v13(tx: &rusqlite::Connection) -> anyhow::Result<usize> {
    let mut stmt = tx.prepare("SELECT scope_key, backend, record_json FROM backend_conversations")?;
    let rows: Vec<(String, String, String)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    drop(stmt);

    let mut updated = 0usize;
    for (scope_key, backend, raw) in rows {
        let Ok(mut record) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let Some(object) = record.as_object_mut() else {
            continue;
        };
        if object.contains_key("sealed_prefix_count") {
            continue;
        }
        let has_handle = object
            .get("handle")
            .is_some_and(serde_json::Value::is_string);
        let value = if backend == "antigravity" && has_handle {
            serde_json::Value::from(0_u64)
        } else {
            serde_json::Value::Null
        };
        object.insert("sealed_prefix_count".into(), value);
        let encoded = serde_json::to_string(&record)?;
        tx.execute(
            "UPDATE backend_conversations SET record_json = ?1 WHERE scope_key = ?2",
            rusqlite::params![encoded, scope_key],
        )?;
        updated += 1;
    }
    Ok(updated)
}

pub(crate) struct V14ConversationMigration {
    pub(crate) updated_rows: usize,
    pub(crate) removed_antigravity: u64,
}

pub(crate) fn migrate_v13_to_v14(
    tx: &rusqlite::Connection,
) -> anyhow::Result<V14ConversationMigration> {
    let mut stmt = tx.prepare("SELECT scope_key, backend, record_json FROM backend_conversations")?;
    let rows: Vec<(String, String, String)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    drop(stmt);

    let mut updated_rows = 0usize;
    let mut removed_antigravity = 0u64;
    for (scope_key, backend, raw) in rows {
        if backend == "antigravity" {
            tx.execute(
                "DELETE FROM backend_conversations WHERE scope_key = ?1",
                rusqlite::params![scope_key],
            )?;
            removed_antigravity += 1;
            updated_rows += 1;
            continue;
        }
        let Ok(mut record) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let Some(object) = record.as_object_mut() else {
            continue;
        };
        if object.remove("sealed_prefix_count").is_none() {
            continue;
        }
        let encoded = serde_json::to_string(&record)?;
        tx.execute(
            "UPDATE backend_conversations SET record_json = ?1 WHERE scope_key = ?2",
            rusqlite::params![encoded, scope_key],
        )?;
        updated_rows += 1;
    }
    Ok(V14ConversationMigration {
        updated_rows,
        removed_antigravity,
    })
}

pub(crate) fn migrate_v14_to_v15(tx: &rusqlite::Connection) -> anyhow::Result<usize> {
    let updated = tx.execute(
        "UPDATE generation_stages
         SET cache_strategy = NULL
         WHERE cache_strategy = 'implicit_cross_session'",
        [],
    )?;
    let mut stmt = tx.prepare(
        "SELECT attempt_id, stage_index, cache_strategy
         FROM generation_stages
         WHERE cache_strategy IS NOT NULL
           AND cache_strategy NOT IN ('explicit_cross_session', 'single_session_only')
         ORDER BY attempt_id, stage_index
         LIMIT 1",
    )?;
    let invalid: Option<(String, i64, rusqlite::types::Value)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .next()
        .transpose()?;
    if let Some((attempt_id, stage_index, value)) = invalid {
        anyhow::bail!(
            "generation_stages/{attempt_id}/{stage_index} contains unrecognized cache_strategy {value:?}"
        );
    }
    Ok(updated)
}

#[cfg(test)]
mod tests {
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
}
