use crate::components::error::Error;
use crate::components::error::Result;
use std::path::Path;

use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SceneData {
    pub version: u32,
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub character_canon: String,
    pub current_time: String,
    pub context: String,
}

use crate::contracts::state::Unchecked;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneFile<State = SceneChecked> {
    data: SceneData,
    state: State,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneChecked;
impl<State> std::ops::Deref for SceneFile<State> {
    type Target = SceneData;
    fn deref(&self) -> &SceneData {
        &self.data
    }
}
impl<State> Serialize for SceneFile<State> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        self.data.serialize(s)
    }
}
impl<'de> Deserialize<'de> for SceneFile<Unchecked> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        SceneData::deserialize(d).map(Self::new)
    }
}
impl SceneFile<Unchecked> {
    pub fn new(data: SceneData) -> Self {
        Self {
            data,
            state: Unchecked,
        }
    }
    pub fn check(self) -> Result<SceneFile<SceneChecked>> {
        self.data.validate()?;
        Ok(SceneFile {
            data: self.data,
            state: SceneChecked,
        })
    }
}
impl SceneFile<SceneChecked> {
    pub fn load(path: &Path) -> Result<Self> {
        let source = std::fs::read_to_string(path)?;
        let scene: SceneFile<Unchecked> = toml::from_str(&source)?;
        scene.check()
    }
    pub fn into_data(self) -> SceneData {
        self.data
    }
}
impl SceneData {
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

#[cfg(test)]
mod tests {
    use super::{SceneData, SceneFile};
    use crate::contracts::state::Unchecked;

    #[test]
    fn invariant_scene_has_valid_current_time_and_nonempty_context() {
        let valid = SceneData {
            version: 1,
            id: "bakery".into(),
            title: "Bakery".into(),
            character_canon: String::new(),
            current_time: "2026-09-03T12:00:00+09:00".into(),
            context: "### 时间：2026-09-03T12:00:00+09:00\n\n世界：店内很安静。".into(),
        };
        SceneFile::<Unchecked>::new(valid.clone()).check().unwrap();

        let mut invalid = valid.clone();
        invalid.current_time = "noon".into();
        assert!(SceneFile::<Unchecked>::new(invalid).check().is_err());

        let mut invalid = valid;
        invalid.context.clear();
        assert!(SceneFile::<Unchecked>::new(invalid).check().is_err());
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
