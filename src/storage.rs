use std::path::Path;

use tokio_rusqlite::{Connection, rusqlite};
use uuid::Uuid;

use crate::{
    Error, Result,
    domain::{
        CompletedTurn, ContextDraft, EventRecord, NarrativeRecord, PendingTurn, RenderedOption,
        Session, TurnRecord,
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
                         fork_boundary_turn_id TEXT,
                         time_origin TEXT NOT NULL,
                         in_world_tick INTEGER NOT NULL CHECK (in_world_tick >= 0),
                         created_at INTEGER NOT NULL DEFAULT (unixepoch())
                     );
                     CREATE TABLE IF NOT EXISTS turns (
                         id TEXT PRIMARY KEY,
                         session_id TEXT NOT NULL REFERENCES sessions(id),
                         parent_turn_id TEXT REFERENCES turns(id),
                         request_id TEXT NOT NULL UNIQUE,
                         turn_sequence INTEGER NOT NULL CHECK (turn_sequence > 0),
                         user_input TEXT NOT NULL,
                         in_world_tick INTEGER NOT NULL CHECK (in_world_tick >= 0),
                         usage_json TEXT NOT NULL,
                         created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                         UNIQUE(session_id, turn_sequence)
                     );
                     CREATE TABLE IF NOT EXISTS session_heads (
                         session_id TEXT PRIMARY KEY REFERENCES sessions(id),
                         turn_id TEXT REFERENCES turns(id)
                     );
                     CREATE TABLE IF NOT EXISTS simulator_events (
                         turn_id TEXT NOT NULL REFERENCES turns(id),
                         event_index INTEGER NOT NULL CHECK (event_index >= 0),
                         in_world_tick INTEGER NOT NULL CHECK (in_world_tick >= 0),
                         natural_language_text TEXT NOT NULL CHECK (length(trim(natural_language_text)) > 0),
                         PRIMARY KEY(turn_id, event_index)
                     );
                     CREATE TABLE IF NOT EXISTS narrative_outputs (
                         turn_id TEXT PRIMARY KEY REFERENCES turns(id),
                         natural_language_text TEXT NOT NULL CHECK (length(trim(natural_language_text)) > 0),
                         options_json TEXT NOT NULL
                     );
                     CREATE TABLE IF NOT EXISTS simulator_snapshots (
                         id TEXT PRIMARY KEY,
                         session_id TEXT NOT NULL REFERENCES sessions(id),
                         through_turn_id TEXT REFERENCES turns(id),
                         through_turn_sequence INTEGER NOT NULL CHECK (through_turn_sequence >= 0),
                         in_world_tick INTEGER NOT NULL CHECK (in_world_tick >= 0),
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
                     CREATE INDEX IF NOT EXISTS idx_events_tick ON simulator_events(in_world_tick, turn_id, event_index);
                     CREATE INDEX IF NOT EXISTS idx_snapshots_session_sequence
                         ON simulator_snapshots(session_id, through_turn_sequence DESC);",
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn create_session(&self, time_origin: &str, canon: &str) -> Result<Session> {
        let id = Uuid::now_v7().to_string();
        let snapshot_id = Uuid::now_v7().to_string();
        let id_for_db = id.clone();
        let origin = time_origin.to_owned();
        let canon = canon.to_owned();
        self.connection
            .call(move |db| {
                let tx = db.transaction()?;
                tx.execute(
                    "INSERT INTO sessions(id, time_origin, in_world_tick) VALUES (?1, ?2, 0)",
                    rusqlite::params![id_for_db, origin],
                )?;
                tx.execute(
                    "INSERT INTO session_heads(session_id, turn_id) VALUES (?1, NULL)",
                    [&id_for_db],
                )?;
                tx.execute(
                    "INSERT INTO simulator_snapshots
                       (id, session_id, through_turn_id, through_turn_sequence, in_world_tick, natural_language_text)
                     VALUES (?1, ?2, NULL, 0, 0, '')",
                    rusqlite::params![snapshot_id, id_for_db],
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
                    "SELECT s.id, s.parent_session_id, s.fork_boundary_turn_id, s.time_origin,
                        s.in_world_tick, h.turn_id
                 FROM sessions s JOIN session_heads h ON h.session_id = s.id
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
                    "SELECT s.id, s.parent_session_id, s.fork_boundary_turn_id, s.time_origin,
                        s.in_world_tick, h.turn_id
                 FROM sessions s JOIN session_heads h ON h.session_id = s.id
                 ORDER BY s.created_at DESC, s.id DESC",
                )?;
                statement.query_map([], session_from_row)?.collect()
            })
            .await?)
    }

    pub async fn load_context(&self, session_id: &str) -> Result<ContextDraft> {
        let session = self.get_session(session_id).await?;
        let session_key = session_id.to_owned();
        let head = session.head_turn_id.clone();
        let (snapshot, snapshot_through_turn_id, through_sequence, canon) = self
            .connection
            .call(move |db| {
                let snapshot = db.query_row(
                    "SELECT natural_language_text, through_turn_id, through_turn_sequence
                 FROM simulator_snapshots WHERE session_id = ?1
                 ORDER BY through_turn_sequence DESC, created_at DESC LIMIT 1",
                    [&session_key],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, Option<String>>(1)?,
                            row.get::<_, i64>(2)?,
                        ))
                    },
                )?;
                let canon = db.query_row(
                    "SELECT natural_language_text FROM character_canon WHERE session_id = ?1",
                    [&session_key],
                    |row| row.get(0),
                )?;
                Ok((snapshot.0, snapshot.1, snapshot.2, canon))
            })
            .await?;

        let events = if let Some(head) = head {
            self.events_on_chain(&head, through_sequence as u64).await?
        } else {
            Vec::new()
        };
        Ok(ContextDraft {
            session,
            snapshot,
            snapshot_through_turn_id,
            events,
            character_canon: canon,
        })
    }

    async fn events_on_chain(&self, head: &str, after_sequence: u64) -> Result<Vec<EventRecord>> {
        let head = head.to_owned();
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
                 SELECT e.turn_id, e.event_index, e.in_world_tick, e.natural_language_text
                 FROM chain c JOIN simulator_events e ON e.turn_id = c.id
                 WHERE c.turn_sequence > ?2
                 ORDER BY c.turn_sequence, e.event_index",
                )?;
                statement
                    .query_map(rusqlite::params![head, after_sequence as i64], |row| {
                        Ok(EventRecord {
                            turn_id: row.get(0)?,
                            event_index: row.get::<_, i64>(1)? as u64,
                            in_world_tick: row.get::<_, i64>(2)? as u64,
                            text: row.get(3)?,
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
                "SELECT t.id, t.request_id, n.natural_language_text, n.options_json, t.in_world_tick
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
                            row.get::<_, i64>(4)?,
                        ))
                    })
                    .transpose()
            })
            .await?;
        raw.map(|(turn_id, request_id, narrative, options_json, tick)| {
            Ok(CompletedTurn {
                turn_id,
                request_id,
                narrative,
                options: serde_json::from_str(&options_json)?,
                in_world_tick: tick as u64,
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
            in_world_tick: pending.resulting_tick,
        };
        let options_json = serde_json::to_string(&pending.rendered.options)?;
        let usage_json = serde_json::to_string(&pending.usage)?;
        let output_on_conflict = output.clone();
        let result = self.connection.call(move |db| {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let current_head: Option<String> = tx.query_row(
                "SELECT turn_id FROM session_heads WHERE session_id = ?1",
                [&pending.session_id],
                |row| row.get(0),
            )?;
            if current_head != pending.parent_turn_id {
                return Err(rusqlite::Error::InvalidParameterName("session head changed during generation".into()));
            }
            tx.execute(
                "INSERT INTO turns
                   (id, session_id, parent_turn_id, request_id, turn_sequence, user_input, in_world_tick, usage_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                rusqlite::params![pending.turn_id, pending.session_id, pending.parent_turn_id,
                    pending.request_id, pending.turn_sequence as i64, pending.user_input,
                    pending.resulting_tick as i64, usage_json],
            )?;
            for (index, event) in pending.simulator.events.iter().enumerate() {
                tx.execute(
                    "INSERT INTO simulator_events(turn_id, event_index, in_world_tick, natural_language_text)
                     VALUES (?1, ?2, ?3, ?4)",
                    rusqlite::params![pending.turn_id, index as i64, pending.resulting_tick as i64, event],
                )?;
            }
            tx.execute(
                "INSERT INTO narrative_outputs(turn_id, natural_language_text, options_json) VALUES (?1, ?2, ?3)",
                rusqlite::params![pending.turn_id, pending.rendered.narrative, options_json],
            )?;
            tx.execute(
                "UPDATE sessions SET in_world_tick = ?2 WHERE id = ?1",
                rusqlite::params![pending.session_id, pending.resulting_tick as i64],
            )?;
            tx.execute(
                "UPDATE session_heads SET turn_id = ?2 WHERE session_id = ?1",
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

    pub async fn save_snapshot(
        &self,
        session_id: &str,
        through_turn_id: &str,
        through_sequence: u64,
        in_world_tick: u64,
        state: &str,
    ) -> Result<()> {
        let values = (
            Uuid::now_v7().to_string(),
            session_id.to_owned(),
            through_turn_id.to_owned(),
            state.to_owned(),
        );
        self.connection.call(move |db| {
            db.execute(
                "INSERT OR IGNORE INTO simulator_snapshots
                   (id, session_id, through_turn_id, through_turn_sequence, in_world_tick, natural_language_text)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![values.0, values.1, values.2, through_sequence as i64, in_world_tick as i64, values.3],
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
        let source = self.get_session(session_id).await?;
        let canon = self.load_context(session_id).await?.character_canon;
        let events = match boundary {
            Some(turn) => self.events_on_chain(&turn.id, 0).await?,
            None => Vec::new(),
        };
        let state = events
            .iter()
            .map(|event| event.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let new_id = Uuid::now_v7().to_string();
        let snapshot_id = Uuid::now_v7().to_string();
        let parent = session_id.to_owned();
        let target = target_turn_id.to_owned();
        let boundary_id = boundary.map(|turn| turn.id.clone());
        let boundary_sequence = boundary.map_or(0, |turn| turn.turn_sequence);
        let boundary_tick = boundary.map_or(0, |turn| turn.in_world_tick);
        let origin = source.time_origin;
        let db_id = new_id.clone();
        self.connection.call(move |db| {
            let tx = db.transaction()?;
            tx.execute(
                "INSERT INTO sessions
                   (id, parent_session_id, fork_boundary_turn_id, time_origin, in_world_tick)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![db_id, parent, target, origin, boundary_tick as i64],
            )?;
            tx.execute(
                "INSERT INTO session_heads(session_id, turn_id) VALUES (?1, ?2)",
                rusqlite::params![db_id, boundary_id],
            )?;
            tx.execute(
                "INSERT INTO simulator_snapshots
                   (id, session_id, through_turn_id, through_turn_sequence, in_world_tick, natural_language_text)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![snapshot_id, db_id, boundary_id, boundary_sequence as i64, boundary_tick as i64, state],
            )?;
            tx.execute(
                "INSERT INTO character_canon(session_id, natural_language_text) VALUES (?1, ?2)",
                rusqlite::params![db_id, canon],
            )?;
            tx.commit()
        }).await?;
        self.get_session(&new_id).await
    }

    pub async fn history(&self, session_id: &str) -> Result<Vec<TurnRecord>> {
        let session = self.get_session(session_id).await?;
        let Some(head) = session.head_turn_id else {
            return Ok(Vec::new());
        };
        Ok(self.connection.call(move |db| {
            let mut statement = db.prepare(
                "WITH RECURSIVE chain(id, session_id, parent_turn_id, request_id, turn_sequence, user_input, in_world_tick) AS (
                    SELECT id, session_id, parent_turn_id, request_id, turn_sequence, user_input, in_world_tick
                    FROM turns WHERE id = ?1
                    UNION ALL
                    SELECT t.id, t.session_id, t.parent_turn_id, t.request_id, t.turn_sequence, t.user_input, t.in_world_tick
                    FROM turns t JOIN chain c ON c.parent_turn_id = t.id
                 )
                 SELECT id, session_id, parent_turn_id, request_id, turn_sequence, user_input, in_world_tick
                 FROM chain ORDER BY turn_sequence",
            )?;
            statement.query_map([head], |row| Ok(TurnRecord {
                id: row.get(0)?, session_id: row.get(1)?, parent_turn_id: row.get(2)?, request_id: row.get(3)?,
                turn_sequence: row.get::<_, i64>(4)? as u64, user_input: row.get(5)?,
                in_world_tick: row.get::<_, i64>(6)? as u64,
            }))?.collect()
        }).await?)
    }

    pub async fn narratives(&self, session_id: &str) -> Result<Vec<NarrativeRecord>> {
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
            output.push(NarrativeRecord {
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
    ) -> Result<Vec<EventRecord>> {
        let context = self.load_context(session_id).await?;
        let all = match context.session.head_turn_id {
            Some(head) => self.events_on_chain(&head, 0).await?,
            None => Vec::new(),
        };
        let query = query.to_lowercase();
        Ok(all
            .into_iter()
            .filter(|event| event.text.to_lowercase().contains(&query))
            .take(20)
            .collect())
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
        fork_boundary_turn_id: row.get(2)?,
        time_origin: row.get(3)?,
        in_world_tick: row.get::<_, i64>(4)? as u64,
        head_turn_id: row.get(5)?,
    })
}

fn is_unique_request_error(error: &tokio_rusqlite::Error) -> bool {
    matches!(error, tokio_rusqlite::Error::Error(rusqlite::Error::SqliteFailure(code, _))
        if code.code == rusqlite::ErrorCode::ConstraintViolation)
}
