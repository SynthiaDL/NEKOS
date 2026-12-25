//! Immutable presentation data shared by a single runtime and its replay snapshots.
use super::{Error, Result, cast::Cast};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Arc,
};

#[derive(Deserialize)]
struct Backgrounds {
    spaces: BTreeMap<String, String>,
    scenes: BTreeMap<String, String>,
    backgrounds: Vec<Background>,
}
#[derive(Deserialize)]
struct Background {
    id: String,
    place: String,
    title: String,
    condition: String,
}

#[derive(Serialize)]
pub(crate) struct Image {
    id: String,
    #[serde(skip)]
    pub(super) place: String,
    title: String,
    space: String,
    condition: String,
    #[serde(skip)]
    pub(super) url: String,
}

pub struct Catalog {
    id: String,
    notice: String,
    images: Vec<Image>,
    openings: BTreeMap<String, String>,
    files: BTreeMap<String, Arc<[u8]>>,
    pub(super) cast: Arc<Cast>,
}
impl std::fmt::Debug for Catalog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Catalog")
            .field("openings", &self.openings)
            .finish_non_exhaustive()
    }
}

fn read_file(path: &Path, limit: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let meta = path.symlink_metadata()?;
    if !meta.is_file() || meta.len() > limit {
        return Err(Error::InvalidConfiguration(format!(
            "素材不是普通文件或过大 {}",
            path.display()
        )));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(Error::InvalidConfiguration(format!(
            "素材过大 {}",
            path.display()
        )));
    }
    Ok(bytes)
}

pub(super) fn decode<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    serde_json::from_slice(&read_file(path, 4 * 1024 * 1024)?)
        .map_err(|e| Error::InvalidConfiguration(format!("{}: {e}", path.display())))
}

impl Catalog {
    pub fn load(backgrounds: &Path, portraits: &Path, id: &str, notice: &str) -> Result<Arc<Self>> {
        if notice.trim().is_empty()
            || notice.len() > 16384
            || notice
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
            || id.is_empty()
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        {
            return Err(Error::InvalidConfiguration(
                "invalid content id or notice".into(),
            ));
        }
        let raw: Backgrounds = decode(backgrounds)?;
        let dir = backgrounds
            .parent()
            .ok_or_else(|| Error::InvalidConfiguration("背景目录缺失".into()))?;
        let mut files = BTreeMap::new();
        let mut images = Vec::new();
        let mut ids = BTreeSet::new();
        let mut size = 0_u64;
        for Background {
            id,
            place,
            title,
            condition,
        } in raw.backgrounds
        {
            let space = raw.spaces.get(&place).ok_or_else(|| {
                Error::InvalidConfiguration(format!("背景 {id} 缺少空间 {place}"))
            })?;
            if !id.starts_with(|c: char| c.is_ascii_lowercase())
                || id.len() > 128
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                || id == super::UNLISTED
                || id.starts_with("local-")
                || !ids.insert(id.clone())
                || [space, &title, &condition, &place]
                    .iter()
                    .any(|s| s.trim().is_empty())
            {
                return Err(Error::InvalidConfiguration(format!(
                    "背景条目无效或重复 {id}"
                )));
            }
            let file = dir.join(format!("{id}.png"));
            let bytes = read_file(&file, 32 * 1024 * 1024)?;
            size += bytes.len() as u64;
            if size > 512 * 1024 * 1024 || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                return Err(Error::InvalidConfiguration(format!(
                    "背景包过大或无效 PNG {}",
                    file.display()
                )));
            }
            let url = format!("/adv/{id}.png");
            files.insert(url.clone(), Arc::from(bytes));
            images.push(Image {
                id,
                place,
                title,
                space: space.clone(),
                condition,
                url,
            });
        }
        for (scene, id) in &raw.scenes {
            if scene.trim().is_empty() || !ids.contains(id) {
                return Err(Error::InvalidConfiguration(format!(
                    "未知开场背景 {scene} {id}"
                )));
            }
        }
        Ok(Arc::new(Self {
            id: id.into(),
            notice: notice.trim().into(),
            images,
            openings: raw.scenes,
            files,
            cast: Arc::new(Cast::<super::Unchecked>::read(portraits)?),
        }))
    }
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn notice(&self) -> &str {
        &self.notice
    }
    pub fn background(&self, url: &str) -> Option<Arc<[u8]>> {
        self.files.get(url).cloned()
    }
    pub fn portrait_layout(&self) -> &impl Serialize {
        self.cast.as_ref()
    }
    pub(in crate::components::adv) fn images(&self) -> &[Image] {
        &self.images
    }
    pub(super) fn image(&self, id: &str) -> Option<&Image> {
        self.images.iter().find(|i| i.id == id)
    }
    pub(super) fn opening(&self, scene: Option<&str>) -> Option<&str> {
        self.openings.get(scene?).map(String::as_str)
    }
    pub fn opening_background(&self, scene: Option<&str>) -> Option<&str> {
        Some(&self.image(self.opening(scene)?)?.url)
    }
}
