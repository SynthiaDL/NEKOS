-- Historical SQLite layout before component document import. Independent of runtime initialization.
PRAGMA user_version = 0;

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
);
CREATE TABLE schema_migrations (name TEXT PRIMARY KEY, applied_at INTEGER NOT NULL DEFAULT (unixepoch()));
CREATE TABLE narrative_migration_backups (migration_name TEXT NOT NULL, turn_id TEXT NOT NULL, original_text TEXT NOT NULL, PRIMARY KEY(migration_name, turn_id));
CREATE TABLE writer_response_migration_backups (migration_name TEXT NOT NULL, turn_id TEXT NOT NULL, model TEXT NOT NULL, content_json TEXT NOT NULL, PRIMARY KEY(migration_name, turn_id));
CREATE TABLE commit_documents (turn_id TEXT NOT NULL REFERENCES turns(id), kind TEXT NOT NULL, version INTEGER NOT NULL CHECK(version>0), payload_json TEXT, PRIMARY KEY(turn_id,kind));
CREATE TABLE initial_documents (session_id TEXT NOT NULL REFERENCES sessions(id), kind TEXT NOT NULL, version INTEGER NOT NULL CHECK(version>0), payload_json TEXT, PRIMARY KEY(session_id,kind));
CREATE TABLE derived_documents (namespace TEXT NOT NULL, cache_key TEXT NOT NULL, kind TEXT NOT NULL, version INTEGER NOT NULL CHECK(version>0), payload_json TEXT NOT NULL, PRIMARY KEY(namespace,cache_key));
