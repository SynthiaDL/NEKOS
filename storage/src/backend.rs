//! Infrastructure-only native handles and explicit prefix caches.
use super::Storage;
use crate::Result;
use nekos_contracts::backend::{BackendConversation, PrefixCache};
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

#[cfg(test)]
mod tests {
    use super::*;
    use nekos_contracts::backend::{Authority, ConversationState};

    #[tokio::test]
    async fn backend_conversation_and_tagged_prefix_cache_round_trip() {
        let storage = Storage::open_in_memory().await.unwrap();
        let conversation = BackendConversation {
            owner_id: "owner-1".into(),
            key: "scope-1".into(),
            backend: "claude-cli".into(),
            model: "sonnet".into(),
            authority: Authority {
                session_id: "session-1".into(),
                lane: "writer".into(),
                context_revision: 3,
                parent_turn_id: Some("turn-2".into()),
                attempt_id: Some("attempt-1".into()),
                request_id: "req-1".into(),
                committed_turn_ids: vec!["turn-1".into(), "turn-2".into()],
            },
            invocation_id: "inv-1".into(),
            fingerprint: "fp-1".into(),
            backend_identity: "id-1".into(),
            handle: Some("handle-1".into()),
            state: ConversationState::Pending,
            anchor_entry_id: Some("entry-1".into()),
            synced_entry_ids: vec!["entry-1".into(), "entry-2".into()],
            history_count: 2,
            history_digest: "digest-1".into(),
            calls: 4,
            compaction_generation: 1,
            last_input_tokens: Some(42_000),
            last_used_at: Some(1_764_640_000),
        };
        storage
            .save_backend_conversation(conversation.clone())
            .await
            .unwrap();
        let loaded = storage
            .backend_conversation("scope-1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(loaded.anchor_entry_id, conversation.anchor_entry_id);
        assert_eq!(loaded.synced_entry_ids, conversation.synced_entry_ids);
        assert_eq!(
            loaded.compaction_generation,
            conversation.compaction_generation
        );
        assert_eq!(loaded.last_used_at, conversation.last_used_at);
        assert_eq!(
            storage
                .backend_conversations_for_attempt("attempt-1")
                .await
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            storage
                .backend_conversations_for_session("session-1")
                .await
                .unwrap()
                .len(),
            1
        );

        let implicit = PrefixCache::ImplicitAnchor {
            anchor_entry_id: Some("entry-1".into()),
            active_turns: 3,
            compaction_generation: 2,
            last_input_tokens: Some(15_000),
            last_used_at: Some(1_764_640_000),
        };
        storage
            .save_backend_prefix_cache("implicit-key", &implicit)
            .await
            .unwrap();
        assert_eq!(
            storage
                .backend_prefix_cache("implicit-key")
                .await
                .unwrap()
                .unwrap(),
            implicit
        );

        let explicit = PrefixCache::ExplicitRemote {
            name: "cachedContents/abc".into(),
            expires_at: "2026-12-02T02:00:00Z".into(),
            cached_tokens: 10_000,
            anchor_entry_id: None,
            synced_entry_ids: vec!["entry-1".into()],
            message_count: 2,
            digest: "digest-2".into(),
            compaction_generation: 0,
            last_input_tokens: None,
        };
        storage
            .save_backend_prefix_cache("explicit-key", &explicit)
            .await
            .unwrap();
        assert_eq!(
            storage
                .backend_prefix_cache("explicit-key")
                .await
                .unwrap()
                .unwrap(),
            explicit
        );
    }
}
