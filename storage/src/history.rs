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
mod tests {
    use super::*;
    use nekos_contracts::persistence::{AttemptKind, CheckedGenerationAttempt, CommitBatch};

    async fn commit_turn(
        storage: &Storage,
        session_id: &str,
        turn_id: &str,
        turn_sequence: u64,
        end_time: &str,
    ) {
        let expected = storage.boundary(session_id).await.unwrap();
        let attempt_id = format!("attempt-{turn_id}");
        let request_id = format!("req-{turn_id}");
        storage
            .start_attempt(CheckedGenerationAttempt::running(
                attempt_id.clone(),
                session_id.to_owned(),
                request_id.clone(),
                expected.head.clone(),
                AttemptKind::Turn,
            ))
            .await
            .unwrap();
        storage
            .commit_batch(CommitBatch {
                expected,
                turn_id: turn_id.to_owned(),
                request_id,
                turn_sequence,
                user_input: format!("input-{turn_id}"),
                end_time: end_time.to_owned(),
                usage: vec![],
                attempt_id,
                documents: vec![],
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn history_at_pins_to_captured_boundary_and_enforces_branch_isolation() {
        let storage = Storage::open_in_memory().await.unwrap();
        let session = storage
            .create_session_with_documents("2026-09-03T12:00:00+09:00", "嘉祥", vec![])
            .await
            .unwrap();
        let empty_boundary = session.boundary();

        commit_turn(&storage, &session.id, "turn-1", 1, "2026-09-03T12:10:00+09:00").await;
        let turn1_boundary = storage.boundary(&session.id).await.unwrap();

        commit_turn(&storage, &session.id, "turn-2", 2, "2026-09-03T12:20:00+09:00").await;
        let turn2_boundary = storage.boundary(&session.id).await.unwrap();

        assert!(storage.history_at(&empty_boundary).await.unwrap().is_empty());
        let at_turn1 = storage.history_at(&turn1_boundary).await.unwrap();
        assert_eq!(at_turn1.len(), 1);
        assert_eq!(at_turn1[0].id, "turn-1");
        let at_turn2 = storage.history_at(&turn2_boundary).await.unwrap();
        assert_eq!(at_turn2.len(), 2);
        assert_eq!(at_turn2[1].id, "turn-2");

        let sibling = storage
            .fork_at(&session.id, Some("turn-1"))
            .await
            .unwrap();
        commit_turn(&storage, &sibling.id, "turn-sibling", 2, "2026-09-03T12:25:00+09:00").await;
        let sibling_on_parent = Boundary {
            session_id: session.id.clone(),
            head: Some("turn-sibling".into()),
            context_revision: turn2_boundary.context_revision,
        };
        assert!(matches!(
            storage.history_at(&sibling_on_parent).await,
            Err(Error::TurnNotFound(id)) if id == "turn-sibling"
        ));

        let missing_session = Boundary {
            session_id: "missing-session".into(),
            head: None,
            context_revision: 0,
        };
        assert!(matches!(
            storage.history_at(&missing_session).await,
            Err(Error::SessionNotFound(id)) if id == "missing-session"
        ));
    }
}
