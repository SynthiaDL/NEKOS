use crate::components::error::Error;
use crate::components::error::Result;
use std::path::Path;

use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use crate::contracts::state::Unchecked;

/// A scene can only be read or consumed after its wire data has been checked.
///
/// ```compile_fail
/// use nekos::components::scenes::SceneFile;
/// use nekos::contracts::state::Unchecked;
/// let scene: SceneFile<Unchecked> = toml::from_str("").unwrap();
/// scene.context();
/// ```
/// ```compile_fail
/// use nekos::components::scenes::SceneFile;
/// let scene: SceneFile = toml::from_str("").unwrap();
/// ```
/// ```compile_fail
/// use nekos::components::scenes::SceneFile;
/// fn change(scene: &SceneFile) { scene.context().clear(); }
/// ```
#[derive(Debug, Clone, Serialize, PartialEq, Eq, accessory::Accessors)]
#[serde(deny_unknown_fields)]
#[access(get, bounds(State: CheckedSceneState))]
pub struct SceneFile<State = SceneChecked> {
    version: u32,
    id: String,
    title: String,
    character_canon: String,
    current_time: String,
    context: String,
    #[serde(skip)]
    #[access(skip)]
    state: State,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneChecked;
mod sealed {
    pub trait CheckedSceneState {}
    impl CheckedSceneState for super::SceneChecked {}
}
pub trait CheckedSceneState: sealed::CheckedSceneState {}
impl CheckedSceneState for SceneChecked {}
impl<'de> Deserialize<'de> for SceneFile<Unchecked> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            version: u32,
            id: String,
            title: String,
            #[serde(default)]
            character_canon: String,
            current_time: String,
            context: String,
        }
        let w = Wire::deserialize(d)?;
        Ok(Self::new(
            w.version,
            w.id,
            w.title,
            w.character_canon,
            w.current_time,
            w.context,
        ))
    }
}
impl SceneFile<Unchecked> {
    pub fn new(
        version: u32,
        id: String,
        title: String,
        character_canon: String,
        current_time: String,
        context: String,
    ) -> Self {
        Self {
            version,
            id,
            title,
            character_canon,
            current_time,
            context,
            state: Unchecked,
        }
    }
    pub fn check(self) -> Result<SceneFile<SceneChecked>> {
        self.validate()?;
        Ok(SceneFile {
            version: self.version,
            id: self.id,
            title: self.title,
            character_canon: self.character_canon,
            current_time: self.current_time,
            context: self.context,
            state: SceneChecked,
        })
    }
    fn validate(&self) -> Result<()> {
        if self.version != 1 {
            return Err(Error::InvalidScene(format!(
                "unsupported version {}; expected 1",
                self.version
            )));
        }
        if self.id.trim().is_empty() || self.title.trim().is_empty() {
            return Err(Error::InvalidScene(
                "scene id and title must not be empty".into(),
            ));
        }
        if self.context.trim().is_empty() {
            return Err(Error::InvalidScene(
                "scene context must not be empty".into(),
            ));
        }
        OffsetDateTime::parse(&self.current_time, &Rfc3339)
            .map_err(|error| Error::InvalidScene(error.to_string()))?;
        Ok(())
    }
}

impl SceneFile<SceneChecked> {
    pub fn load(path: &Path) -> Result<Self> {
        let source = std::fs::read_to_string(path)?;
        let scene: SceneFile<Unchecked> = toml::from_str(&source)?;
        scene.check()
    }
    pub fn into_parts(self) -> (u32, String, String, String, String, String) {
        (
            self.version,
            self.id,
            self.title,
            self.character_canon,
            self.current_time,
            self.context,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::SceneFile;
    use crate::contracts::state::Unchecked;

    #[test]
    fn invariant_scene_has_valid_current_time_and_nonempty_context() {
        let valid = SceneFile::<Unchecked> {
            state: Unchecked,
            version: 1,
            id: "bakery".into(),
            title: "Bakery".into(),
            character_canon: String::new(),
            current_time: "2026-09-03T12:00:00+09:00".into(),
            context: "### 时间：2026-09-03T12:00:00+09:00\n\n世界：店内很安静。".into(),
        };
        valid.clone().check().unwrap();

        let mut invalid = valid.clone();
        invalid.current_time = "noon".into();
        assert!(invalid.check().is_err());

        let mut invalid = valid;
        invalid.context.clear();
        assert!(invalid.check().is_err());
    }

    #[test]
    fn scene_wire_preserves_default_canon_and_rejects_unknown_fields() {
        let wire = serde_json::json!({
            "version": 1, "id": "scene", "title": "Scene",
            "current_time": "2026-10-01T12:00:00Z", "context": "room"
        });
        let checked = serde_json::from_value::<SceneFile<Unchecked>>(wire.clone())
            .unwrap()
            .check()
            .unwrap();
        assert!(checked.character_canon().is_empty());
        let mut expected = wire.clone();
        expected["character_canon"] = serde_json::json!("");
        assert_eq!(serde_json::to_value(&checked).unwrap(), expected);
        assert_eq!(checked.into_parts().1, "scene");
        let mut unknown = wire;
        unknown["unexpected"] = serde_json::json!(true);
        assert!(serde_json::from_value::<SceneFile<Unchecked>>(unknown).is_err());
    }

    #[test]
    fn invariant_bundled_example_scene_has_supported_complete_schema() {
        let scene: SceneFile<Unchecked> = toml::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/scenes/eval-small-group-splitting.toml"
        )))
        .unwrap();
        scene.check().unwrap();
    }
}
