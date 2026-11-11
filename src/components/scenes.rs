pub mod persistence;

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
mod tests {
    use super::SceneFile;
    use crate::contracts::state::Unchecked;

    #[test]
    fn invariant_scene_has_valid_initial_time_and_nonempty_context() {
        let valid = SceneFile::<Unchecked> {
            state: Unchecked,
            version: 2,
            id: "bakery".into(),
            title: "Bakery".into(),
            initial_time: "2026-09-03T12:00:00+09:00".into(),
            context: "### 时间：2026-09-03T12:00:00+09:00\n\n世界：店内很安静。".into(),
        };
        valid.clone().check().unwrap();

        let mut old_version = valid.clone();
        old_version.version = 1;
        assert!(old_version.check().is_err());

        let mut invalid = valid.clone();
        invalid.initial_time = "noon".into();
        assert!(invalid.check().is_err());

        let mut padded_time = valid.clone();
        padded_time.initial_time = " 2026-09-03T12:00:00+09:00 ".into();
        assert!(padded_time.check().is_err());

        let mut mismatched_header = valid.clone();
        mismatched_header.context =
            "### 时间：2026-09-03T13:00:00+09:00\n\n世界：店内很安静。".into();
        assert!(mismatched_header.check().is_err());

        let mut blank_line_before_mismatched_header = valid.clone();
        blank_line_before_mismatched_header.context =
            "\n  \n### 时间：2026-09-03T13:00:00+09:00\n\n世界：店内很安静。".into();
        assert!(blank_line_before_mismatched_header.check().is_err());

        let mut invalid = valid;
        invalid.context.clear();
        assert!(invalid.check().is_err());
    }

    #[test]
    fn scene_wire_roundtrips_and_rejects_removed_and_unknown_fields() {
        let wire = serde_json::json!({
            "version": 2, "id": "scene", "title": "Scene",
            "initial_time": "2026-10-01T12:00:00Z", "context": "room"
        });
        let checked = serde_json::from_value::<SceneFile<Unchecked>>(wire.clone())
            .unwrap()
            .check()
            .unwrap();
        assert_eq!(serde_json::to_value(&checked).unwrap(), wire);
        assert_eq!(checked.into_parts().id, "scene");
        let mut legacy_time = wire.clone();
        legacy_time.as_object_mut().unwrap().remove("initial_time");
        legacy_time["current_time"] = serde_json::json!("2026-10-01T12:00:00Z");
        assert!(serde_json::from_value::<SceneFile<Unchecked>>(legacy_time).is_err());
        let mut removed = wire.clone();
        removed["character_canon"] = serde_json::json!("old facts");
        assert!(serde_json::from_value::<SceneFile<Unchecked>>(removed).is_err());
        let mut unknown = wire;
        unknown["unexpected"] = serde_json::json!(true);
        assert!(serde_json::from_value::<SceneFile<Unchecked>>(unknown).is_err());
    }

    #[test]
    fn invariant_all_bundled_scenes_have_supported_complete_schema() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scenes");
        let mut paths: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("toml"))
            .collect();
        paths.sort();
        assert_eq!(paths.len(), 16, "expected all 16 bundled scene files");
        let mut ids = std::collections::BTreeSet::new();
        for path in paths {
            let checked = SceneFile::load(&path)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            assert!(
                ids.insert(checked.id().to_owned()),
                "duplicate bundled scene id {}",
                checked.id()
            );
        }
    }
}
