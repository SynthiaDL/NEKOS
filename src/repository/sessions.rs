//! Business defaults and scene validation around the neutral session store.
use super::world_document;
use crate::components::scenes::SceneFile;
use crate::contracts::persistence::Scene;
use crate::contracts::persistence::Session;
use crate::repository::Result;
impl super::Repository<'_> {
    pub async fn create_session(
        &self,
        initial_time: &str,
        canon: &str,
        player_character: &str,
    ) -> Result<Session> {
        self.storage
            .create_session_with_documents(
                initial_time,
                canon,
                player_character,
                vec![world_document(
                    &crate::components::planning::world::WorldState::default(),
                )?],
            )
            .await
            .map_err(Into::into)
    }
    pub async fn create_session_from_scene(
        &self,
        scene_id: &str,
        player_character: &str,
    ) -> Result<Session> {
        self.storage
            .create_session_from_scene_with_documents(
                scene_id,
                player_character,
                vec![world_document(
                    &crate::components::planning::world::WorldState::default(),
                )?],
            )
            .await
            .map_err(Into::into)
    }
    pub async fn import_scene(&self, scene: SceneFile) -> Result<Scene> {
        let scene = scene.into_data();
        self.storage
            .import_scene_record(crate::contracts::persistence::SceneRecord {
                id: scene.id,
                title: scene.title,
                character_canon: scene.character_canon,
                current_time: scene.current_time,
                context: scene.context,
            })
            .await
            .map_err(Into::into)
    }
    pub async fn fork_before_validating_world(
        &self,
        session_id: &str,
        target_turn_id: &str,
    ) -> Result<Session> {
        let mut boundary = self.storage.get_session(session_id).await?;
        let history = self.storage.history(session_id).await?;
        let target = history
            .iter()
            .find(|t| t.id == target_turn_id)
            .ok_or_else(|| crate::storage::Error::TurnNotFound(target_turn_id.into()))?;
        boundary.last_turn_id.clone_from(&target.parent_turn_id);
        self.world_state(&boundary).await?;
        self.storage
            .fork_before(session_id, target_turn_id)
            .await
            .map_err(Into::into)
    }
}
