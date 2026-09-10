use std::{collections::BTreeMap, path::Path};

use tokio_rusqlite::{Connection, rusqlite, rusqlite::OptionalExtension};
use uuid::Uuid;

use crate::{
    Error, Result,
    runtime_types::{
        ArchivedTurn, CompletedTurn, ContextDraft, GenerationAttempt, GenerationStage,
        NarrativeOutput, PendingTurn, Scene, Session, SuggestedOption, TranscriptTurn, WriterCache,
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
                     CREATE TABLE IF NOT EXISTS turns (
                         id TEXT PRIMARY KEY,
                         session_id TEXT NOT NULL REFERENCES sessions(id),
                         parent_turn_id TEXT REFERENCES turns(id),
                         request_id TEXT NOT NULL UNIQUE,
                         turn_sequence INTEGER NOT NULL CHECK (turn_sequence > 0),
                         user_input TEXT NOT NULL,
                         end_time TEXT NOT NULL,
                         usage_json TEXT NOT NULL,
                         created_at INTEGER NOT NULL DEFAULT (unixepoch()),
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
                     CREATE TABLE IF NOT EXISTS config (
                         key TEXT PRIMARY KEY,
                         value TEXT NOT NULL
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
                         created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                         last_used_at INTEGER NOT NULL DEFAULT (unixepoch())
                     );
                     CREATE INDEX IF NOT EXISTS idx_turns_parent ON turns(parent_turn_id);",
                )?;
                migrate_legacy_columns(db)?;
                migrate_generation_stage_metrics(db)?;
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
                            s.parent_session_last_turn_id, h.last_turn_id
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

    pub async fn list_sessions(&self) -> Result<Vec<Session>> {
        Ok(self
            .connection
            .call(|db| {
                let mut statement = db.prepare(
                    "SELECT s.id, s.player_character, s.scene_id, s.parent_session_id,
                            s.parent_session_last_turn_id, h.last_turn_id
                     FROM sessions s JOIN session_last_turns h ON h.session_id = s.id
                     ORDER BY s.created_at DESC, s.id DESC",
                )?;
                statement.query_map([], session_from_row)?.collect()
            })
            .await?)
    }

    pub async fn load_context(&self, session_id: &str) -> Result<ContextDraft> {
        let session = self.get_session(session_id).await?;
        let transcript = self.transcript(session_id).await?;
        let character_canon = self.character_canon(session_id).await?;
        let scene_context = match &session.scene_id {
            Some(scene_id) => self.scene_context(scene_id).await?,
            None => String::new(),
        };
        let current_time = match transcript.last() {
            Some(entry) => entry.turn.end_time.clone(),
            None => self.session_initial_time(session_id).await?,
        };
        Ok(ContextDraft {
            session,
            current_time,
            scene_context,
            transcript,
            character_canon,
        })
    }

    pub async fn completed_by_request(&self, request_id: &str) -> Result<Option<CompletedTurn>> {
        let request_id = request_id.to_owned();
        let raw = self
            .connection
            .call(move |db| {
                db.query_row(
                    "SELECT t.id, t.request_id, n.natural_language_text, n.options_json, t.end_time
                     FROM turns t JOIN narrative_outputs n ON n.turn_id = t.id
                     WHERE t.request_id = ?1",
                    [&request_id],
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
                db.execute(
                    "UPDATE generation_attempts
                     SET status = 'failed', error = ?2, finished_at = unixepoch()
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

    pub async fn latest_writer_cache(
        &self,
        session_id: &str,
        model: &str,
        fingerprint: &str,
    ) -> Result<Option<WriterCache>> {
        let values = (
            session_id.to_owned(),
            model.to_owned(),
            fingerprint.to_owned(),
        );
        Ok(self.connection.call(move |db| {
            db.query_row(
                "SELECT session_id, model, fingerprint, anchor_turn_id, cache_name, expires_at, cached_tokens
                 FROM writer_caches
                 WHERE session_id = ?1 AND model = ?2 AND fingerprint = ?3
                 ORDER BY id DESC LIMIT 1",
                rusqlite::params![values.0, values.1, values.2],
                |row| Ok(WriterCache {
                    session_id: row.get(0)?, model: row.get(1)?, fingerprint: row.get(2)?,
                    anchor_turn_id: row.get(3)?, cache_name: row.get(4)?,
                    expires_at: row.get(5)?, cached_tokens: row.get::<_, i64>(6)? as u64,
                }),
            ).optional()
        }).await?)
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
                 SET expires_at = ?2, cached_tokens = ?3, last_used_at = unixepoch()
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

    pub async fn commit_turn(&self, pending: PendingTurn) -> Result<CompletedTurn> {
        let expected_parent = pending.parent_turn_id.clone();
        let options_json = serde_json::to_string(&pending.result.options)?;
        let usage_json = serde_json::to_string(&pending.usage)?;
        let completed = CompletedTurn {
            turn_id: pending.turn_id.clone(),
            request_id: pending.request_id.clone(),
            narrative: pending.result.narrative.clone(),
            options: pending.result.options.clone(),
            end_time: pending.end_time.clone(),
        };
        let request_id = pending.request_id.clone();
        let result = self
            .connection
            .call(move |db| {
                let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                let current_last = tx.query_row(
                    "SELECT last_turn_id FROM session_last_turns WHERE session_id = ?1",
                    [&pending.session_id],
                    |row| row.get::<_, Option<String>>(0),
                )?;
                if current_last != expected_parent {
                    return Err(rusqlite::Error::InvalidQuery);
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
                    "UPDATE session_last_turns SET last_turn_id = ?2 WHERE session_id = ?1",
                    rusqlite::params![pending.session_id, pending.turn_id],
                )?;
                tx.execute(
                    "UPDATE generation_attempts
                     SET status = 'completed', linked_turn_id = ?2, finished_at = unixepoch()
                     WHERE id = ?1",
                    rusqlite::params![pending.attempt_id, pending.turn_id],
                )?;
                tx.commit()?;
                Ok(())
            })
            .await;
        match result {
            Ok(()) => Ok(completed),
            Err(error) if is_unique_request_error(&error) => self
                .completed_by_request(&request_id)
                .await?
                .ok_or(error.into()),
            Err(error) => Err(error.into()),
        }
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
        let history = self.history(session_id).await?;
        let ids = history.into_iter().map(|turn| turn.id).collect::<Vec<_>>();
        Ok(self
            .connection
            .call(move |db| {
                let mut output = Vec::with_capacity(ids.len());
                for id in ids {
                    output.push(db.query_row(
                        "SELECT natural_language_text, options_json FROM narrative_outputs WHERE turn_id = ?1",
                        [&id],
                        |row| {
                            let options_json = row.get::<_, String>(1)?;
                            let options = serde_json::from_str(&options_json).map_err(|error| {
                                rusqlite::Error::FromSqlConversionFailure(
                                    options_json.len(),
                                    rusqlite::types::Type::Text,
                                    Box::new(error),
                                )
                            })?;
                            Ok(NarrativeOutput {
                                turn_id: id.clone(),
                                narrative: row.get(0)?,
                                options,
                            })
                        },
                    )?);
                }
                Ok(output)
            })
            .await?)
    }

    pub async fn transcript(&self, session_id: &str) -> Result<Vec<TranscriptTurn>> {
        let turns = self.history(session_id).await?;
        let narratives = self.narratives(session_id).await?;
        Ok(turns
            .into_iter()
            .zip(narratives)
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
                db.execute(
                    "INSERT INTO character_canon(session_id, natural_language_text, updated_at)
                     VALUES (?1, ?2, unixepoch())
                     ON CONFLICT(session_id) DO UPDATE SET
                       natural_language_text = excluded.natural_language_text,
                       updated_at = excluded.updated_at",
                    rusqlite::params![values.0, values.1],
                )?;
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
                    "UPDATE sessions SET player_character = ?2 WHERE id = ?1",
                    rusqlite::params![values.0, values.1],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn last_options(&self, session_id: &str) -> Result<Vec<SuggestedOption>> {
        Ok(self
            .narratives(session_id)
            .await?
            .pop()
            .map_or_else(Vec::new, |output| output.options))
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

fn is_unique_request_error(error: &tokio_rusqlite::Error) -> bool {
    matches!(error, tokio_rusqlite::Error::Error(rusqlite::Error::SqliteFailure(code, _))
        if code.code == rusqlite::ErrorCode::ConstraintViolation)
}
