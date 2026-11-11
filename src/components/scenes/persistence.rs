//! Scene imports translate checked scene files into neutral storage records.
use crate::components::persistence::Result;
use crate::components::scenes::SceneFile;
use crate::contracts::persistence::{Scene, SceneRecord};
use crate::storage::Storage;

pub async fn import_scene(storage: &Storage, scene: SceneFile) -> Result<Scene> {
    let super::SceneParts {
        version: _,
        id,
        title,
        initial_time,
        context,
    } = scene.into_parts();
    storage
        .import_scene_record(SceneRecord {
            id,
            title,
            current_time: initial_time,
            context,
        })
        .await
        .map_err(Into::into)
}
