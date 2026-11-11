//! Infrastructure-only native handles and explicit prefix caches.
use super::Storage;
use crate::contracts::backend::{BackendConversation, PrefixCache};
use crate::storage::Result;
use tokio_rusqlite::rusqlite::{OptionalExtension, params};
impl Storage {
    pub async fn backend_conversation(&self, key: &str) -> Result<Option<BackendConversation>> {
        let key = key.to_owned();
        let raw: Option<String> = self
            .connection
            .call(move |db| {
                db.query_row(
                    "SELECT record_json FROM backend_conversations WHERE scope_key=?1",
                    [key],
                    |r| r.get(0),
                )
                .optional()
            })
            .await?;
        raw.map(|s| serde_json::from_str(&s))
            .transpose()
            .map_err(Into::into)
    }
    pub async fn save_backend_conversation(&self, r: BackendConversation) -> Result<()> {
        let raw = serde_json::to_string(&r)?;
        self.connection
            .call(move |db| {
                db.execute(
                    "INSERT INTO backend_conversations
                     (scope_key, backend, model, session_id, lane, state, attempt_id, record_json)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                     ON CONFLICT(scope_key) DO UPDATE SET
                         state = excluded.state,
                         attempt_id = excluded.attempt_id,
                         record_json = excluded.record_json,
                         updated_at = unixepoch()",
                    params![
                        r.key,
                        r.backend,
                        r.model,
                        r.authority.session_id,
                        r.authority.lane,
                        r.state.as_str(),
                        r.authority.attempt_id,
                        raw
                    ],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn backend_conversations_for_attempt(
        &self,
        attempt: &str,
    ) -> Result<Vec<BackendConversation>> {
        let attempt = attempt.to_owned();
        let rows: Vec<String> = self
            .connection
            .call(move |db| {
                let mut s = db.prepare(
                    "SELECT record_json
                     FROM backend_conversations
                     WHERE attempt_id = ?1 AND state IN ('in_flight', 'pending')",
                )?;
                s.query_map([attempt], |r| r.get(0))?.collect()
            })
            .await?;
        rows.iter()
            .map(|r| serde_json::from_str(r).map_err(Into::into))
            .collect()
    }

    pub async fn backend_prefix_cache(&self, key: &str) -> Result<Option<PrefixCache>> {
        let key = key.to_owned();
        let row: Option<String> = self
            .connection
            .call(move |db| {
                db.query_row(
                    "SELECT record_json FROM backend_prefix_caches WHERE scope_key = ?1",
                    [key],
                    |r| r.get(0),
                )
                .optional()
            })
            .await?;
        row.map(|r| serde_json::from_str(&r))
            .transpose()
            .map_err(Into::into)
    }

    pub async fn save_backend_prefix_cache(&self, key: &str, r: &PrefixCache) -> Result<()> {
        let key = key.to_owned();
        let raw = serde_json::to_string(r)?;
        self.connection
            .call(move |db| {
                db.execute(
                    "INSERT INTO backend_prefix_caches(scope_key, record_json)
                     VALUES (?1, ?2)
                     ON CONFLICT(scope_key) DO UPDATE SET record_json = excluded.record_json",
                    params![key, raw],
                )?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    pub async fn backend_conversations_for_session(
        &self,
        session: &str,
    ) -> Result<Vec<BackendConversation>> {
        let session = session.to_owned();
        let rows: Vec<String> = self
            .connection
            .call(move |db| {
                let mut q = db.prepare(
                    "SELECT record_json
                     FROM backend_conversations
                     WHERE session_id = ?1
                     ORDER BY lane, scope_key",
                )?;
                q.query_map([session], |r| r.get(0))?.collect()
            })
            .await?;
        rows.iter()
            .map(|r| serde_json::from_str(r).map_err(Into::into))
            .collect()
    }
}
