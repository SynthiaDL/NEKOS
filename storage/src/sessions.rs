//! Session creation, scene snapshots, configuration and atomic branch creation.
use super::{
    Storage,
    documents::{DocumentOwner, validate_documents, write_documents},
};
use crate::{Error, Result, SessionOwner};
use nekos_contracts::persistence::{
    Boundary, Document, ForkOrigin, SceneRecord, Session, SessionScene,
};
use std::sync::Arc;
use tokio_rusqlite::{rusqlite, rusqlite::OptionalExtension};
use uuid::Uuid;

impl Storage {
    pub async fn create_session_with_documents(
        &self,
        initial_time: &str,
        player_character: &str,
        initial_documents: Vec<Document>,
    ) -> Result<Session> {
        Ok(self
            .create_owned_session_with_documents(initial_time, player_character, initial_documents)
            .await?
            .0)
    }

    pub async fn create_owned_session_with_documents(
        &self,
        initial_time: &str,
        player_character: &str,
        initial_documents: Vec<Document>,
    ) -> Result<(Session, Arc<SessionOwner>)> {
        validate_player_character(player_character)?;
        validate_documents(&initial_documents)?;
        let id = Uuid::now_v7().to_string();
        let owner = self.own_session(&id)?;
        let values = (
            id,
            player_character.trim().to_owned(),
            initial_time.to_owned(),
        );
        let id = self
            .connection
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
                write_documents(
                    &tx,
                    DocumentOwner::SessionInitial(&values.0),
                    &initial_documents,
                )?;
                tx.commit()?;
                Ok(values.0)
            })
            .await?;
        Ok((self.get_session(&id).await?, owner))
    }

    pub async fn create_owned_session_from_scene_with_documents(
        &self,
        scene: SceneRecord,
        player_character: &str,
        initial_documents: Vec<Document>,
    ) -> Result<(Session, Arc<SessionOwner>)> {
        validate_player_character(player_character)?;
        validate_scene_record(&scene)?;
        validate_documents(&initial_documents)?;
        let id = Uuid::now_v7().to_string();
        let owner = self.own_session(&id)?;
        let values = (id, player_character.trim().to_owned(), scene);
        let id = self
            .connection
            .call(move |db| {
                let tx = db.transaction()?;
                tx.execute(
                    "INSERT INTO sessions
                     (id, player_character, initial_time, scene_id, scene_title, scene_context)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    rusqlite::params![
                        values.0,
                        values.1,
                        values.2.initial_time,
                        values.2.id,
                        values.2.title,
                        values.2.context,
                    ],
                )?;
                tx.execute(
                    "INSERT INTO session_last_turns(session_id, last_turn_id) VALUES (?1, NULL)",
                    [&values.0],
                )?;
                write_documents(
                    &tx,
                    DocumentOwner::SessionInitial(&values.0),
                    &initial_documents,
                )?;
                tx.commit()?;
                Ok(values.0)
            })
            .await?;
        Ok((self.get_session(&id).await?, owner))
    }

    pub async fn get_session(&self, id: &str) -> Result<Session> {
        let id_for_query = id.to_owned();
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
            .ok_or_else(|| Error::SessionNotFound(id.to_owned()))
    }

    pub async fn root_session_id(&self, session_id: &str) -> Result<String> {
        let query_session_id = session_id.to_owned();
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
                    [query_session_id],
                    |row| row.get(0),
                )
                .optional()
            })
            .await?
            .ok_or_else(|| Error::SessionNotFound(session_id.to_owned()))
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

    pub async fn fork_at(&self, session_id: &str, head_turn_id: Option<&str>) -> Result<Session> {
        Ok(self
            .fork_owned_at(session_id, head_turn_id, |_, _| Ok::<(), Error>(()))
            .await?
            .0)
    }

    pub async fn fork_owned_at<E: From<Error> + Send + 'static>(
        &self,
        session_id: &str,
        head_turn_id: Option<&str>,
        inherit: impl FnOnce(&Session, &crate::DerivedDocuments<'_>) -> Result<(), E> + Send + 'static,
    ) -> Result<(Session, Arc<SessionOwner>), E> {
        let source = self.get_session(session_id).await?;
        self.fork_owned_from_source(source, head_turn_id, inherit)
            .await
    }

    /// Fork from a previously captured `source_boundary`, pinning both revision and head ceiling.
    pub async fn fork_owned_at_boundary<E: From<Error> + Send + 'static>(
        &self,
        source_boundary: &Boundary,
        head_turn_id: Option<&str>,
        inherit: impl FnOnce(&Session, &crate::DerivedDocuments<'_>) -> Result<(), E> + Send + 'static,
    ) -> Result<(Session, Arc<SessionOwner>), E> {
        let mut source = self.get_session(&source_boundary.session_id).await?;
        if source.context_revision != source_boundary.context_revision {
            return Err(Error::ConcurrentTurnConflict.into());
        }
        let (initial_time, head) = match head_turn_id {
            Some(head_id) => {
                let chain = self.history_at(source_boundary).await?;
                let turn = chain
                    .into_iter()
                    .find(|turn| turn.id == head_id)
                    .ok_or_else(|| Error::TurnNotFound(head_id.to_owned()))?;
                (turn.end_time, Some(turn.id))
            }
            None => (self.session_initial_time(&source.id).await?, None),
        };
        source.last_turn_id.clone_from(&source_boundary.head);
        self.insert_fork_from_source(source, initial_time, head, inherit)
            .await
    }

    async fn fork_owned_from_source<E: From<Error> + Send + 'static>(
        &self,
        source: Session,
        head_turn_id: Option<&str>,
        inherit: impl FnOnce(&Session, &crate::DerivedDocuments<'_>) -> Result<(), E> + Send + 'static,
    ) -> Result<(Session, Arc<SessionOwner>), E> {
        let (initial_time, head) = match head_turn_id {
            Some(head_id) => {
                let chain = self
                    .history_from_head(source.last_turn_id.clone(), None)
                    .await?;
                let turn = chain
                    .into_iter()
                    .find(|turn| turn.id == head_id)
                    .ok_or_else(|| Error::TurnNotFound(head_id.to_owned()))?;
                (turn.end_time, Some(turn.id))
            }
            None => (self.session_initial_time(&source.id).await?, None),
        };
        self.insert_fork_from_source(source, initial_time, head, inherit)
            .await
    }

    async fn insert_fork_from_source<E: From<Error> + Send + 'static>(
        &self,
        source: Session,
        initial_time: String,
        head: Option<String>,
        inherit: impl FnOnce(&Session, &crate::DerivedDocuments<'_>) -> Result<(), E> + Send + 'static,
    ) -> Result<(Session, Arc<SessionOwner>), E> {
        let origin = ForkOrigin {
            session_id: source.id.clone(),
            head,
        };
        let id = Uuid::now_v7().to_string();
        let owner = self.own_session(&id)?;
        let child = Session {
            id,
            player_character: source.player_character,
            scene_id: source.scene_id,
            last_turn_id: origin.head.clone(),
            fork_origin: Some(origin),
            context_revision: 0,
        };
        self.connection
            .call_raw(move |db| -> Result<_, E> {
                let tx = db
                    .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                    .map_err(Error::from)?;
                if super::documents::read_boundary(&tx, &source.id)
                    .map_err(Error::from)?
                    .context_revision
                    != source.context_revision
                {
                    return Err(Error::ConcurrentTurnConflict.into());
                }
                insert_fork(&tx, &child, &initial_time).map_err(Error::from)?;
                inherit(&child, &crate::DerivedDocuments(&tx))?;
                tx.commit().map_err(Error::from)?;
                Ok((child, owner))
            })
            .await
            .map_err(Error::from)?
    }

    pub async fn fork_before(&self, session_id: &str, target_turn_id: &str) -> Result<Session> {
        let source = self.get_session(session_id).await?;
        let chain = self
            .history_from_head(source.last_turn_id.clone(), None)
            .await?;
        let target_index = chain
            .iter()
            .position(|turn| turn.id == target_turn_id)
            .ok_or_else(|| Error::TurnNotFound(target_turn_id.to_owned()))?;
        let (initial_time, head) = match target_index
            .checked_sub(1)
            .and_then(|index| chain.get(index))
        {
            Some(turn) => (turn.end_time.clone(), Some(turn.id.clone())),
            None => (self.session_initial_time(&source.id).await?, None),
        };
        Ok(self
            .insert_fork_from_source(source, initial_time, head, |_, _| Ok::<(), Error>(()))
            .await?
            .0)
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

    pub async fn session_scene(&self, session_id: &str) -> Result<Option<SessionScene>> {
        let query_id = session_id.to_owned();
        let row = self
            .connection
            .call(move |db| {
                db.query_row(
                    "SELECT scene_id, scene_title, scene_context FROM sessions WHERE id = ?1",
                    [query_id],
                    |row| {
                        Ok((
                            row.get::<_, Option<String>>(0)?,
                            row.get::<_, Option<String>>(1)?,
                            row.get::<_, Option<String>>(2)?,
                        ))
                    },
                )
                .optional()
            })
            .await?
            .ok_or_else(|| Error::SessionNotFound(session_id.to_owned()))?;
        match row {
            (Some(id), Some(title), Some(context)) => Ok(Some(SessionScene { id, title, context })),
            (None, None, None) => Ok(None),
            _ => Err(Error::InvalidStoredDocument(format!(
                "session {session_id} has incomplete scene snapshot columns"
            ))),
        }
    }

    pub async fn session_initial_time(&self, session_id: &str) -> Result<String> {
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

fn insert_fork(
    tx: &rusqlite::Transaction<'_>,
    child: &Session,
    initial_time: &str,
) -> rusqlite::Result<()> {
    let (parent, head) = ForkOrigin::encode(child.fork_origin.as_ref());
    let parent = parent.ok_or(rusqlite::Error::InvalidQuery)?;
    tx.execute(
        "INSERT INTO sessions
         (id, player_character, initial_time, scene_id, scene_title, scene_context,
          parent_session_id, parent_session_last_turn_id)
         SELECT ?1, ?2, ?3, scene_id, scene_title, scene_context, ?4, ?5
         FROM sessions WHERE id = ?4",
        rusqlite::params![child.id, child.player_character, initial_time, parent, head],
    )?;
    tx.execute(
        "INSERT INTO session_last_turns(session_id, last_turn_id) VALUES (?1, ?2)",
        rusqlite::params![child.id, head],
    )?;
    tx.execute(
        "INSERT INTO initial_documents(session_id, kind, version, payload_json)
         SELECT ?1, kind, version, payload_json FROM initial_documents WHERE session_id = ?2",
        rusqlite::params![child.id, parent],
    )?;
    Ok(())
}

fn validate_player_character(player_character: &str) -> Result<()> {
    if player_character.trim().is_empty() {
        Err(Error::InvalidPlayerCharacter)
    } else {
        Ok(())
    }
}

fn validate_scene_record(scene: &SceneRecord) -> Result<()> {
    if scene.id.trim().is_empty() || scene.title.trim().is_empty() {
        return Err(Error::InvalidSceneSnapshot(
            "scene id and title must not be empty".into(),
        ));
    }
    if scene.initial_time.trim().is_empty() {
        return Err(Error::InvalidSceneSnapshot(
            "scene initial_time must not be empty".into(),
        ));
    }
    Ok(())
}

fn session_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Session> {
    Ok(Session {
        id: row.get(0)?,
        player_character: row.get(1)?,
        scene_id: row.get(2)?,
        fork_origin: ForkOrigin::decode(row.get(3)?, row.get(4)?).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(e))
        })?,
        last_turn_id: row.get(5)?,
        context_revision: row.get::<_, u64>(6)?,
    })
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
    async fn fork_owned_uses_pinned_head_instead_of_latest_session_head() {
        let storage = Storage::open_in_memory().await.unwrap();
        let session = storage
            .create_session_with_documents("2026-09-03T12:00:00+09:00", "嘉祥", vec![])
            .await
            .unwrap();
        commit_turn(&storage, &session.id, "turn-1", 1, "2026-09-03T12:10:00+09:00").await;

        let pinned_source = storage.get_session(&session.id).await.unwrap();
        let pinned_boundary = pinned_source.boundary();

        // Advance the session head after capturing the source boundary.
        commit_turn(&storage, &session.id, "turn-2", 2, "2026-09-03T12:20:00+09:00").await;

        // Forking from the captured source must NOT re-fetch the newer latest head `turn-2`.
        assert!(matches!(
            storage
                .fork_owned_from_source(pinned_source.clone(), Some("turn-2"), |_, _| Ok::<(), Error>(()))
                .await,
            Err(Error::TurnNotFound(id)) if id == "turn-2"
        ));
        assert!(matches!(
            storage
                .fork_owned_at_boundary(&pinned_boundary, Some("turn-2"), |_, _| Ok::<(), Error>(()))
                .await,
            Err(Error::TurnNotFound(id)) if id == "turn-2"
        ));

        // Forking at `turn-1` within the pinned head succeeds and preserves `turn-1`'s end_time.
        let (forked_from_source, _) = storage
            .fork_owned_from_source(pinned_source, Some("turn-1"), |_, _| Ok::<(), Error>(()))
            .await
            .unwrap();
        assert_eq!(forked_from_source.last_turn_id.as_deref(), Some("turn-1"));
        assert_eq!(
            storage
                .session_initial_time(&forked_from_source.id)
                .await
                .unwrap(),
            "2026-09-03T12:10:00+09:00"
        );

        let (forked_from_boundary, _) = storage
            .fork_owned_at_boundary(&pinned_boundary, Some("turn-1"), |_, _| Ok::<(), Error>(()))
            .await
            .unwrap();
        assert_eq!(forked_from_boundary.last_turn_id.as_deref(), Some("turn-1"));

        // Sibling branch turns are never visible to `fork_owned_at` on the parent session.
        commit_turn(
            &storage,
            &forked_from_source.id,
            "turn-sibling",
            2,
            "2026-09-03T12:25:00+09:00",
        )
        .await;
        assert!(matches!(
            storage
                .fork_owned_at(&session.id, Some("turn-sibling"), |_, _| Ok::<(), Error>(()))
                .await,
            Err(Error::TurnNotFound(id)) if id == "turn-sibling"
        ));

        // Changing player_character invalidates the stale captured boundary revision.
        storage.set_player_character(&session.id, "时雨").await.unwrap();
        assert!(matches!(
            storage
                .fork_owned_at_boundary(&pinned_boundary, Some("turn-1"), |_, _| Ok::<(), Error>(()))
                .await,
            Err(Error::ConcurrentTurnConflict)
        ));
    }
}
