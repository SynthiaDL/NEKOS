//! Committed branch metadata; component payloads live in versioned documents.
use super::Storage;
use crate::contracts::persistence::ArchivedTurn;
use crate::storage::Result;
impl Storage {
    pub async fn history(&self, session_id: &str) -> Result<Vec<ArchivedTurn>> {
        let session = self.get_session(session_id).await?;
        self.history_from_head(session.last_turn_id, None).await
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
                    .query_map(tokio_rusqlite::rusqlite::params![last_turn,after], |row| {
                        Ok(ArchivedTurn {
                            id: row.get(0)?,
                            session_id: row.get(1)?,
                            parent_turn_id: row.get(2)?,
                            request_id: row.get(3)?,
                            turn_sequence: row.get::<_, u64>(4)?,
                            user_input: row.get(5)?,
                            end_time: row.get(6)?,
                        })
                    })?
                    .collect()
            })
            .await?)
    }
}
