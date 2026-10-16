//! Committed branch history, canonical context and world-state reads.
use super::Storage;
use crate::Error;
use crate::Result;
use crate::runtime_types::{
    ArchivedTurn, CompletedTurn, ContextDraft, NarrativeOutput, Session, SuggestedOption,
    TranscriptTurn,
};
use tokio_rusqlite::rusqlite;
use tokio_rusqlite::rusqlite::OptionalExtension;

impl Storage {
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

    pub async fn world_state(&self, session: &Session) -> Result<crate::world::WorldState> {
        let session_id = session.id.clone();
        let turn_id = session.last_turn_id.clone();
        let raw: Option<String> = self
            .connection
            .call(move |db| {
                if let Some(id) = turn_id {
                    db.query_row(
                        "SELECT state_json FROM world_snapshots WHERE turn_id=?1",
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
        crate::world::WorldState::decode(&raw.ok_or(Error::IncompatibleWorldState)?)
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
        let session_id = session_id.to_owned();
        let after = after_turn_id.map(str::to_owned);
        Ok(self.connection.call(move |db| {
            let mut statement = db.prepare("WITH RECURSIVE chain(id, parent_turn_id, turn_sequence, user_input, end_time) AS (
                SELECT t.id, t.parent_turn_id, t.turn_sequence, t.user_input, t.end_time FROM turns t
                JOIN session_last_turns h ON h.last_turn_id = t.id WHERE h.session_id = ?1
                UNION ALL SELECT t.id, t.parent_turn_id, t.turn_sequence, t.user_input, t.end_time FROM turns t
                JOIN chain c ON t.id = c.parent_turn_id WHERE c.id != ?2 OR ?2 IS NULL
            ) SELECT c.id, c.user_input, n.natural_language_text, c.end_time FROM chain c
              JOIN narrative_outputs n ON n.turn_id = c.id WHERE c.id != ?2 OR ?2 IS NULL ORDER BY c.turn_sequence")?;
            statement.query_map(rusqlite::params![session_id, after], |row| {
                let id: String = row.get(0)?;
                let marker = canonical_marker(&id, &row.get::<_, String>(1)?, &row.get::<_, String>(2)?, &row.get::<_, String>(3)?);
                Ok((id, marker))
            })?.collect::<rusqlite::Result<Vec<_>>>()
        }).await?)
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
    Ok(canonical_marker(&id, &user_input, &narrative, &end_time))
}

fn canonical_marker(id: &str, user_input: &str, narrative: &str, end_time: &str) -> String {
    format!(
        "[NEKOS_CANONICAL_TURN id={id}] Repeated markers with this id denote the same canonical turn and must not be counted twice. Earlier candidates and audit reviews for this turn are revision-process records only. FINAL replaces those candidates; issues resolved in FINAL must not be treated as defects in later turns. Only FINAL is canonical.\nUSER:\n{user_input}\nFINAL:\n{narrative}\nEND_TIME:{end_time}"
    )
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
