-- Canonical SQLite layout. Connection settings and version publication are caller-owned.

CREATE TABLE IF NOT EXISTS prepared_results (
    run_key TEXT PRIMARY KEY,
    request_json TEXT NOT NULL,
    output_json TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY,
    player_character TEXT NOT NULL DEFAULT '',
    context_revision INTEGER NOT NULL DEFAULT 0,
    initial_time TEXT NOT NULL,
    scene_id TEXT,
    scene_title TEXT,
    scene_context TEXT,
    parent_session_id TEXT REFERENCES sessions(id),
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

CREATE TABLE IF NOT EXISTS generation_attempts (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL REFERENCES sessions(id),
    request_id TEXT NOT NULL,
    parent_turn_id TEXT REFERENCES turns(id),
    kind TEXT NOT NULL,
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
    backend TEXT NOT NULL,
    model TEXT NOT NULL,
    input TEXT,
    output TEXT NOT NULL,
    usage_json TEXT NOT NULL,
    duration_ms INTEGER NOT NULL DEFAULT 0,
    request_attempts INTEGER NOT NULL DEFAULT 0,
    retry_wait_ms INTEGER NOT NULL DEFAULT 0,
    cli_version TEXT,
    instructions_bytes INTEGER,
    session_reused INTEGER,
    physical_input_tokens INTEGER,
    context_window INTEGER,
    cache_strategy TEXT,
    prefix_cache_key TEXT,
    compacted INTEGER,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY(attempt_id, stage_index)
);

CREATE INDEX IF NOT EXISTS idx_generation_stages_prefix_cache
    ON generation_stages(prefix_cache_key, created_at, attempt_id, stage_index)
    WHERE prefix_cache_key IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_turns_parent ON turns(parent_turn_id);

CREATE TABLE IF NOT EXISTS backend_conversations (
    scope_key TEXT PRIMARY KEY,
    backend TEXT NOT NULL,
    model TEXT NOT NULL,
    session_id TEXT NOT NULL,
    lane TEXT NOT NULL,
    state TEXT NOT NULL,
    attempt_id TEXT,
    record_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL DEFAULT (unixepoch())
);

CREATE INDEX IF NOT EXISTS backend_conversations_attempt
    ON backend_conversations(attempt_id);

CREATE TABLE IF NOT EXISTS backend_prefix_caches (
    scope_key TEXT PRIMARY KEY, record_json TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS commit_documents (
    turn_id TEXT NOT NULL REFERENCES turns(id),
    kind TEXT NOT NULL,
    version INTEGER NOT NULL CHECK (version > 0),
    payload_json TEXT,
    PRIMARY KEY (turn_id, kind)
);

CREATE TABLE IF NOT EXISTS initial_documents (
    session_id TEXT NOT NULL REFERENCES sessions(id),
    kind TEXT NOT NULL,
    version INTEGER NOT NULL CHECK (version > 0),
    payload_json TEXT,
    PRIMARY KEY (session_id, kind)
);

CREATE TABLE IF NOT EXISTS derived_documents (
    namespace TEXT NOT NULL,
    cache_key TEXT NOT NULL,
    kind TEXT NOT NULL,
    version INTEGER NOT NULL CHECK (version > 0),
    payload_json TEXT NOT NULL,
    PRIMARY KEY (namespace, cache_key)
);
