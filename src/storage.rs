use std::{collections::BTreeMap, path::Path};

use tokio_rusqlite::{Connection, rusqlite, rusqlite::OptionalExtension};
use uuid::Uuid;

use crate::{
    Error, Result,
    runtime_types::{
        ArchivedTurn, CompletedTurn, ContextDraft, CorrectorThread, GenerationAttempt,
        GenerationStage, NarrativeOutput, PendingTurn, Scene, Session, SuggestedOption,
        TranscriptTurn, WriterCache, WriterContent,
    },
    scene_file::SceneFile,
};

#[derive(Clone)]
pub struct Storage {
    connection: Connection,
}

impl Storage {
    pub async fn open(path: impl AsRef<Path>) -> Result<Self> {
        let connection = Connection::open(path).await?;
        let legacy_director = connection
            .call(|db| table_exists(db, "director_decisions"))
            .await?;
        if legacy_director {
            return Err(Error::IncompatibleDatabaseSchema(
                "this database uses the removed Director schema; use --database with a new path (the old file was not modified)".into(),
            ));
        }
        let storage = Self { connection };
        storage.migrate().await?;
        Ok(storage)
    }

    #[allow(clippy::too_many_lines)]
    async fn migrate(&self) -> Result<()> {
        self.connection
            .call(|db| {
                db.execute_batch(
                    "PRAGMA journal_mode = WAL;
                     PRAGMA synchronous = FULL;
                     PRAGMA foreign_keys = ON;
                     CREATE TABLE IF NOT EXISTS activity_initial_states (
                         session_id TEXT PRIMARY KEY REFERENCES sessions(id), state_json TEXT NOT NULL
                     );
                     CREATE TABLE IF NOT EXISTS activity_snapshots (
                         turn_id TEXT PRIMARY KEY REFERENCES turns(id), state_json TEXT NOT NULL
                     );
                     CREATE TABLE IF NOT EXISTS activity_planner_steps (
                         run_key TEXT NOT NULL, step_index INTEGER NOT NULL,
                         request_json TEXT NOT NULL, output_json TEXT NOT NULL,
                         PRIMARY KEY(run_key, step_index)
                     );
                     CREATE TABLE IF NOT EXISTS sequence_initial_states (
                         session_id TEXT PRIMARY KEY REFERENCES sessions(id),
                         state_json TEXT NOT NULL
                     );
                     CREATE TABLE IF NOT EXISTS sequence_snapshots (
                         turn_id TEXT PRIMARY KEY REFERENCES turns(id),
                         state_json TEXT NOT NULL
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
                     CREATE INDEX IF NOT EXISTS idx_turns_parent ON turns(parent_turn_id);",
                )?;
                migrate_legacy_columns(db)?;
                migrate_request_id_scope(db)?;
                migrate_generation_stage_metrics(db)?;
                for column in ["usage_calls", "seed_input_chars", "ewma_growth_tokens"] {
                    if !table_has_column(db, "corrector_threads", column)? {
                        db.execute(&format!("ALTER TABLE corrector_threads ADD COLUMN {column} INTEGER NOT NULL DEFAULT 0"), [])?;
                    }
                }
                if !table_has_column(db, "corrector_threads", "backend")? {
                    db.execute("ALTER TABLE corrector_threads ADD COLUMN backend TEXT NOT NULL DEFAULT 'codex-app-server'", [])?;
                }
                db.execute_batch("DROP INDEX IF EXISTS idx_corrector_threads_active;
                    CREATE UNIQUE INDEX idx_corrector_threads_active ON corrector_threads(session_id, lane, backend) WHERE active = 1;")?;
                migrate_legacy_scene_context(db)?;
                migrate_legacy_session_times(db)?;
                normalize_escaped_narrative_newlines(db)?;
                db.execute_batch(
                    "DROP TABLE IF EXISTS simulator_timeline_entries;
                     DROP TABLE IF EXISTS scene_timeline_entries;
                     DROP TABLE IF EXISTS compacted_states;",
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn create_session(
        &self,
        initial_time: &str,
        canon: &str,
        player_character: &str,
    ) -> Result<Session> {
        validate_player_character(player_character)?;
        let sequence_json = serde_json::to_string(&crate::sequence::SequenceState::default())?;
        let activity_json = serde_json::to_string(&crate::activities::ActivityState::default())?;
        let id = Uuid::now_v7().to_string();
        let values = (
            id.clone(),
            player_character.trim().to_owned(),
            initial_time.to_owned(),
            canon.to_owned(),
        );
        self.connection
            .call(move |db| {
                let tx = db.transaction()?;
                tx.execute(
                    "INSERT INTO sessions(id, player_character, initial_time) VALUES (?1, ?2, ?3)",
                    rusqlite::params![values.0, values.1, values.2],
                )?;
                tx.execute(
                    "INSERT INTO session_last_turns(session_id, last_turn_id) VALUES (?1, NULL)",
                    [&values.0],
                )?;
                tx.execute(
                    "INSERT INTO character_canon(session_id, natural_language_text) VALUES (?1, ?2)",
                    rusqlite::params![values.0, values.3],
                )?;
                tx.execute("INSERT INTO sequence_initial_states(session_id, state_json) VALUES (?1, ?2)",
                    rusqlite::params![values.0, sequence_json])?;
                tx.execute("INSERT INTO activity_initial_states(session_id, state_json) VALUES (?1, ?2)",
                    rusqlite::params![values.0, activity_json])?;
                tx.commit()?;
                Ok(())
            })
            .await?;
        self.get_session(&id).await
    }

    pub async fn import_scene(&self, scene: SceneFile) -> Result<Scene> {
        scene.validate()?;
        let result = Scene {
            id: scene.id.clone(),
            title: scene.title.clone(),
        };
        let has_legacy_time_columns = self
            .connection
            .call(|db| {
                Ok(table_has_column(db, "scenes", "initial_time")?
                    && table_has_column(db, "scenes", "end_time")?)
            })
            .await?;
        self.connection
            .call(move |db| {
                if has_legacy_time_columns {
                    db.execute(
                        "INSERT INTO scenes
                         (id, title, character_canon, initial_time, end_time, in_world_time, context)
                         VALUES (?1, ?2, ?3, ?4, ?4, ?4, ?5)",
                        rusqlite::params![
                            scene.id,
                            scene.title,
                            scene.character_canon,
                            scene.current_time,
                            scene.context
                        ],
                    )?;
                } else {
                    db.execute(
                        "INSERT INTO scenes(id, title, character_canon, in_world_time, context)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                        rusqlite::params![
                            scene.id,
                            scene.title,
                            scene.character_canon,
                            scene.current_time,
                            scene.context
                        ],
                    )?;
                }
                Ok(())
            })
            .await?;
        Ok(result)
    }

    pub async fn list_scenes(&self) -> Result<Vec<Scene>> {
        Ok(self
            .connection
            .call(|db| {
                let mut statement =
                    db.prepare("SELECT id, title FROM scenes ORDER BY created_at DESC, id")?;
                statement
                    .query_map([], |row| {
                        Ok(Scene {
                            id: row.get(0)?,
                            title: row.get(1)?,
                        })
                    })?
                    .collect()
            })
            .await?)
    }

    pub async fn create_session_from_scene(
        &self,
        scene_id: &str,
        player_character: &str,
    ) -> Result<Session> {
        validate_player_character(player_character)?;
        let sequence_json = serde_json::to_string(&crate::sequence::SequenceState::default())?;
        let activity_json = serde_json::to_string(&crate::activities::ActivityState::default())?;
        let id = Uuid::now_v7().to_string();
        let values = (
            id.clone(),
            scene_id.to_owned(),
            player_character.trim().to_owned(),
        );
        let inserted = self
            .connection
            .call(move |db| {
                let tx = db.transaction()?;
                let scene = tx
                    .query_row(
                        "SELECT in_world_time, character_canon FROM scenes WHERE id = ?1",
                        [&values.1],
                        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                    )
                    .optional()?;
                let Some((current_time, canon)) = scene else {
                    return Ok(false);
                };
                tx.execute(
                    "INSERT INTO sessions(id, player_character, initial_time, scene_id)
                     VALUES (?1, ?2, ?3, ?4)",
                    rusqlite::params![values.0, values.2, current_time, values.1],
                )?;
                tx.execute(
                    "INSERT INTO session_last_turns(session_id, last_turn_id) VALUES (?1, NULL)",
                    [&values.0],
                )?;
                tx.execute(
                    "INSERT INTO character_canon(session_id, natural_language_text) VALUES (?1, ?2)",
                    rusqlite::params![values.0, canon],
                )?;
                tx.execute("INSERT INTO sequence_initial_states(session_id, state_json) VALUES (?1, ?2)",
                    rusqlite::params![values.0, sequence_json])?;
                tx.execute("INSERT INTO activity_initial_states(session_id, state_json) VALUES (?1, ?2)",
                    rusqlite::params![values.0, activity_json])?;
                tx.commit()?;
                Ok(true)
            })
            .await?;
        if !inserted {
            return Err(Error::SceneNotFound(scene_id.to_owned()));
        }
        self.get_session(&id).await
    }

    pub async fn get_session(&self, id: &str) -> Result<Session> {
        let id = id.to_owned();
        let id_for_query = id.clone();
        self.connection
            .call(move |db| {
                db.query_row(
                    "SELECT s.id, s.player_character, s.scene_id, s.parent_session_id,
                            s.parent_session_last_turn_id, h.last_turn_id, s.context_revision
                     FROM sessions s JOIN session_last_turns h ON h.session_id = s.id
                     WHERE s.id = ?1",
                    [id_for_query],
                    session_from_row,
                )
                .optional()
            })
            .await?
            .ok_or(Error::SessionNotFound(id))
    }

    pub async fn root_session_id(&self, session_id: &str) -> Result<String> {
        let session_id = session_id.to_owned();
        let missing = session_id.clone();
        self.connection
            .call(move |db| {
                db.query_row(
                    "WITH RECURSIVE ancestry(id, parent_session_id) AS (
                         SELECT id, parent_session_id FROM sessions WHERE id = ?1
                         UNION
                         SELECT s.id, s.parent_session_id
                         FROM sessions s JOIN ancestry a ON a.parent_session_id = s.id
                     )
                     SELECT id FROM ancestry WHERE parent_session_id IS NULL LIMIT 1",
                    [session_id],
                    |row| row.get(0),
                )
                .optional()
            })
            .await?
            .ok_or(Error::SessionNotFound(missing))
    }

    pub async fn list_sessions(&self) -> Result<Vec<Session>> {
        Ok(self
            .connection
            .call(|db| {
                let mut statement = db.prepare(
                    "SELECT s.id, s.player_character, s.scene_id, s.parent_session_id,
                            s.parent_session_last_turn_id, h.last_turn_id, s.context_revision
                     FROM sessions s JOIN session_last_turns h ON h.session_id = s.id
                     ORDER BY s.created_at DESC, s.id DESC",
                )?;
                statement.query_map([], session_from_row)?.collect()
            })
            .await?)
    }

    pub async fn load_context(&self, session_id: &str) -> Result<ContextDraft> {
        let session = self.get_session(session_id).await?;
        let transcript = self
            .transcript_from_last(session.last_turn_id.clone())
            .await?
            .into_iter()
            .map(|(turn, narrative)| TranscriptTurn {
                turn,
                narrative: narrative.narrative,
            })
            .collect::<Vec<_>>();
        let character_canon = self.character_canon(session_id).await?;
        let current_time = self.session_initial_time(session_id).await?;
        let current_time = transcript
            .last()
            .map_or(current_time, |entry| entry.turn.end_time.clone());
        let scene_context = match &session.scene_id {
            Some(id) => self.scene_context(id).await?,
            None => String::new(),
        };
        Ok(ContextDraft {
            session,
            current_time,
            scene_context,
            transcript,
            character_canon,
        })
    }

    pub async fn completed_by_request(
        &self,
        session_id: &str,
        request_id: &str,
    ) -> Result<Option<CompletedTurn>> {
        let values = (session_id.to_owned(), request_id.to_owned());
        let raw = self
            .connection
            .call(move |db| {
                db.query_row(
                    "SELECT t.id, t.request_id, n.natural_language_text, n.options_json, t.end_time
                     FROM turns t JOIN narrative_outputs n ON n.turn_id = t.id
                     WHERE t.session_id = ?1 AND t.request_id = ?2",
                    rusqlite::params![values.0, values.1],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, String>(4)?,
                        ))
                    },
                )
                .optional()
            })
            .await?;
        raw.map(completed_from_raw).transpose()
    }

    pub async fn start_attempt(&self, attempt: GenerationAttempt) -> Result<()> {
        self.connection
            .call(move |db| {
                db.execute(
                    "INSERT INTO generation_attempts
                     (id, session_id, request_id, parent_turn_id, status, error)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    rusqlite::params![
                        attempt.id,
                        attempt.session_id,
                        attempt.request_id,
                        attempt.parent_turn_id,
                        attempt.status,
                        attempt.error
                    ],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn record_stage(&self, stage: GenerationStage) -> Result<()> {
        let usage = serde_json::to_string(&stage.usage)?;
        self.connection
            .call(move |db| {
                db.execute(
                    "INSERT INTO generation_stages
                     (attempt_id, stage_index, stage, provider, model, output, usage_json,
                      duration_ms, request_attempts, retry_wait_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    rusqlite::params![
                        stage.attempt_id,
                        i64::from(stage.stage_index),
                        stage.stage,
                        stage.provider,
                        stage.model,
                        stage.output,
                        usage,
                        i64::try_from(stage.duration_ms).unwrap_or(i64::MAX),
                        i64::from(stage.request_attempts),
                        i64::try_from(stage.retry_wait_ms).unwrap_or(i64::MAX)
                    ],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn fail_attempt(&self, attempt_id: &str, error: &str) -> Result<()> {
        let values = (attempt_id.to_owned(), error.to_owned());
        self.connection
            .call(move |db| {
                let tx = db.transaction()?;
                tx.execute(
                    "UPDATE generation_attempts
                     SET status = 'failed', error = ?2, finished_at = unixepoch()
                     WHERE id = ?1",
                    rusqlite::params![values.0, values.1],
                )?;
                tx.execute(
                    "UPDATE corrector_threads
                     SET state = 'needs_invalidation', updated_at = unixepoch()
                     WHERE active = 1 AND pending_attempt_id = ?1",
                    [&values.0],
                )?;
                tx.commit()?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    async fn mark_attempt_duplicate(&self, attempt_id: &str, turn_id: &str) -> Result<()> {
        let values = (attempt_id.to_owned(), turn_id.to_owned());
        self.connection
            .call(move |db| {
                db.execute(
                    "UPDATE generation_attempts
                     SET status = 'duplicate', linked_turn_id = ?2, finished_at = unixepoch()
                     WHERE id = ?1",
                    rusqlite::params![values.0, values.1],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn attempts(&self, session_id: &str) -> Result<Vec<GenerationAttempt>> {
        let session_id = session_id.to_owned();
        Ok(self
            .connection
            .call(move |db| {
                let mut statement = db.prepare(
                    "SELECT id, session_id, request_id, parent_turn_id, status, error
                 FROM generation_attempts WHERE session_id = ?1 ORDER BY created_at, id",
                )?;
                statement
                    .query_map([session_id], |row| {
                        Ok(GenerationAttempt {
                            id: row.get(0)?,
                            session_id: row.get(1)?,
                            request_id: row.get(2)?,
                            parent_turn_id: row.get(3)?,
                            status: row.get(4)?,
                            error: row.get(5)?,
                        })
                    })?
                    .collect()
            })
            .await?)
    }

    pub async fn stages(&self, attempt_id: &str) -> Result<Vec<GenerationStage>> {
        let attempt_id = attempt_id.to_owned();
        let rows = self
            .connection
            .call(move |db| {
                let mut statement = db.prepare(
                    "SELECT attempt_id, stage_index, stage, provider, model, output, usage_json,
                            duration_ms, request_attempts, retry_wait_ms
                 FROM generation_stages WHERE attempt_id = ?1 ORDER BY stage_index",
                )?;
                statement
                    .query_map([attempt_id], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, i64>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, String>(4)?,
                            row.get::<_, String>(5)?,
                            row.get::<_, String>(6)?,
                            row.get::<_, i64>(7)?,
                            row.get::<_, i64>(8)?,
                            row.get::<_, i64>(9)?,
                        ))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .await?;
        rows.into_iter()
            .map(|row| {
                Ok(GenerationStage {
                    attempt_id: row.0,
                    stage_index: row.1 as u32,
                    stage: row.2,
                    provider: row.3,
                    model: row.4,
                    output: row.5,
                    usage: serde_json::from_str(&row.6)?,
                    duration_ms: row.7.max(0) as u64,
                    request_attempts: row.8.max(0) as u32,
                    retry_wait_ms: row.9.max(0) as u64,
                })
            })
            .collect()
    }

    pub async fn latest_compatible_writer_cache(
        &self,
        root_session_id: &str,
        last_turn_id: Option<&str>,
        model: &str,
        fingerprint: &str,
    ) -> Result<Option<WriterCache>> {
        let values = (
            root_session_id.to_owned(),
            last_turn_id.map(str::to_owned),
            model.to_owned(),
            fingerprint.to_owned(),
        );
        Ok(self
            .connection
            .call(move |db| {
                db.query_row(
                    "WITH RECURSIVE
                 family(id) AS (
                     SELECT ?1
                     UNION
                     SELECT s.id FROM sessions s JOIN family f ON s.parent_session_id = f.id
                 ),
                 turn_chain(id, parent_turn_id, depth) AS (
                     SELECT id, parent_turn_id, 0 FROM turns WHERE id = ?2
                     UNION ALL
                     SELECT t.id, t.parent_turn_id, c.depth + 1
                     FROM turns t JOIN turn_chain c ON c.parent_turn_id = t.id
                 )
                 SELECT wc.session_id, wc.model, wc.fingerprint, wc.anchor_turn_id,
                        wc.cache_name, wc.expires_at, wc.cached_tokens
                 FROM writer_caches wc
                 LEFT JOIN turn_chain tc ON tc.id = wc.anchor_turn_id
                 WHERE wc.session_id IN (SELECT id FROM family)
                   AND wc.model = ?3
                   AND wc.fingerprint = ?4
                   AND (wc.anchor_turn_id IS NULL OR tc.id IS NOT NULL)
                 ORDER BY CASE WHEN wc.anchor_turn_id IS NULL THEN 1 ELSE 0 END,
                          tc.depth ASC,
                          wc.id DESC
                 LIMIT 1",
                    rusqlite::params![values.0, values.1, values.2, values.3],
                    |row| {
                        Ok(WriterCache {
                            session_id: row.get(0)?,
                            model: row.get(1)?,
                            fingerprint: row.get(2)?,
                            anchor_turn_id: row.get(3)?,
                            cache_name: row.get(4)?,
                            expires_at: row.get(5)?,
                            cached_tokens: row.get::<_, i64>(6)? as u64,
                        })
                    },
                )
                .optional()
            })
            .await?)
    }

    pub async fn save_writer_cache(&self, cache: WriterCache) -> Result<()> {
        self.connection.call(move |db| {
            db.execute(
                "INSERT INTO writer_caches
                 (session_id, model, fingerprint, anchor_turn_id, cache_name, expires_at, cached_tokens)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                rusqlite::params![
                    cache.session_id, cache.model, cache.fingerprint, cache.anchor_turn_id,
                    cache.cache_name, cache.expires_at, cache.cached_tokens as i64
                ],
            )?;
            Ok(())
        }).await?;
        Ok(())
    }

    pub async fn update_writer_cache(&self, cache: WriterCache) -> Result<()> {
        self.connection
            .call(move |db| {
                db.execute(
                    "UPDATE writer_caches
                 SET expires_at = ?2, cached_tokens = ?3
                 WHERE cache_name = ?1",
                    rusqlite::params![
                        cache.cache_name,
                        cache.expires_at,
                        cache.cached_tokens as i64
                    ],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn writer_response(
        &self,
        turn_id: &str,
        model: &str,
    ) -> Result<Option<WriterContent>> {
        let values = (turn_id.to_owned(), model.to_owned());
        let raw = self
            .connection
            .call(move |db| {
                db.query_row(
                    "SELECT content_json FROM writer_responses
                     WHERE turn_id = ?1 AND model = ?2",
                    rusqlite::params![values.0, values.1],
                    |row| row.get::<_, String>(0),
                )
                .optional()
            })
            .await?;
        raw.map(|content| serde_json::from_str(&content).map_err(Into::into))
            .transpose()
    }

    #[allow(clippy::too_many_lines)]
    pub async fn commit_turn(&self, pending: PendingTurn) -> Result<CompletedTurn> {
        let activity_json = pending
            .activity_snapshot
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let sequence_json = pending
            .sequence_snapshot
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let expected_parent = pending.parent_turn_id.clone();
        let options_json = serde_json::to_string(&pending.result.options)?;
        let usage_json = serde_json::to_string(&pending.usage)?;
        let writer_response_json = serde_json::to_string(&pending.writer_response)?;
        let completed = CompletedTurn {
            turn_id: pending.turn_id.clone(),
            request_id: pending.request_id.clone(),
            narrative: pending.result.narrative.clone(),
            options: pending.result.options.clone(),
            end_time: pending.end_time.clone(),
        };
        let request_id = pending.request_id.clone();
        let session_id = pending.session_id.clone();
        let attempt_id = pending.attempt_id.clone();
        let result = self
            .connection
            .call(move |db| {
                let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                let (current_last, current_revision) = tx.query_row(
                    "SELECT h.last_turn_id, s.context_revision
                     FROM session_last_turns h JOIN sessions s ON s.id = h.session_id
                     WHERE h.session_id = ?1",
                    [&pending.session_id],
                    |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, i64>(1)?)),
                )?;
                if current_last != expected_parent
                    || u64::try_from(current_revision).unwrap_or(0) != pending.context_revision
                {
                    return Ok(false);
                }
                tx.execute(
                    "INSERT INTO turns
                     (id, session_id, parent_turn_id, request_id, turn_sequence, user_input, end_time, usage_json)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    rusqlite::params![
                        pending.turn_id,
                        pending.session_id,
                        pending.parent_turn_id,
                        pending.request_id,
                        pending.turn_sequence as i64,
                        pending.user_input,
                        pending.end_time,
                        usage_json
                    ],
                )?;
                tx.execute(
                    "INSERT INTO narrative_outputs(turn_id, natural_language_text, options_json)
                     VALUES (?1, ?2, ?3)",
                    rusqlite::params![pending.turn_id, pending.result.narrative, options_json],
                )?;
                tx.execute(
                    "INSERT INTO writer_responses(turn_id, model, content_json)
                     VALUES (?1, ?2, ?3)",
                    rusqlite::params![
                        pending.turn_id,
                        pending.writer_model,
                        writer_response_json
                    ],
                )?;
                tx.execute(
                    "UPDATE session_last_turns SET last_turn_id = ?2 WHERE session_id = ?1",
                    rusqlite::params![pending.session_id, pending.turn_id],
                )?;
                if let Some(state) = &sequence_json {
                    tx.execute("INSERT INTO sequence_snapshots(turn_id, state_json) VALUES (?1, ?2)",
                        rusqlite::params![pending.turn_id, state])?;
                }
                if let Some(state) = &activity_json {
                    tx.execute("INSERT INTO activity_snapshots(turn_id, state_json) VALUES (?1, ?2)",
                        rusqlite::params![pending.turn_id, state])?;
                }
                tx.execute(
                    "UPDATE generation_attempts
                     SET status = 'completed', linked_turn_id = ?2, finished_at = unixepoch()
                     WHERE id = ?1",
                    rusqlite::params![pending.attempt_id, pending.turn_id],
                )?;
                tx.execute(
                    "UPDATE corrector_threads
                     SET state = 'needs_commit_sync', pending_turn_id = ?2,
                         updated_at = unixepoch()
                     WHERE active = 1 AND pending_attempt_id = ?1",
                    rusqlite::params![pending.attempt_id, pending.turn_id],
                )?;
                tx.commit()?;
                Ok(true)
            })
            .await;
        match result {
            Ok(true) => Ok(completed),
            Ok(false) => {
                if let Some(existing) = self.completed_by_request(&session_id, &request_id).await? {
                    self.mark_attempt_duplicate(&attempt_id, &existing.turn_id)
                        .await?;
                    Ok(existing)
                } else {
                    Err(Error::ConcurrentTurnConflict)
                }
            }
            Err(error) if is_unique_request_error(&error) => {
                let existing = self
                    .completed_by_request(&session_id, &request_id)
                    .await?
                    .ok_or(error)?;
                self.mark_attempt_duplicate(&attempt_id, &existing.turn_id)
                    .await?;
                Ok(existing)
            }
            Err(error) => Err(error.into()),
        }
    }

    pub async fn sequence_state(
        &self,
        session: &Session,
    ) -> Result<crate::sequence::SequenceState> {
        let session_id = session.id.clone();
        let turn_id = session.last_turn_id.clone();
        let raw: Option<String> = self
            .connection
            .call(move |db| {
                if let Some(turn_id) = turn_id {
                    db.query_row(
                        "SELECT state_json FROM sequence_snapshots WHERE turn_id = ?1",
                        [turn_id],
                        |r| r.get(0),
                    )
                    .optional()
                } else {
                    db.query_row(
                        "SELECT state_json FROM sequence_initial_states WHERE session_id = ?1",
                        [session_id],
                        |r| r.get(0),
                    )
                    .optional()
                }
            })
            .await?;
        let value: serde_json::Value =
            serde_json::from_str(&raw.ok_or(Error::IncompatibleSequenceState)?)?;
        if value.get("version").and_then(serde_json::Value::as_u64) != Some(2) {
            return Err(Error::IncompatibleSequenceState);
        }
        let state: crate::sequence::SequenceState = serde_json::from_value(value)?;
        Ok(state)
    }

    pub async fn activity_state(
        &self,
        session: &Session,
    ) -> Result<crate::activities::ActivityState> {
        let session_id = session.id.clone();
        let turn_id = session.last_turn_id.clone();
        let raw: Option<String> = self
            .connection
            .call(move |db| {
                if let Some(id) = turn_id {
                    db.query_row(
                        "SELECT state_json FROM activity_snapshots WHERE turn_id=?1",
                        [id],
                        |r| r.get(0),
                    )
                    .optional()
                } else {
                    db.query_row(
                        "SELECT state_json FROM activity_initial_states WHERE session_id=?1",
                        [session_id],
                        |r| r.get(0),
                    )
                    .optional()
                }
            })
            .await?;
        let value: serde_json::Value =
            serde_json::from_str(&raw.ok_or(Error::IncompatibleActivityState)?)?;
        if value.get("version").and_then(serde_json::Value::as_u64) != Some(1) {
            return Err(Error::IncompatibleActivityState);
        }
        Ok(serde_json::from_value(value)?)
    }

    pub async fn activity_step(
        &self,
        run_key: &str,
        index: usize,
        request: &str,
        candidate: Option<&crate::activity_planner::PlannerOutput>,
    ) -> Result<Option<crate::activity_planner::PlannerOutput>> {
        let key = run_key.to_owned();
        let request_copy = request.to_owned();
        let output = candidate.map(serde_json::to_string).transpose()?;
        let row: Option<(String, String)> = self.connection.call(move |db| {
            if let Some(output) = output {
                db.execute("INSERT OR IGNORE INTO activity_planner_steps(run_key, step_index, request_json, output_json) VALUES (?1, ?2, ?3, ?4)",
                    rusqlite::params![key, index as i64, request_copy, output])?;
            }
            db.query_row("SELECT request_json, output_json FROM activity_planner_steps WHERE run_key=?1 AND step_index=?2",
                rusqlite::params![key, index as i64], |r| Ok((r.get(0)?, r.get(1)?))).optional()
        }).await?;
        row.map(|(saved_request, output)| {
            if saved_request != request {
                return Err(Error::InvalidModelOutput(
                    "activity replay request mismatch; refusing to redraw".into(),
                ));
            }
            Ok(serde_json::from_str(&output)?)
        })
        .transpose()
    }

    pub async fn fork_before_with_activities(
        &self,
        session_id: &str,
        target_turn_id: &str,
    ) -> Result<Session> {
        let mut boundary = self.get_session(session_id).await?;
        let history = self.history(session_id).await?;
        let target = history
            .iter()
            .find(|t| t.id == target_turn_id)
            .ok_or_else(|| Error::TurnNotFound(target_turn_id.into()))?;
        boundary.last_turn_id.clone_from(&target.parent_turn_id);
        self.activity_state(&boundary).await?;
        self.fork_before(session_id, target_turn_id).await
    }

    pub async fn fork_before_with_sequence(
        &self,
        session_id: &str,
        target_turn_id: &str,
    ) -> Result<Session> {
        let mut boundary = self.get_session(session_id).await?;
        let history = self.history(session_id).await?;
        let turn = history
            .iter()
            .find(|t| t.id == target_turn_id)
            .ok_or_else(|| Error::TurnNotFound(target_turn_id.to_owned()))?;
        boundary.last_turn_id = turn.parent_turn_id.clone();
        self.sequence_state(&boundary).await?;
        self.fork_before(session_id, target_turn_id).await
    }

    pub async fn fork_before(&self, session_id: &str, target_turn_id: &str) -> Result<Session> {
        let source = self.get_session(session_id).await?;
        let chain = self.history(session_id).await?;
        let target_index = chain
            .iter()
            .position(|turn| turn.id == target_turn_id)
            .ok_or_else(|| Error::TurnNotFound(target_turn_id.to_owned()))?;
        let boundary = target_index.checked_sub(1).map(|index| &chain[index]);
        let initial_time = match boundary {
            Some(turn) => turn.end_time.clone(),
            None => self.session_initial_time(session_id).await?,
        };
        let canon = self.character_canon(session_id).await?;
        let id = Uuid::now_v7().to_string();
        let values = (
            id.clone(),
            source.player_character,
            initial_time,
            source.scene_id,
            session_id.to_owned(),
            boundary.map(|turn| turn.id.clone()),
            canon,
        );
        self.connection
            .call(move |db| {
                let tx = db.transaction()?;
                tx.execute(
                    "INSERT INTO sessions
                     (id, player_character, initial_time, scene_id, parent_session_id, parent_session_last_turn_id)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    rusqlite::params![values.0, values.1, values.2, values.3, values.4, values.5],
                )?;
                tx.execute(
                    "INSERT INTO session_last_turns(session_id, last_turn_id) VALUES (?1, ?2)",
                    rusqlite::params![values.0, values.5],
                )?;
                tx.execute(
                    "INSERT INTO character_canon(session_id, natural_language_text) VALUES (?1, ?2)",
                    rusqlite::params![values.0, values.6],
                )?;
                // For an empty fork inherit the source's initial state, never its future.
                tx.execute("INSERT INTO sequence_initial_states(session_id, state_json)
                    SELECT ?1, state_json FROM sequence_initial_states WHERE session_id = ?2",
                    rusqlite::params![values.0, values.4])?;
                tx.execute("INSERT INTO activity_initial_states(session_id, state_json)
                    SELECT ?1, state_json FROM activity_initial_states WHERE session_id = ?2",
                    rusqlite::params![values.0, values.4])?;
                tx.commit()?;
                Ok(())
            })
            .await?;
        self.get_session(&id).await
    }

    pub async fn history(&self, session_id: &str) -> Result<Vec<ArchivedTurn>> {
        let session = self.get_session(session_id).await?;
        let Some(last_turn) = session.last_turn_id else {
            return Ok(Vec::new());
        };
        Ok(self
            .connection
            .call(move |db| {
                let mut statement = db.prepare(
                    "WITH RECURSIVE chain(id, session_id, parent_turn_id, request_id, turn_sequence, user_input, end_time) AS (
                        SELECT id, session_id, parent_turn_id, request_id, turn_sequence, user_input, end_time
                        FROM turns WHERE id = ?1
                        UNION ALL
                        SELECT t.id, t.session_id, t.parent_turn_id, t.request_id, t.turn_sequence, t.user_input, t.end_time
                        FROM turns t JOIN chain c ON c.parent_turn_id = t.id
                     )
                     SELECT id, session_id, parent_turn_id, request_id, turn_sequence, user_input, end_time
                     FROM chain ORDER BY turn_sequence",
                )?;
                statement
                    .query_map([last_turn], |row| {
                        Ok(ArchivedTurn {
                            id: row.get(0)?,
                            session_id: row.get(1)?,
                            parent_turn_id: row.get(2)?,
                            request_id: row.get(3)?,
                            turn_sequence: row.get::<_, i64>(4)? as u64,
                            user_input: row.get(5)?,
                            end_time: row.get(6)?,
                        })
                    })?
                    .collect()
            })
            .await?)
    }

    pub async fn narratives(&self, session_id: &str) -> Result<Vec<NarrativeOutput>> {
        let session = self.get_session(session_id).await?;
        Ok(self
            .transcript_from_last(session.last_turn_id)
            .await?
            .into_iter()
            .map(|(_, narrative)| narrative)
            .collect())
    }

    pub async fn transcript(&self, session_id: &str) -> Result<Vec<TranscriptTurn>> {
        let session = self.get_session(session_id).await?;
        Ok(self
            .transcript_from_last(session.last_turn_id)
            .await?
            .into_iter()
            .map(|(turn, narrative)| TranscriptTurn {
                turn,
                narrative: narrative.narrative,
            })
            .collect())
    }

    pub async fn search_history(
        &self,
        session_id: &str,
        query: &str,
    ) -> Result<Vec<TranscriptTurn>> {
        if query.is_empty() {
            return Ok(Vec::new());
        }
        Ok(self
            .transcript(session_id)
            .await?
            .into_iter()
            .filter(|entry| {
                entry.turn.user_input.contains(query) || entry.narrative.contains(query)
            })
            .take(20)
            .collect())
    }

    pub async fn set_character_canon(&self, session_id: &str, canon: &str) -> Result<()> {
        self.get_session(session_id).await?;
        let values = (session_id.to_owned(), canon.to_owned());
        self.connection
            .call(move |db| {
                let tx = db.transaction()?;
                let current: String = tx.query_row(
                    "SELECT natural_language_text FROM character_canon WHERE session_id = ?1",
                    [&values.0],
                    |row| row.get(0),
                )?;
                tx.execute(
                    "INSERT INTO character_canon(session_id, natural_language_text, updated_at)
                     VALUES (?1, ?2, unixepoch())
                     ON CONFLICT(session_id) DO UPDATE SET
                       natural_language_text = excluded.natural_language_text,
                       updated_at = excluded.updated_at",
                    rusqlite::params![values.0, values.1],
                )?;
                if current != values.1 {
                    tx.execute(
                        "UPDATE sessions SET context_revision = context_revision + 1 WHERE id = ?1",
                        [&values.0],
                    )?;
                }
                tx.commit()?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn set_player_character(
        &self,
        session_id: &str,
        player_character: &str,
    ) -> Result<()> {
        self.get_session(session_id).await?;
        validate_player_character(player_character)?;
        let values = (session_id.to_owned(), player_character.trim().to_owned());
        self.connection
            .call(move |db| {
                db.execute(
                    "UPDATE sessions
                     SET context_revision = context_revision + (player_character <> ?2),
                         player_character = ?2
                     WHERE id = ?1",
                    rusqlite::params![values.0, values.1],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn last_options(&self, session_id: &str) -> Result<Vec<SuggestedOption>> {
        let session_id = session_id.to_owned();
        let options_json = self
            .connection
            .call(move |db| {
                db.query_row(
                    "SELECT n.options_json
                     FROM session_last_turns h
                     JOIN narrative_outputs n ON n.turn_id = h.last_turn_id
                     WHERE h.session_id = ?1",
                    [&session_id],
                    |row| row.get::<_, String>(0),
                )
                .optional()
            })
            .await?;
        options_json.map_or_else(|| Ok(Vec::new()), |json| Ok(serde_json::from_str(&json)?))
    }

    async fn transcript_from_last(
        &self,
        last_turn_id: Option<String>,
    ) -> Result<Vec<(ArchivedTurn, NarrativeOutput)>> {
        let Some(last_turn_id) = last_turn_id else {
            return Ok(Vec::new());
        };
        let rows = self
            .connection
            .call(move |db| {
                let mut statement = db.prepare(
                    "WITH RECURSIVE chain(
                         id, session_id, parent_turn_id, request_id, turn_sequence,
                         user_input, end_time
                     ) AS (
                         SELECT id, session_id, parent_turn_id, request_id, turn_sequence,
                                user_input, end_time
                         FROM turns WHERE id = ?1
                         UNION ALL
                         SELECT t.id, t.session_id, t.parent_turn_id, t.request_id,
                                t.turn_sequence, t.user_input, t.end_time
                         FROM turns t JOIN chain c ON c.parent_turn_id = t.id
                     )
                     SELECT c.id, c.session_id, c.parent_turn_id, c.request_id,
                            c.turn_sequence, c.user_input, c.end_time,
                            n.natural_language_text, n.options_json
                     FROM chain c
                     JOIN narrative_outputs n ON n.turn_id = c.id
                     ORDER BY c.turn_sequence",
                )?;
                statement
                    .query_map([last_turn_id], |row| {
                        let options_json = row.get::<_, String>(8)?;
                        Ok((
                            ArchivedTurn {
                                id: row.get(0)?,
                                session_id: row.get(1)?,
                                parent_turn_id: row.get(2)?,
                                request_id: row.get(3)?,
                                turn_sequence: row.get::<_, i64>(4)? as u64,
                                user_input: row.get(5)?,
                                end_time: row.get(6)?,
                            },
                            NarrativeOutput {
                                turn_id: row.get(0)?,
                                narrative: row.get(7)?,
                                options: deserialize_options(&options_json)?,
                            },
                        ))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .await?;
        Ok(rows)
    }

    async fn character_canon(&self, session_id: &str) -> Result<String> {
        let session_id = session_id.to_owned();
        Ok(self
            .connection
            .call(move |db| {
                db.query_row(
                    "SELECT natural_language_text FROM character_canon WHERE session_id = ?1",
                    [session_id],
                    |row| row.get(0),
                )
            })
            .await?)
    }

    async fn scene_context(&self, scene_id: &str) -> Result<String> {
        let scene_id = scene_id.to_owned();
        Ok(self
            .connection
            .call(move |db| {
                db.query_row(
                    "SELECT context FROM scenes WHERE id = ?1",
                    [scene_id],
                    |row| row.get(0),
                )
            })
            .await?)
    }

    async fn session_initial_time(&self, session_id: &str) -> Result<String> {
        let session_id = session_id.to_owned();
        Ok(self
            .connection
            .call(move |db| {
                db.query_row(
                    "SELECT initial_time FROM sessions WHERE id = ?1",
                    [session_id],
                    |row| row.get(0),
                )
            })
            .await?)
    }

    pub async fn active_corrector_thread(
        &self,
        session_id: &str,
        lane: &str,
    ) -> Result<Option<CorrectorThread>> {
        self.active_corrector_thread_for_backend(session_id, lane, "codex-app-server")
            .await
    }

    pub async fn active_corrector_thread_for_backend(
        &self,
        session_id: &str,
        lane: &str,
        backend: &str,
    ) -> Result<Option<CorrectorThread>> {
        let values = (session_id.to_owned(), lane.to_owned(), backend.to_owned());
        Ok(self
            .connection
            .call(move |db| {
                db.query_row(
                    "SELECT id, session_id, lane, thread_id, fingerprint, full_context,
                        last_synced_turn_id, state, pending_attempt_id, pending_turn_id,
                        cold_seed_tokens, last_input_tokens, last_cached_input_tokens,
                        last_cache_write_input_tokens, ewma_new_tokens, usage_calls, seed_input_chars, ewma_growth_tokens
                 FROM corrector_threads
                 WHERE session_id = ?1 AND lane = ?2 AND backend = ?3 AND active = 1",
                    rusqlite::params![values.0, values.1, values.2],
                    corrector_thread_from_row,
                )
                .optional()
            })
            .await?)
    }

    pub async fn corrector_threads_for_attempt(
        &self,
        attempt_id: &str,
    ) -> Result<Vec<CorrectorThread>> {
        self.corrector_threads_for_attempt_and_backend(attempt_id, "codex-app-server")
            .await
    }

    pub async fn corrector_threads_for_attempt_and_backend(
        &self,
        attempt_id: &str,
        backend: &str,
    ) -> Result<Vec<CorrectorThread>> {
        let attempt_id = attempt_id.to_owned();
        let backend = backend.to_owned();
        Ok(self
            .connection
            .call(move |db| {
                let mut statement = db.prepare(
                    "SELECT id, session_id, lane, thread_id, fingerprint, full_context,
                        last_synced_turn_id, state, pending_attempt_id, pending_turn_id,
                        cold_seed_tokens, last_input_tokens, last_cached_input_tokens,
                        last_cache_write_input_tokens, ewma_new_tokens, usage_calls, seed_input_chars, ewma_growth_tokens
                 FROM corrector_threads WHERE active = 1 AND pending_attempt_id = ?1 AND backend = ?2",
                )?;
                statement
                    .query_map(rusqlite::params![attempt_id, backend], corrector_thread_from_row)?
                    .collect()
            })
            .await?)
    }

    pub async fn replace_corrector_thread(
        &self,
        session_id: &str,
        lane: &str,
        thread_id: &str,
        fingerprint: &str,
        full_context: bool,
    ) -> Result<CorrectorThread> {
        self.replace_corrector_thread_for_backend(
            session_id,
            lane,
            thread_id,
            fingerprint,
            full_context,
            "codex-app-server",
        )
        .await
    }

    pub async fn replace_corrector_thread_for_backend(
        &self,
        session_id: &str,
        lane: &str,
        thread_id: &str,
        fingerprint: &str,
        full_context: bool,
        backend: &str,
    ) -> Result<CorrectorThread> {
        let values = (
            session_id.to_owned(),
            lane.to_owned(),
            thread_id.to_owned(),
            fingerprint.to_owned(),
            full_context,
            backend.to_owned(),
        );
        self.connection
            .call(move |db| {
                let tx = db.transaction()?;
                tx.execute(
                "UPDATE corrector_threads SET active = 0, state = 'stale', updated_at = unixepoch()
                 WHERE session_id = ?1 AND lane = ?2 AND backend = ?3 AND active = 1",
                rusqlite::params![values.0, values.1, values.5],
            )?;
                tx.execute(
                    "INSERT INTO corrector_threads
                 (session_id, lane, thread_id, fingerprint, full_context, backend)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    rusqlite::params![values.0, values.1, values.2, values.3, values.4, values.5],
                )?;
                tx.commit()?;
                Ok(())
            })
            .await?;
        self.active_corrector_thread_for_backend(session_id, lane, backend)
            .await?
            .ok_or_else(|| Error::InvalidModelOutput("failed to persist Codex thread".into()))
    }

    pub async fn invalidate_corrector_thread(&self, id: i64) -> Result<()> {
        self.connection.call(move |db| {
            db.execute("UPDATE corrector_threads SET active = 0, state = 'stale', updated_at = unixepoch() WHERE id = ?1", [id])?;
            Ok(())
        }).await?;
        Ok(())
    }

    pub async fn begin_corrector_call(&self, id: i64, attempt_id: &str) -> Result<()> {
        let attempt_id = attempt_id.to_owned();
        self.connection
            .call(move |db| {
                db.execute(
                    "UPDATE corrector_threads SET state = 'in_flight', pending_attempt_id = ?2,
                pending_turn_id = NULL, updated_at = unixepoch() WHERE id = ?1",
                    rusqlite::params![id, attempt_id],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn mark_corrector_pending(&self, id: i64, attempt_id: &str) -> Result<()> {
        let attempt_id = attempt_id.to_owned();
        self.connection
            .call(move |db| {
                db.execute(
                    "UPDATE corrector_threads SET state = 'pending', pending_attempt_id = ?2,
                        pending_turn_id = NULL, updated_at = unixepoch() WHERE id = ?1",
                    rusqlite::params![id, attempt_id],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn finish_corrector_sync(&self, id: i64, turn_id: Option<&str>) -> Result<()> {
        let turn_id = turn_id.map(str::to_owned);
        self.connection
            .call(move |db| {
                db.execute(
                    "UPDATE corrector_threads SET state = 'clean', pending_attempt_id = NULL,
                        pending_turn_id = NULL,
                        last_synced_turn_id = COALESCE(?2, last_synced_turn_id),
                        updated_at = unixepoch() WHERE id = ?1",
                    rusqlite::params![id, turn_id],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    /// Advance synchronization and retain the current attempt atomically.
    pub async fn finish_corrector_call(
        &self,
        id: i64,
        attempt_id: &str,
        turn_id: Option<&str>,
    ) -> Result<()> {
        let attempt_id = attempt_id.to_owned();
        let turn_id = turn_id.map(str::to_owned);
        self.connection
            .call(move |db| {
                db.execute(
                    "UPDATE corrector_threads SET state = 'pending', pending_attempt_id = ?2,
                pending_turn_id = NULL, last_synced_turn_id = COALESCE(?3, last_synced_turn_id),
                updated_at = unixepoch() WHERE id = ?1",
                    rusqlite::params![id, attempt_id, turn_id],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn update_corrector_usage(
        &self,
        id: i64,
        usage: &crate::runtime_types::Usage,
        cold_seed: bool,
        clean_input_chars: u64,
    ) -> Result<()> {
        let input = usage.input_tokens;
        let cached = usage.cached_input_tokens;
        let cache_write = usage.cache_write_input_tokens;
        let fresh = input.saturating_sub(cached);
        self.connection
            .call(move |db| {
                db.execute(
                    "UPDATE corrector_threads SET
                   cold_seed_tokens = CASE WHEN ?5 THEN ?2 ELSE cold_seed_tokens END,
                   seed_input_chars = CASE WHEN ?5 THEN ?7 ELSE seed_input_chars END,
                   usage_calls = CASE WHEN ?5 THEN 1 ELSE usage_calls + 1 END,
                   ewma_growth_tokens = CASE WHEN ?5 THEN 0
                     WHEN ?2 <= last_input_tokens THEN ewma_growth_tokens
                     WHEN ewma_growth_tokens = 0 THEN ?2 - last_input_tokens
                     ELSE (ewma_growth_tokens * 3 + MIN(?2 - last_input_tokens, ewma_growth_tokens * 3)) / 4 END,
                   last_input_tokens = ?2, last_cached_input_tokens = ?3,
                   last_cache_write_input_tokens = ?6,
                   ewma_new_tokens = CASE WHEN ?5 THEN 0
                     WHEN ewma_new_tokens = 0 THEN ?4
                     ELSE (ewma_new_tokens * 3 + ?4) / 4 END,
                   updated_at = unixepoch() WHERE id = ?1",
                    rusqlite::params![id, input, cached, fresh, cold_seed, cache_write, clean_input_chars],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn canonical_turn_marker(&self, turn_id: &str) -> Result<String> {
        let turn_id = turn_id.to_owned();
        Ok(self
            .connection
            .call(move |db| canonical_turn_marker_from_db(db, &turn_id))
            .await?)
    }

    pub async fn canonical_markers_after(
        &self,
        session_id: &str,
        after_turn_id: Option<&str>,
    ) -> Result<Vec<(String, String)>> {
        let transcript = self.transcript(session_id).await?;
        let start = after_turn_id.map_or(0, |turn_id| {
            transcript
                .iter()
                .position(|entry| entry.turn.id == turn_id)
                .map_or(0, |index| index + 1)
        });
        let mut markers = Vec::with_capacity(transcript.len().saturating_sub(start));
        for entry in &transcript[start..] {
            markers.push((
                entry.turn.id.clone(),
                self.canonical_turn_marker(&entry.turn.id).await?,
            ));
        }
        Ok(markers)
    }
}

fn canonical_turn_marker_from_db(
    db: &rusqlite::Connection,
    turn_id: &str,
) -> rusqlite::Result<String> {
    let (id, user_input, narrative, end_time) = db.query_row(
        "SELECT t.id, t.user_input, n.natural_language_text, t.end_time
         FROM turns t JOIN narrative_outputs n ON n.turn_id = t.id WHERE t.id = ?1",
        [turn_id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        },
    )?;
    Ok(format!(
        "[NEKOS_CANONICAL_TURN id={id}] Repeated markers with this id denote the same canonical turn and must not be counted twice. Earlier candidates and audit reviews for this turn are revision-process records only. FINAL replaces those candidates; issues resolved in FINAL must not be treated as defects in later turns. Only FINAL is canonical.\nUSER:\n{user_input}\nFINAL:\n{narrative}\nEND_TIME:{end_time}"
    ))
}

fn corrector_thread_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<CorrectorThread> {
    Ok(CorrectorThread {
        id: row.get(0)?,
        session_id: row.get(1)?,
        lane: row.get(2)?,
        thread_id: row.get(3)?,
        fingerprint: row.get(4)?,
        full_context: row.get(5)?,
        last_synced_turn_id: row.get(6)?,
        state: row.get(7)?,
        pending_attempt_id: row.get(8)?,
        pending_turn_id: row.get(9)?,
        cold_seed_tokens: row.get::<_, i64>(10)? as u64,
        last_input_tokens: row.get::<_, i64>(11)? as u64,
        last_cached_input_tokens: row.get::<_, i64>(12)? as u64,
        last_cache_write_input_tokens: row.get::<_, i64>(13)? as u64,
        ewma_new_tokens: row.get::<_, i64>(14)? as u64,
        usage_calls: row.get::<_, i64>(15)? as u64,
        seed_input_chars: row.get::<_, i64>(16)? as u64,
        ewma_growth_tokens: row.get::<_, i64>(17)? as u64,
    })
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

fn migrate_request_id_scope(db: &rusqlite::Connection) -> rusqlite::Result<()> {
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

    db.execute_batch(
        "PRAGMA foreign_keys = OFF;
         BEGIN IMMEDIATE;
         CREATE TABLE turns_new (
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
         COMMIT;
         PRAGMA foreign_keys = ON;",
    )?;
    Ok(())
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

fn normalize_escaped_narrative_newlines(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE narrative_outputs
         SET natural_language_text = replace(
             replace(natural_language_text, '\\r\\n', char(10)),
             '\\n', char(10)
         )
         WHERE instr(natural_language_text, '\\n') > 0",
        [],
    )?;
    Ok(())
}

fn table_exists(db: &rusqlite::Connection, table: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table],
        |row| row.get(0),
    )
}

fn table_has_column(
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

fn validate_player_character(player_character: &str) -> Result<()> {
    if player_character.trim().is_empty() {
        Err(Error::InvalidPlayerCharacter)
    } else {
        Ok(())
    }
}

fn session_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Session> {
    Ok(Session {
        id: row.get(0)?,
        player_character: row.get(1)?,
        scene_id: row.get(2)?,
        parent_session_id: row.get(3)?,
        parent_session_last_turn_id: row.get(4)?,
        last_turn_id: row.get(5)?,
        context_revision: row.get::<_, i64>(6)? as u64,
    })
}

fn completed_from_raw(raw: (String, String, String, String, String)) -> Result<CompletedTurn> {
    Ok(CompletedTurn {
        turn_id: raw.0,
        request_id: raw.1,
        narrative: raw.2,
        options: serde_json::from_str(&raw.3)?,
        end_time: raw.4,
    })
}

fn deserialize_options(json: &str) -> rusqlite::Result<Vec<SuggestedOption>> {
    serde_json::from_str(json).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            json.len(),
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

fn is_unique_request_error(error: &tokio_rusqlite::Error) -> bool {
    matches!(error, tokio_rusqlite::Error::Error(rusqlite::Error::SqliteFailure(code, _))
        if code.code == rusqlite::ErrorCode::ConstraintViolation)
}
