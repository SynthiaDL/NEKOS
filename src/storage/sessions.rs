//! Scene imports, session configuration and atomic branch creation.
use super::Storage;
use super::migrations::table_has_column;
use crate::Error;
use crate::Result;
use crate::runtime_types::{Scene, Session};
use crate::scene_file::SceneFile;
use tokio_rusqlite::rusqlite;
use tokio_rusqlite::rusqlite::OptionalExtension;
use uuid::Uuid;

impl Storage {
    pub async fn create_session(
        &self,
        initial_time: &str,
        canon: &str,
        player_character: &str,
    ) -> Result<Session> {
        validate_player_character(player_character)?;
        let activity_json = serde_json::to_string(&crate::world::WorldState::default())?;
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
                tx.execute("INSERT INTO activity_initial_states(session_id, state_json) VALUES (?1, ?2)",
                    rusqlite::params![values.0, activity_json])?;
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
        let activity_json = serde_json::to_string(&crate::world::WorldState::default())?;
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
                tx.execute("INSERT INTO activity_initial_states(session_id, state_json) VALUES (?1, ?2)",
                    rusqlite::params![values.0, activity_json])?;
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

    pub async fn fork_before_with_world(
        &self,
        session_id: &str,
        target_turn_id: &str,
    ) -> Result<Session> {
        let mut boundary = self.get_session(session_id).await?;
        let history = self.history(session_id).await?;
        let target = history
            .iter()
            .find(|t| t.id == target_turn_id)
            .ok_or_else(|| Error::TurnNotFound(target_turn_id.into()))?;
        boundary.last_turn_id.clone_from(&target.parent_turn_id);
        self.world_state(&boundary).await?;
        self.fork_before(session_id, target_turn_id).await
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
                // For an empty fork inherit the source's initial state, never its future.
                tx.execute("INSERT INTO activity_initial_states(session_id, state_json)
                    SELECT ?1, state_json FROM activity_initial_states WHERE session_id = ?2",
                    rusqlite::params![values.0, values.4])?;
                tx.commit()?;
                Ok(())
            })
            .await?;
        self.get_session(&id).await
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

    pub(super) async fn character_canon(&self, session_id: &str) -> Result<String> {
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

    pub(super) async fn scene_context(&self, scene_id: &str) -> Result<String> {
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

    pub(super) async fn session_initial_time(&self, session_id: &str) -> Result<String> {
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
