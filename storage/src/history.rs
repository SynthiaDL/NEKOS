//! Committed branch metadata; component payloads live in versioned documents.
use super::{Storage, commit::turn_from_row};
use crate::{Error, Result};
use nekos_contracts::persistence::{ArchivedTurn, Boundary};
use tokio_rusqlite::{rusqlite, rusqlite::OptionalExtension};

enum HistoryLookup {
    MissingSession,
    Invisible,
    Visible(Vec<ArchivedTurn>),
}

impl Storage {
    pub async fn history(&self, session_id: &str) -> Result<Vec<ArchivedTurn>> {
        let session = self.get_session(session_id).await?;
        self.history_from_head(session.last_turn_id, None).await
    }

    /// Return the committed turn chain pinned to `boundary`, rejecting heads outside the branch.
    pub async fn history_at(&self, boundary: &Boundary) -> Result<Vec<ArchivedTurn>> {
        let query_boundary = boundary.clone();
        let raw = self
            .connection
            .call(move |db| {
                let Some(head): Option<Option<String>> = db
                    .query_row(
                        "SELECT last_turn_id FROM session_last_turns WHERE session_id = ?1",
                        [&query_boundary.session_id],
                        |r| r.get(0),
                    )
                    .optional()?
                else {
                    return Ok(HistoryLookup::MissingSession);
                };
                let Some(at) = &query_boundary.head else {
                    return Ok(HistoryLookup::Visible(Vec::new()));
                };
                if query_boundary.head != head {
                    let visible: bool = db.query_row(
                        "WITH RECURSIVE suffix(id, parent_turn_id) AS (
                            SELECT id, parent_turn_id FROM turns WHERE id = ?1
                            UNION ALL
                            SELECT t.id, t.parent_turn_id
                            FROM turns t
                            JOIN suffix s ON t.id = s.parent_turn_id
                            WHERE s.id != ?2
                        )
                        SELECT EXISTS(SELECT 1 FROM suffix WHERE id = ?2)",
                        rusqlite::params![head, at],
                        |r| r.get(0),
                    )?;
                    if !visible {
                        return Ok(HistoryLookup::Invisible);
                    }
                }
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
                let turns = statement
                    .query_map([at], turn_from_row)?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(HistoryLookup::Visible(turns))
            })
            .await?;
        match raw {
            HistoryLookup::MissingSession => {
                Err(Error::SessionNotFound(boundary.session_id.clone()))
            }
            HistoryLookup::Invisible => Err(Error::TurnNotFound(
                boundary.head.clone().unwrap_or_default(),
            )),
            HistoryLookup::Visible(turns) => Ok(turns),
        }
    }

    pub async fn history_from_head(
        &self,
        head: Option<String>,
        after: Option<String>,
    ) -> Result<Vec<ArchivedTurn>> {
        let Some(last_turn) = head else {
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
                        WHERE c.id != ?2 OR ?2 IS NULL
                     )
                     SELECT id, session_id, parent_turn_id, request_id, turn_sequence, user_input, end_time
                     FROM chain WHERE id != ?2 OR ?2 IS NULL ORDER BY turn_sequence",
                )?;
                statement
                    .query_map(rusqlite::params![last_turn, after], turn_from_row)?
                    .collect()
            })
            .await?)
    }
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod tests;
