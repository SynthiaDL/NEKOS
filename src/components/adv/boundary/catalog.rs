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
    reference: Option<String>,
    view: Option<String>,
}

pub(crate) struct Image {
    id: String,
    title: String,
    condition: String,
    pub(super) camera: Arc<Camera>,
    pub(super) url: String,
}

// One camera per original image. Every lighting/weather variant shares
// these immutable fields, including after a branch has been reloaded.
#[derive(Debug)]
pub(super) struct Camera {
    pub(super) site: String,
    pub(super) base: String,
    pub(super) space: String,
    pub(super) view: Option<String>,
}

impl Camera {
    pub(super) fn entry<'a>(
        &'a self,
        id: &'a str,
        title: &'a str,
        condition: &'a str,
        discover: bool,
    ) -> impl Serialize + 'a {
        #[derive(Serialize)]
        struct Entry<'a> {
            id: &'a str,
            title: &'a str,
            condition: &'a str,
            space: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            site: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            base: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            view: Option<&'a str>,
        }
        Entry {
            id,
            title,
            condition,
            space: &self.space,
            site: discover.then_some(&self.site),
            base: discover.then_some(&self.base),
            view: self.view.as_deref().filter(|_| discover),
        }
    }
}

fn cameras(raw: &Backgrounds) -> Result<BTreeMap<&str, Arc<Camera>>> {
    let mut ids = BTreeSet::new();
    let mut cameras = BTreeMap::new();
    for item in &raw.backgrounds {
        let id = &item.id;
        if !id.starts_with(|c: char| c.is_ascii_lowercase())
            || id.len() > 128
            || !id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || id == super::UNLISTED
            || id.starts_with("local-")
            || !ids.insert(id)
            || [&item.place, &item.title, &item.condition]
                .iter()
                .any(|s| s.trim().is_empty())
            || item.place.starts_with("local-")
            || item
                .view
                .as_ref()
                .is_some_and(|v| v.trim().is_empty() || item.reference.is_some())
        {
            return Err(Error::InvalidConfiguration(format!(
                "背景条目无效或重复 {}",
                item.id
            )));
        }
        if item.reference.is_none() {
            let space = raw
                .spaces
                .get(&item.place)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    Error::InvalidConfiguration(format!("背景 {} 缺少空间 {}", item.id, item.place))
                })?;
            cameras.insert(
                item.id.as_str(),
                Arc::new(Camera {
                    site: item.place.clone(),
                    base: item.id.clone(),
                    space: space.clone(),
                    view: item.view.clone(),
                }),
            );
        }
    }
    // The manifest, like packaging, allows only a direct reference to
    // a root camera in the same space, independent of declaration order.
    for item in &raw.backgrounds {
        if let Some(base) = &item.reference {
            let camera = cameras
                .get(base.as_str())
                .filter(|c| c.site == item.place && c.base == *base)
                .ok_or_else(|| {
                    Error::InvalidConfiguration(format!(
                        "背景 {} 未引用同一地点的原始底图",
                        item.id
                    ))
                })?;
            cameras.insert(&item.id, camera.clone());
        }
    }
    Ok(cameras)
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
        let cameras = cameras(&raw)?;
        let mut size = 0_u64;
        for Background {
            id,
            title,
            condition,
            ..
        } in &raw.backgrounds
        {
            let camera = &cameras[id.as_str()];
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
                id: id.clone(),
                title: title.clone(),
                camera: camera.clone(),
                condition: condition.clone(),
                url,
            });
        }
        for (scene, id) in &raw.scenes {
            if scene.trim().is_empty() || !cameras.contains_key(id.as_str()) {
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
    pub(in crate::components::adv) fn selection(&self, discover: bool) -> impl Serialize + '_ {
        self.images
            .iter()
            .map(|i| i.camera.entry(&i.id, &i.title, &i.condition, discover))
            .collect::<Vec<_>>()
    }
    pub(super) fn urls(&self) -> impl Iterator<Item = &str> {
        self.images.iter().map(|image| image.url.as_str())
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
