use crate::components::error::Error;
use crate::components::error::Result;
use std::path::Path;

use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use nekos_contracts::state::Unchecked;

/// A scene can only be read or consumed after its wire data has been checked.
///
/// ```compile_fail
/// use nekos::components::scenes::SceneFile;
/// use nekos_contracts::state::Unchecked;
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
    initial_time: String,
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
            initial_time: String,
            context: String,
        }
        let w = Wire::deserialize(d)?;
        Ok(Self::new(
            w.version,
            w.id,
            w.title,
            w.initial_time,
            w.context,
        ))
    }
}
impl SceneFile<Unchecked> {
    pub fn new(
        version: u32,
        id: String,
        title: String,
        initial_time: String,
        context: String,
    ) -> Self {
        Self {
            version,
            id,
            title,
            initial_time,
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
            initial_time: self.initial_time,
            context: self.context,
            state: SceneChecked,
        })
    }
    fn validate(&self) -> Result<()> {
        if self.version != 2 {
            return Err(Error::InvalidScene(format!(
                "unsupported version {}; expected 2",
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
        if self.initial_time.trim() != self.initial_time {
            return Err(Error::InvalidScene(
                "scene initial_time must not have surrounding whitespace".into(),
            ));
        }
        OffsetDateTime::parse(&self.initial_time, &Rfc3339)
            .map_err(|error| Error::InvalidScene(error.to_string()))?;
        if let Some(header_time) = self
            .context
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .and_then(|line| line.strip_prefix("### 时间："))
            && header_time.trim() != self.initial_time
        {
            return Err(Error::InvalidScene(format!(
                "scene context time header {:?} does not match initial_time {:?}",
                header_time.trim(),
                self.initial_time
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneParts {
    pub version: u32,
    pub id: String,
    pub title: String,
    pub initial_time: String,
    pub context: String,
}

impl SceneFile<SceneChecked> {
    pub fn load(path: &Path) -> Result<Self> {
        let source = std::fs::read_to_string(path)?;
        let scene: SceneFile<Unchecked> = toml::from_str(&source)?;
        scene.check()
    }
    pub fn into_parts(self) -> SceneParts {
        SceneParts {
            version: self.version,
            id: self.id,
            title: self.title,
            initial_time: self.initial_time,
            context: self.context,
        }
    }
}

#[cfg(test)]
#[path = "scenes_tests.rs"]
mod tests;
