use std::{collections::BTreeMap, path::Path};

use tokio_rusqlite::{Connection, rusqlite, rusqlite::OptionalExtension};
use uuid::Uuid;

use crate::{
    Error, Result,
    runtime_types::{
        ArchivedTurn, CompletedTurn, ContextDraft, CorrectorThread, DirectorDecision, DirectorFact,
        DirectorKind, DirectorResult, DirectorVisibility, GenerationAttempt, GenerationStage,
        NarrativeOutput, PendingTurn, Scene, Session, SuggestedOption, TranscriptTurn, WriterCache,
        WriterContent,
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
                     CREATE TABLE IF NOT EXISTS director_decisions (
                         id TEXT PRIMARY KEY,
                         session_id TEXT NOT NULL REFERENCES sessions(id),
                         request_id TEXT NOT NULL,
                         attempt_id TEXT NOT NULL REFERENCES generation_attempts(id),
                         linked_turn_id TEXT REFERENCES turns(id),
                         result_json TEXT NOT NULL,
                         raw_roll INTEGER,
                         selected_option_id TEXT,
                         selected_fact TEXT,
                         kind TEXT NOT NULL,
                         visibility TEXT NOT NULL,
                         reveal_condition TEXT NOT NULL,
                         created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                         UNIQUE(session_id, request_id)
                     );
                     CREATE INDEX IF NOT EXISTS idx_turns_parent ON turns(parent_turn_id);",
                )?;
                migrate_legacy_columns(db)?;
                migrate_request_id_scope(db)?;
                db.execute_batch("CREATE TABLE IF NOT EXISTS turn_facet_observations (
                    turn_id TEXT PRIMARY KEY REFERENCES turns(id),
                    performed_json TEXT NOT NULL
                );")?;
                if !table_has_column(db, "turn_facet_observations", "misses_after_json")? {
                    db.execute("ALTER TABLE turn_facet_observations ADD COLUMN misses_after_json TEXT", [])?;
                }
                migrate_generation_stage_metrics(db)?;
                for column in ["usage_calls", "seed_input_chars", "ewma_growth_tokens"] {
                    if !table_has_column(db, "corrector_threads", column)? {
                        db.execute(&format!("ALTER TABLE corrector_threads ADD COLUMN {column} INTEGER NOT NULL DEFAULT 0"), [])?;
                    }
                }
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
        let director_facts = self
            .director_facts_from_last(session.last_turn_id.clone())
            .await?;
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
            director_facts,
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

    pub async fn save_or_get_director_decision(
        &self,
        decision: DirectorDecision,
    ) -> Result<DirectorDecision> {
        let result_json = serde_json::to_string(&decision.result)?;
        let kind = director_kind_name(&decision.result.kind).to_owned();
        let visibility = director_visibility_name(&decision.result.visibility).to_owned();
        let values = (
            decision.id,
            decision.session_id.clone(),
            decision.request_id.clone(),
            decision.attempt_id,
            result_json,
            decision.raw_roll.map(i64::from),
            decision.selected_option_id,
            decision.selected_fact,
            kind,
            visibility,
            decision.result.reveal_condition,
        );
        let stored = self
            .connection
            .call(move |db| {
                db.execute(
                    "INSERT OR IGNORE INTO director_decisions
                     (id, session_id, request_id, attempt_id, result_json, raw_roll,
                      selected_option_id, selected_fact, kind, visibility, reveal_condition)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                    rusqlite::params![
                        values.0, values.1, values.2, values.3, values.4, values.5, values.6,
                        values.7, values.8, values.9, values.10
                    ],
                )?;
                director_decision_query(db, &values.1, &values.2)
            })
            .await?;
        Ok(stored)
    }

    pub async fn save_or_get_director_decisions(
        &self,
        decisions: Vec<DirectorDecision>,
    ) -> Result<Vec<DirectorDecision>> {
        let mut values = Vec::with_capacity(decisions.len());
        for decision in decisions {
            let result_json = serde_json::to_string(&decision.result)?;
            values.push((
                decision.id,
                decision.session_id,
                decision.request_id,
                decision.attempt_id,
                result_json,
                decision.raw_roll.map(i64::from),
                decision.selected_option_id,
                decision.selected_fact,
                director_kind_name(&decision.result.kind).to_owned(),
                director_visibility_name(&decision.result.visibility).to_owned(),
                decision.result.reveal_condition,
            ));
        }
        self.connection
            .call(move |db| {
                let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                for value in &values {
                    tx.execute(
                        "INSERT OR IGNORE INTO director_decisions
                         (id, session_id, request_id, attempt_id, result_json, raw_roll,
                          selected_option_id, selected_fact, kind, visibility, reveal_condition)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                        rusqlite::params![
                            value.0, value.1, value.2, value.3, value.4, value.5, value.6, value.7,
                            value.8, value.9, value.10
                        ],
                    )?;
                }
                let stored = values
                    .iter()
                    .map(|value| director_decision_query(&tx, &value.1, &value.2))
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                tx.commit()?;
                Ok(stored)
            })
            .await
            .map_err(Into::into)
    }

    pub async fn director_decision(
        &self,
        session_id: &str,
        request_id: &str,
    ) -> Result<Option<DirectorDecision>> {
        let values = (session_id.to_owned(), request_id.to_owned());
        Ok(self
            .connection
            .call(move |db| director_decision_query(db, &values.0, &values.1).optional())
            .await?)
    }

    pub async fn latest_director_decision(
        &self,
        session_id: &str,
    ) -> Result<Option<DirectorDecision>> {
        let session_id = session_id.to_owned();
        let raw = self
            .connection
            .call(move |db| {
                db.query_row(
                    "SELECT id, session_id, request_id, attempt_id, linked_turn_id, result_json,
                            raw_roll, selected_option_id, selected_fact
                     FROM director_decisions WHERE session_id = ?1
                     ORDER BY created_at DESC, id DESC LIMIT 1",
                    [session_id],
                    director_decision_from_row,
                )
                .optional()
            })
            .await?;
        Ok(raw)
    }

    pub async fn latest_director_decisions(
        &self,
        session_id: &str,
    ) -> Result<Vec<DirectorDecision>> {
        let session_id = session_id.to_owned();
        Ok(self
            .connection
            .call(move |db| {
                let latest_turn = db
                    .query_row(
                        "SELECT last_turn_id FROM session_last_turns WHERE session_id = ?1",
                        [&session_id],
                        |row| row.get::<_, Option<String>>(0),
                    )
                    .optional()?
                    .flatten();
                let Some(turn_id) = latest_turn else {
                    return Ok(Vec::new());
                };
                let mut statement = db.prepare(
                    "SELECT id, session_id, request_id, attempt_id, linked_turn_id, result_json,
                            raw_roll, selected_option_id, selected_fact
                     FROM director_decisions
                     WHERE linked_turn_id = ?1
                     ORDER BY created_at, id",
                )?;
                statement
                    .query_map(rusqlite::params![turn_id], director_decision_from_row)?
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .await?)
    }

    async fn director_facts_from_last(
        &self,
        last_turn_id: Option<String>,
    ) -> Result<Vec<DirectorFact>> {
        let Some(last_turn_id) = last_turn_id else {
            return Ok(Vec::new());
        };
        let rows = self
            .connection
            .call(move |db| {
                let mut statement = db.prepare(
                    "WITH RECURSIVE chain(id, parent_turn_id, turn_sequence) AS (
                         SELECT id, parent_turn_id, turn_sequence FROM turns WHERE id = ?1
                         UNION ALL
                         SELECT t.id, t.parent_turn_id, t.turn_sequence
                         FROM turns t JOIN chain c ON c.parent_turn_id = t.id
                     )
                     SELECT d.id, d.linked_turn_id, d.result_json, d.selected_fact
                     FROM chain c JOIN director_decisions d ON d.linked_turn_id = c.id
                     WHERE d.selected_fact IS NOT NULL
                       AND d.selected_option_id <> 'no_material_change'
                     ORDER BY c.turn_sequence",
                )?;
                statement
                    .query_map([last_turn_id], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                        ))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .await?;
        rows.into_iter()
            .map(|row| {
                let result: DirectorResult = serde_json::from_str(&row.2)?;
                let known_by =
                    if result.known_by.is_empty() && result.kind == DirectorKind::BehaviorChoice {
                        vec!["该选择的当事 NPC（legacy behavior_choice）".into()]
                    } else {
                        result.known_by
                    };
                Ok(DirectorFact {
                    decision_id: row.0,
                    turn_id: row.1,
                    kind: result.kind,
                    question: result.question,
                    fact: row.3,
                    visibility: result.visibility,
                    known_by,
                    reveal_condition: result.reveal_condition,
                    social_metadata: result.social_metadata,
                })
            })
            .collect()
    }

    pub async fn social_hazard_misses(&self, last_turn_id: Option<String>) -> Result<u32> {
        let Some(last_turn_id) = last_turn_id else {
            return Ok(0);
        };
        let rows = self
            .connection
            .call(move |db| {
                let mut statement = db.prepare(
                    "WITH RECURSIVE chain(id, parent_turn_id, turn_sequence) AS (
                         SELECT id, parent_turn_id, turn_sequence FROM turns WHERE id = ?1
                         UNION ALL
                         SELECT t.id, t.parent_turn_id, t.turn_sequence
                         FROM turns t JOIN chain c ON c.parent_turn_id = t.id
                     )
                     SELECT d.result_json
                     FROM chain c JOIN director_decisions d ON d.linked_turn_id = c.id
                     WHERE d.kind = 'relationship_initiative'
                     ORDER BY c.turn_sequence DESC",
                )?;
                statement
                    .query_map([last_turn_id], |row| row.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .await?;
        for row in rows {
            let result: DirectorResult = serde_json::from_str(&row)?;
            if let Some(metadata) = result.social_metadata {
                return Ok(metadata.hazard_after);
            }
        }
        Ok(0)
    }

    pub async fn latest_facet_observations(&self, session_id: &str) -> Result<Vec<String>> {
        let session_id = session_id.to_owned();
        let raw = self
            .connection
            .call(move |db| {
                db.query_row(
                    "SELECT o.performed_json FROM session_last_turns s
                JOIN turn_facet_observations o ON o.turn_id=s.last_turn_id WHERE s.session_id=?1",
                    [session_id],
                    |row| row.get::<_, String>(0),
                )
                .optional()
            })
            .await?;
        Ok(raw
            .map(|r| serde_json::from_str(&r))
            .transpose()?
            .unwrap_or_default())
    }

    /// Rebuild only committed ancestors; failed attempts and the other fork branch are absent.
    pub async fn facet_misses(
        &self,
        last_turn_id: Option<String>,
    ) -> Result<std::collections::BTreeMap<String, u32>> {
        let Some(last) = last_turn_id else {
            return Ok(std::collections::BTreeMap::new());
        };
        let rows = self.connection.call(move |db| {
            let mut stmt = db.prepare("WITH RECURSIVE chain(id, parent_turn_id, turn_sequence) AS (
                SELECT id, parent_turn_id, turn_sequence FROM turns WHERE id = ?1
                UNION ALL SELECT t.id, t.parent_turn_id, t.turn_sequence FROM turns t JOIN chain c ON c.parent_turn_id = t.id)
                SELECT d.result_json, o.performed_json, o.misses_after_json FROM chain c
                LEFT JOIN director_decisions d ON d.linked_turn_id = c.id
                LEFT JOIN turn_facet_observations o ON o.turn_id = c.id
                ORDER BY c.turn_sequence, d.id")?;
            stmt.query_map([last], |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, Option<String>>(1)?, row.get::<_, Option<String>>(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()
        }).await?;
        let mut state = std::collections::BTreeMap::new();
        for (decision, observed, effects) in rows {
            if let Some(row) = decision {
                let result: DirectorResult = serde_json::from_str(&row)?;
                if let Some(facet) = result.social_metadata.and_then(|m| m.facet) {
                    state.extend(facet.misses_after);
                }
            }
            if let Some(row) = effects {
                // Absolute values are idempotent even when multiple decisions join this turn.
                state.extend(serde_json::from_str::<
                    std::collections::BTreeMap<String, u32>,
                >(&row)?);
            } else if let Some(row) = observed {
                for id in serde_json::from_str::<Vec<String>>(&row)? {
                    state.insert(id, 0);
                }
            }
        }
        Ok(state)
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
        crate::facets::validate_observations(&pending.performed_directions)?;
        if let Some(effects) = &pending.observed_misses_after {
            let observed = pending
                .performed_directions
                .iter()
                .collect::<std::collections::BTreeSet<_>>();
            if effects.keys().collect::<std::collections::BTreeSet<_>>() != observed {
                return Err(Error::InvalidModelOutput(
                    "observation effects must match performed directions".into(),
                ));
            }
        }
        let observed_effects_json = pending
            .observed_misses_after
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let performed_json = serde_json::to_string(
            &pending
                .performed_directions
                .iter()
                .collect::<std::collections::BTreeSet<_>>(),
        )?;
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
        let mut director_values = Vec::with_capacity(pending.director_decisions.len());
        for decision in &pending.director_decisions {
            director_values.push((
                decision.id.clone(),
                decision.session_id.clone(),
                decision.request_id.clone(),
                decision.attempt_id.clone(),
                serde_json::to_string(&decision.result)?,
                decision.raw_roll.map(i64::from),
                decision.selected_option_id.clone(),
                decision.selected_fact.clone(),
                director_kind_name(&decision.result.kind).to_owned(),
                director_visibility_name(&decision.result.visibility).to_owned(),
                decision.result.reveal_condition.clone(),
            ));
        }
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
                    "INSERT INTO turn_facet_observations(turn_id, performed_json, misses_after_json) VALUES (?1, ?2, ?3)",
                    rusqlite::params![pending.turn_id, performed_json, observed_effects_json],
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
                for value in &director_values {
                    tx.execute(
                        "INSERT INTO director_decisions
                         (id, session_id, request_id, attempt_id, linked_turn_id, result_json,
                          raw_roll, selected_option_id, selected_fact, kind, visibility,
                          reveal_condition)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                        rusqlite::params![
                            value.0,
                            value.1,
                            value.2,
                            value.3,
                            pending.turn_id,
                            value.4,
                            value.5,
                            value.6,
                            value.7,
                            value.8,
                            value.9,
                            value.10
                        ],
                    )?;
                }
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
        let values = (session_id.to_owned(), lane.to_owned());
        Ok(self
            .connection
            .call(move |db| {
                db.query_row(
                    "SELECT id, session_id, lane, thread_id, fingerprint, full_context,
                        last_synced_turn_id, state, pending_attempt_id, pending_turn_id,
                        cold_seed_tokens, last_input_tokens, last_cached_input_tokens,
                        last_cache_write_input_tokens, ewma_new_tokens, usage_calls, seed_input_chars, ewma_growth_tokens
                 FROM corrector_threads
                 WHERE session_id = ?1 AND lane = ?2 AND active = 1",
                    rusqlite::params![values.0, values.1],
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
        let attempt_id = attempt_id.to_owned();
        Ok(self
            .connection
            .call(move |db| {
                let mut statement = db.prepare(
                    "SELECT id, session_id, lane, thread_id, fingerprint, full_context,
                        last_synced_turn_id, state, pending_attempt_id, pending_turn_id,
                        cold_seed_tokens, last_input_tokens, last_cached_input_tokens,
                        last_cache_write_input_tokens, ewma_new_tokens, usage_calls, seed_input_chars, ewma_growth_tokens
                 FROM corrector_threads WHERE active = 1 AND pending_attempt_id = ?1",
                )?;
                statement
                    .query_map([attempt_id], corrector_thread_from_row)?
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
        let values = (
            session_id.to_owned(),
            lane.to_owned(),
            thread_id.to_owned(),
            fingerprint.to_owned(),
            full_context,
        );
        self.connection
            .call(move |db| {
                let tx = db.transaction()?;
                tx.execute(
                "UPDATE corrector_threads SET active = 0, state = 'stale', updated_at = unixepoch()
                 WHERE session_id = ?1 AND lane = ?2 AND active = 1",
                rusqlite::params![values.0, values.1],
            )?;
                tx.execute(
                    "INSERT INTO corrector_threads
                 (session_id, lane, thread_id, fingerprint, full_context)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                    rusqlite::params![values.0, values.1, values.2, values.3, values.4],
                )?;
                tx.commit()?;
                Ok(())
            })
            .await?;
        self.active_corrector_thread(session_id, lane)
            .await?
            .ok_or_else(|| Error::InvalidModelOutput("failed to persist Codex thread".into()))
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
    let mut statement = db.prepare(
        "SELECT id, session_id, request_id, attempt_id, linked_turn_id, result_json,
                raw_roll, selected_option_id, selected_fact
         FROM director_decisions WHERE linked_turn_id = ?1 ORDER BY created_at, id",
    )?;
    let decisions = statement
        .query_map([turn_id], director_decision_from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let decisions_json = serde_json::to_string_pretty(&decisions)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
    Ok(format!(
        "[NEKOS_CANONICAL_TURN id={id}] Repeated markers with this id denote the same canonical turn and must not be counted twice. Earlier candidates and audit reviews for this turn are revision-process records only. FINAL replaces those candidates; issues resolved in FINAL must not be treated as defects in later turns. DIRECTOR_DECISIONS are committed canonical results, including hidden results selected by Runtime; later plans and audits must preserve them even before narrative reveal.\nUSER:\n{user_input}\nFINAL:\n{narrative}\nEND_TIME:{end_time}\nDIRECTOR_DECISIONS:\n{decisions_json}"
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

fn director_decision_query(
    db: &rusqlite::Connection,
    session_id: &str,
    request_id: &str,
) -> rusqlite::Result<DirectorDecision> {
    db.query_row(
        "SELECT id, session_id, request_id, attempt_id, linked_turn_id, result_json,
                raw_roll, selected_option_id, selected_fact
         FROM director_decisions WHERE session_id = ?1 AND request_id = ?2",
        rusqlite::params![session_id, request_id],
        director_decision_from_row,
    )
}

fn director_decision_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<DirectorDecision> {
    let result_json = row.get::<_, String>(5)?;
    let result = serde_json::from_str(&result_json).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            result_json.len(),
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })?;
    Ok(DirectorDecision {
        id: row.get(0)?,
        session_id: row.get(1)?,
        request_id: row.get(2)?,
        attempt_id: row.get(3)?,
        linked_turn_id: row.get(4)?,
        result,
        raw_roll: row.get::<_, Option<i64>>(6)?.map(|value| value as u32),
        selected_option_id: row.get(7)?,
        selected_fact: row.get(8)?,
    })
}

fn director_kind_name(kind: &DirectorKind) -> &'static str {
    match kind {
        DirectorKind::None => "none",
        DirectorKind::RandomMechanism => "random_mechanism",
        DirectorKind::ActionResolution => "action_resolution",
        DirectorKind::HiddenFact => "hidden_fact",
        DirectorKind::ExternalContingency => "external_contingency",
        DirectorKind::RelationshipInitiative => "relationship_initiative",
        DirectorKind::BehaviorChoice => "behavior_choice",
        DirectorKind::AmbientEvent => "ambient_event",
    }
}

fn director_visibility_name(visibility: &DirectorVisibility) -> &'static str {
    match visibility {
        DirectorVisibility::None => "none",
        DirectorVisibility::PublicImmediately => "public_immediately",
        DirectorVisibility::HiddenUntilReveal => "hidden_until_reveal",
        DirectorVisibility::Progressive => "progressive",
    }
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
