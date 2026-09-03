use std::path::Path;

use tokio_rusqlite::{Connection, rusqlite};
use uuid::Uuid;

use crate::{
    Error, Result,
    runtime_types::{
        ArchivedTurn, CanonicalEvent, CanonicalTimelineEntry, CompletedTurn, ContextDraft,
        NarrativeOutput, PendingTurn, RenderedOption, Session, TimelineEntry,
    },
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

    async fn migrate(&self) -> Result<()> {
        self.connection
            .call(|db| {
                db.execute_batch(
                    "PRAGMA journal_mode = WAL;
                     PRAGMA synchronous = FULL;
                     PRAGMA foreign_keys = ON;
                     CREATE TABLE IF NOT EXISTS sessions (
                         id TEXT PRIMARY KEY,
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
                     CREATE TABLE IF NOT EXISTS simulator_timeline_entries (
                         turn_id TEXT NOT NULL REFERENCES turns(id),
                         entry_index INTEGER NOT NULL CHECK (entry_index >= 0),
                         entry_type TEXT NOT NULL CHECK (entry_type IN ('time', 'event')),
                         value TEXT NOT NULL CHECK (length(trim(value)) > 0),
                         PRIMARY KEY(turn_id, entry_index)
                     );
                     CREATE TABLE IF NOT EXISTS narrative_outputs (
                         turn_id TEXT PRIMARY KEY REFERENCES turns(id),
                         natural_language_text TEXT NOT NULL CHECK (length(trim(natural_language_text)) > 0),
                         options_json TEXT NOT NULL
                     );
                     CREATE TABLE IF NOT EXISTS compacted_states (
                         id TEXT PRIMARY KEY,
                         session_id TEXT NOT NULL REFERENCES sessions(id),
                         through_turn_id TEXT REFERENCES turns(id),
                         through_turn_sequence INTEGER NOT NULL CHECK (through_turn_sequence >= 0),
                         in_world_time TEXT NOT NULL,
                         natural_language_text TEXT NOT NULL,
                         created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                         UNIQUE(session_id, through_turn_id)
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
                     CREATE INDEX IF NOT EXISTS idx_turns_parent ON turns(parent_turn_id);
                     CREATE INDEX IF NOT EXISTS idx_compacted_states_session_sequence
                         ON compacted_states(session_id, through_turn_sequence DESC);",
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn create_session(&self, in_world_time: &str, canon: &str) -> Result<Session> {
        let id = Uuid::now_v7().to_string();
        let compacted_state_id = Uuid::now_v7().to_string();
        let id_for_db = id.clone();
        let in_world_time = in_world_time.to_owned();
        let canon = canon.to_owned();
        self.connection
            .call(move |db| {
                let tx = db.transaction()?;
                tx.execute(
                    "INSERT INTO sessions(id) VALUES (?1)",
                    [&id_for_db],
                )?;
                tx.execute(
                    "INSERT INTO session_last_turns(session_id, last_turn_id) VALUES (?1, NULL)",
                    [&id_for_db],
                )?;
                tx.execute(
                    "INSERT INTO compacted_states
                       (id, session_id, through_turn_id, through_turn_sequence, in_world_time, natural_language_text)
                     VALUES (?1, ?2, NULL, 0, ?3, '')",
                    rusqlite::params![compacted_state_id, id_for_db, in_world_time],
                )?;
                tx.execute(
                    "INSERT INTO character_canon(session_id, natural_language_text) VALUES (?1, ?2)",
                    rusqlite::params![id_for_db, canon],
                )?;
                tx.commit()
            })
            .await?;
        self.get_session(&id).await
    }

    pub async fn get_session(&self, id: &str) -> Result<Session> {
        let id = id.to_owned();
        let query_id = id.clone();
        let result = self
            .connection
            .call(move |db| {
                let mut statement = db.prepare(
                    "SELECT s.id, s.parent_session_id, s.parent_session_last_turn_id, h.last_turn_id
                 FROM sessions s JOIN session_last_turns h ON h.session_id = s.id
                 WHERE s.id = ?1",
                )?;
                let mut rows = statement.query([query_id])?;
                rows.next()?.map(session_from_row).transpose()
            })
            .await?;
        result.ok_or_else(|| Error::SessionNotFound(id))
    }

    pub async fn list_sessions(&self) -> Result<Vec<Session>> {
        Ok(self
            .connection
            .call(|db| {
                let mut statement = db.prepare(
                    "SELECT s.id, s.parent_session_id, s.parent_session_last_turn_id, h.last_turn_id
                 FROM sessions s JOIN session_last_turns h ON h.session_id = s.id
                 ORDER BY s.created_at DESC, s.id DESC",
                )?;
                statement.query_map([], session_from_row)?.collect()
            })
            .await?)
    }

    pub async fn load_context(&self, session_id: &str) -> Result<ContextDraft> {
        let session = self.get_session(session_id).await?;
        let session_key = session_id.to_owned();
        let last_turn = session.last_turn_id.clone();
        let (
            compacted_state,
            compacted_through_turn_id,
            compacted_state_time,
            through_sequence,
            canon,
        ) = self
            .connection
            .call(move |db| {
                let compacted_state = db.query_row(
                    "SELECT natural_language_text, through_turn_id, in_world_time, through_turn_sequence
                 FROM compacted_states WHERE session_id = ?1
                 ORDER BY through_turn_sequence DESC, created_at DESC LIMIT 1",
                    [&session_key],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, Option<String>>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, i64>(3)?,
                        ))
                    },
                )?;
                let canon = db.query_row(
                    "SELECT natural_language_text FROM character_canon WHERE session_id = ?1",
                    [&session_key],
                    |row| row.get(0),
                )?;
                Ok((
                    compacted_state.0,
                    compacted_state.1,
                    compacted_state.2,
                    compacted_state.3,
                    canon,
                ))
            })
            .await?;

        let timeline = if let Some(last_turn) = last_turn {
            self.timeline_on_chain(&last_turn, through_sequence as u64)
                .await?
        } else {
            Vec::new()
        };
        let current_time = match &session.last_turn_id {
            Some(last_turn) => self.turn_end_time(last_turn).await?,
            None => compacted_state_time.clone(),
        };
        Ok(ContextDraft {
            session,
            current_time,
            compacted_state,
            compacted_through_turn_id,
            compacted_state_time,
            timeline,
            character_canon: canon,
        })
    }

    async fn timeline_on_chain(
        &self,
        last_turn: &str,
        after_sequence: u64,
    ) -> Result<Vec<CanonicalTimelineEntry>> {
        let last_turn = last_turn.to_owned();
        Ok(self
            .connection
            .call(move |db| {
                let mut statement = db.prepare(
                    "WITH RECURSIVE chain(id, parent_turn_id, turn_sequence) AS (
                    SELECT id, parent_turn_id, turn_sequence FROM turns WHERE id = ?1
                    UNION ALL
                    SELECT t.id, t.parent_turn_id, t.turn_sequence
                    FROM turns t JOIN chain c ON c.parent_turn_id = t.id
                 )
                 SELECT e.turn_id, e.entry_index, e.entry_type, e.value
                 FROM chain c JOIN simulator_timeline_entries e ON e.turn_id = c.id
                 WHERE c.turn_sequence > ?2
                 ORDER BY c.turn_sequence, e.entry_index",
                )?;
                statement
                    .query_map(rusqlite::params![last_turn, after_sequence as i64], |row| {
                        let entry_type = row.get::<_, String>(2)?;
                        let value = row.get::<_, String>(3)?;
                        let entry = match entry_type.as_str() {
                            "time" => TimelineEntry::Time { value },
                            "event" => TimelineEntry::Event { text: value },
                            _ => return Err(rusqlite::Error::InvalidQuery),
                        };
                        Ok(CanonicalTimelineEntry {
                            turn_id: row.get(0)?,
                            entry_index: row.get::<_, i64>(1)? as u64,
                            entry,
                        })
                    })?
                    .collect()
            })
            .await?)
    }

    pub async fn completed_by_request(&self, request_id: &str) -> Result<Option<CompletedTurn>> {
        let request_id = request_id.to_owned();
        let raw = self
            .connection
            .call(move |db| {
                let mut statement = db.prepare(
                    "SELECT t.id, t.request_id, n.natural_language_text, n.options_json, t.end_time
                 FROM turns t JOIN narrative_outputs n ON n.turn_id = t.id WHERE t.request_id = ?1",
                )?;
                let mut rows = statement.query([request_id])?;
                rows.next()?
                    .map(|row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, String>(4)?,
                        ))
                    })
                    .transpose()
            })
            .await?;
        raw.map(|(turn_id, request_id, narrative, options_json, end_time)| {
            Ok(CompletedTurn {
                turn_id,
                request_id,
                narrative,
                options: serde_json::from_str(&options_json)?,
                end_time,
            })
        })
        .transpose()
    }

    pub async fn commit_turn(&self, pending: PendingTurn) -> Result<CompletedTurn> {
        if let Some(existing) = self.completed_by_request(&pending.request_id).await? {
            return Ok(existing);
        }
        let output = CompletedTurn {
            turn_id: pending.turn_id.clone(),
            request_id: pending.request_id.clone(),
            narrative: pending.rendered.narrative.clone(),
            options: pending.rendered.options.clone(),
            end_time: pending.end_time.clone(),
        };
        let options_json = serde_json::to_string(&pending.rendered.options)?;
        let usage_json = serde_json::to_string(&pending.usage)?;
        let output_on_conflict = output.clone();
        let result = self.connection.call(move |db| {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let current_last_turn: Option<String> = tx.query_row(
                "SELECT last_turn_id FROM session_last_turns WHERE session_id = ?1",
                [&pending.session_id],
                |row| row.get(0),
            )?;
            if current_last_turn != pending.parent_turn_id {
                return Err(rusqlite::Error::InvalidParameterName("session last turn changed during generation".into()));
            }
            tx.execute(
                "INSERT INTO turns
                   (id, session_id, parent_turn_id, request_id, turn_sequence, user_input, end_time, usage_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                rusqlite::params![pending.turn_id, pending.session_id, pending.parent_turn_id,
                    pending.request_id, pending.turn_sequence as i64, pending.user_input,
                    pending.end_time, usage_json],
            )?;
            for (index, entry) in pending.simulator.timeline.iter().enumerate() {
                let (entry_type, value) = match entry {
                    TimelineEntry::Time { value } => ("time", value),
                    TimelineEntry::Event { text } => ("event", text),
                };
                tx.execute(
                    "INSERT INTO simulator_timeline_entries(turn_id, entry_index, entry_type, value)
                     VALUES (?1, ?2, ?3, ?4)",
                    rusqlite::params![pending.turn_id, index as i64, entry_type, value],
                )?;
            }
            tx.execute(
                "INSERT INTO narrative_outputs(turn_id, natural_language_text, options_json) VALUES (?1, ?2, ?3)",
                rusqlite::params![pending.turn_id, pending.rendered.narrative, options_json],
            )?;
            tx.execute(
                "UPDATE session_last_turns SET last_turn_id = ?2 WHERE session_id = ?1",
                rusqlite::params![pending.session_id, pending.turn_id],
            )?;
            tx.commit()?;
            Ok(())
        }).await;
        match result {
            Ok(()) => Ok(output),
            Err(error) if is_unique_request_error(&error) => self
                .completed_by_request(&output_on_conflict.request_id)
                .await?
                .ok_or(error.into()),
            Err(error) => Err(error.into()),
        }
    }

    pub async fn save_compacted_state(
        &self,
        session_id: &str,
        through_turn_id: &str,
        through_sequence: u64,
        in_world_time: &str,
        state: &str,
    ) -> Result<()> {
        let values = (
            Uuid::now_v7().to_string(),
            session_id.to_owned(),
            through_turn_id.to_owned(),
            in_world_time.to_owned(),
            state.to_owned(),
        );
        self.connection.call(move |db| {
            db.execute(
                "INSERT OR IGNORE INTO compacted_states
                   (id, session_id, through_turn_id, through_turn_sequence, in_world_time, natural_language_text)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![values.0, values.1, values.2, through_sequence as i64, values.3, values.4],
            )?;
            Ok(())
        }).await?;
        Ok(())
    }

    pub async fn fork_before(&self, session_id: &str, target_turn_id: &str) -> Result<Session> {
        let chain = self.history(session_id).await?;
        let target_index = chain
            .iter()
            .position(|turn| turn.id == target_turn_id)
            .ok_or_else(|| Error::TurnNotFound(target_turn_id.to_owned()))?;
        let boundary = target_index.checked_sub(1).map(|index| &chain[index]);
        let canon = self.load_context(session_id).await?.character_canon;
        let timeline = match boundary {
            Some(turn) => self.timeline_on_chain(&turn.id, 0).await?,
            None => Vec::new(),
        };
        let state = timeline
            .iter()
            .filter_map(|entry| match &entry.entry {
                TimelineEntry::Event { text } => Some(text.as_str()),
                TimelineEntry::Time { .. } => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        let new_id = Uuid::now_v7().to_string();
        let compacted_state_id = Uuid::now_v7().to_string();
        let parent = session_id.to_owned();
        let boundary_id = boundary.map(|turn| turn.id.clone());
        let boundary_sequence = boundary.map_or(0, |turn| turn.turn_sequence);
        let boundary_time = match boundary {
            Some(turn) => turn.end_time.clone(),
            None => self.initial_time(session_id).await?,
        };
        let db_id = new_id.clone();
        self.connection.call(move |db| {
            let tx = db.transaction()?;
            tx.execute(
                "INSERT INTO sessions
                   (id, parent_session_id, parent_session_last_turn_id)
                 VALUES (?1, ?2, ?3)",
                rusqlite::params![db_id, parent, boundary_id],
            )?;
            tx.execute(
                "INSERT INTO session_last_turns(session_id, last_turn_id) VALUES (?1, ?2)",
                rusqlite::params![db_id, boundary_id],
            )?;
            tx.execute(
                "INSERT INTO compacted_states
                   (id, session_id, through_turn_id, through_turn_sequence, in_world_time, natural_language_text)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![compacted_state_id, db_id, boundary_id, boundary_sequence as i64, boundary_time, state],
            )?;
            tx.execute(
                "INSERT INTO character_canon(session_id, natural_language_text) VALUES (?1, ?2)",
                rusqlite::params![db_id, canon],
            )?;
            tx.commit()
        }).await?;
        self.get_session(&new_id).await
    }

    pub async fn history(&self, session_id: &str) -> Result<Vec<ArchivedTurn>> {
        let session = self.get_session(session_id).await?;
        let Some(last_turn) = session.last_turn_id else {
            return Ok(Vec::new());
        };
        Ok(self.connection.call(move |db| {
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
            statement.query_map([last_turn], |row| Ok(ArchivedTurn {
                id: row.get(0)?, session_id: row.get(1)?, parent_turn_id: row.get(2)?, request_id: row.get(3)?,
                turn_sequence: row.get::<_, i64>(4)? as u64, user_input: row.get(5)?,
                end_time: row.get(6)?,
            }))?.collect()
        }).await?)
    }

    async fn turn_end_time(&self, turn_id: &str) -> Result<String> {
        let turn_id = turn_id.to_owned();
        Ok(self
            .connection
            .call(move |db| {
                db.query_row(
                    "SELECT end_time FROM turns WHERE id = ?1",
                    [turn_id],
                    |row| row.get(0),
                )
            })
            .await?)
    }

    async fn initial_time(&self, session_id: &str) -> Result<String> {
        let session_id = session_id.to_owned();
        Ok(self
            .connection
            .call(move |db| {
                db.query_row(
                    "SELECT in_world_time FROM compacted_states
                     WHERE session_id = ?1 AND through_turn_id IS NULL",
                    [session_id],
                    |row| row.get(0),
                )
            })
            .await?)
    }

    pub async fn narratives(&self, session_id: &str) -> Result<Vec<NarrativeOutput>> {
        let history = self.history(session_id).await?;
        let ids = history.into_iter().map(|turn| turn.id).collect::<Vec<_>>();
        let mut output = Vec::with_capacity(ids.len());
        for id in ids {
            let query_id = id.clone();
            let record = self.connection.call(move |db| db.query_row(
                "SELECT natural_language_text, options_json FROM narrative_outputs WHERE turn_id = ?1",
                [&query_id],
                |row| Ok((id, row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )).await?;
            output.push(NarrativeOutput {
                turn_id: record.0,
                narrative: record.1,
                options: serde_json::from_str(&record.2)?,
            });
        }
        Ok(output)
    }

    pub async fn search_simulator_history(
        &self,
        session_id: &str,
        query: &str,
    ) -> Result<Vec<CanonicalEvent>> {
        let session = self.get_session(session_id).await?;
        let Some(last_turn) = session.last_turn_id else {
            return Ok(Vec::new());
        };
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let query = query.to_owned();
        Ok(self
            .connection
            .call(move |db| {
                let mut statement = db.prepare(
                    "WITH RECURSIVE chain(id, parent_turn_id, turn_sequence) AS (
                        SELECT id, parent_turn_id, turn_sequence FROM turns WHERE id = ?1
                        UNION ALL
                        SELECT t.id, t.parent_turn_id, t.turn_sequence
                        FROM turns t JOIN chain c ON c.parent_turn_id = t.id
                     )
                     SELECT e.turn_id, e.entry_index, e.value
                     FROM chain c JOIN simulator_timeline_entries e ON e.turn_id = c.id
                     WHERE e.entry_type = 'event' AND instr(e.value, ?2) > 0
                     ORDER BY c.turn_sequence, e.entry_index
                     LIMIT 20",
                )?;
                statement
                    .query_map(rusqlite::params![last_turn, query], |row| {
                        Ok(CanonicalEvent {
                            turn_id: row.get(0)?,
                            entry_index: row.get::<_, i64>(1)? as u64,
                            text: row.get(2)?,
                        })
                    })?
                    .collect()
            })
            .await?)
    }

    pub async fn set_character_canon(&self, session_id: &str, canon: &str) -> Result<()> {
        self.get_session(session_id).await?;
        let values = (session_id.to_owned(), canon.to_owned());
        self.connection.call(move |db| {
            db.execute(
                "UPDATE character_canon SET natural_language_text = ?2, updated_at = unixepoch() WHERE session_id = ?1",
                rusqlite::params![values.0, values.1],
            )?;
            Ok(())
        }).await?;
        Ok(())
    }

    pub async fn last_options(&self, session_id: &str) -> Result<Vec<RenderedOption>> {
        Ok(self
            .narratives(session_id)
            .await?
            .pop()
            .map_or_else(Vec::new, |record| record.options))
    }
}

fn session_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Session> {
    Ok(Session {
        id: row.get(0)?,
        parent_session_id: row.get(1)?,
        parent_session_last_turn_id: row.get(2)?,
        last_turn_id: row.get(3)?,
    })
}

fn is_unique_request_error(error: &tokio_rusqlite::Error) -> bool {
    matches!(error, tokio_rusqlite::Error::Error(rusqlite::Error::SqliteFailure(code, _))
        if code.code == rusqlite::ErrorCode::ConstraintViolation)
}
