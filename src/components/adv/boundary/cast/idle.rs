//! Private snapshot. Requests never supply file paths.
use super::{
    Arc, BTreeMap, BTreeSet, Cast, Checked, Deserialize, Error, Installation, Path, Read, Result,
    Serialize, Unchecked,
};
use crate::components::adv::space;
use std::fmt::Write as _;
use std::io;
#[cfg(test)]
#[path = "idle_tests.rs"]
mod tests;

// Allow only the CSP-safe executable produced by scripts/emote-driver.ts.
const DRIVER_SHA384: &str = "c8bf380f30f37786909c23d9f6140e4250260e91150f2e1edf6efbf8f5d78f00aa352094b23952d12a5294ebdb3b2a02";
const MIB: u64 = 1024 * 1024;
const MAX_TIMELINE_CHARS: usize = 128;
const MAX_FRAME_HEADER_BYTES: usize = 8 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct IdleTimelines {
    main: String,
    waiting: String,
    lift: Lift,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields, rename_all_fields = "camelCase")]
enum Lift {
    Native {
        timeline: String,
        fallback_height: u8,
        fallback_frames: u8,
    },
    Curve {
        heights_milli: Vec<u16>,
    },
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct LiftGroup {
    actors: Vec<String>,
    motion: Lift,
}

impl Lift {
    fn matches_tracks(&self, tracks: &BTreeMap<String, String>) -> bool {
        match self {
            Self::Native {
                timeline,
                fallback_height,
                fallback_frames,
            } => {
                timeline_name(timeline)
                    && !tracks.values().any(|name| name == timeline)
                    && (1..=30).contains(fallback_height)
                    && *fallback_frames >= 2
            }
            Self::Curve { heights_milli: h } => {
                if !(3..=256).contains(&h.len()) || h[0] != 0 || h[1] == 0 || h.last() != Some(&0) {
                    return false;
                }
                let mut falling = false;
                // One ascent and descent. A settled tail can keep the original duration.
                for pair in h.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    if b > 30_000 || (b > a && falling) || (b == a && b != 0) {
                        return false;
                    }
                    falling |= b < a;
                }
                true
            }
        }
    }
}

impl IdleTimelines {
    pub fn main(&self) -> &str {
        &self.main
    }
    pub fn waiting(&self) -> &str {
        &self.waiting
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct IdleFrame {
    eye_x: f64,
    eye_y: f64,
    scale: f64,
    timelines: IdleTimelines,
    header_json: String,
}

#[derive(Clone, Copy)]
struct IdleGeometry {
    eye_x: f64,
    eye_y: f64,
    scale: f64,
}

fn encode_header_json(
    geometry: IdleGeometry,
    timelines: &IdleTimelines,
    expressions: &BTreeMap<String, String>,
    eyes: &BTreeMap<String, u8>,
) -> String {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Wire<'a> {
        eye_x: f64,
        eye_y: f64,
        scale: f64,
        timelines: &'a IdleTimelines,
        expressions: &'a BTreeMap<String, String>,
        eyes: &'a BTreeMap<String, u8>,
    }
    let raw = serde_json::to_string(&Wire {
        eye_x: geometry.eye_x,
        eye_y: geometry.eye_y,
        scale: geometry.scale,
        timelines,
        expressions,
        eyes,
    })
    .expect("validated finite idle frame");
    let mut escaped = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ('\x20'..='\x7e').contains(&ch) {
            escaped.push(ch);
        } else {
            let mut units = [0u16; 2];
            for unit in ch.encode_utf16(&mut units) {
                let _ = write!(escaped, "\\u{unit:04x}");
            }
        }
    }
    escaped
}

impl IdleFrame {
    fn new(
        geometry: IdleGeometry,
        timelines: IdleTimelines,
        expressions: &BTreeMap<String, String>,
        eyes: &BTreeMap<String, u8>,
        manifest_path: &Path,
        actor: &str,
    ) -> Result<Self> {
        let header_json = encode_header_json(geometry, &timelines, expressions, eyes);
        if header_json.len() > MAX_FRAME_HEADER_BYTES {
            return Err(Error::InvalidConfiguration(format!(
                "本地待机清单 {} 的角色 {actor} 定位响应头超出大小上限（{} > {MAX_FRAME_HEADER_BYTES} 字节）",
                manifest_path.display(),
                header_json.len()
            )));
        }
        Ok(Self {
            eye_x: geometry.eye_x,
            eye_y: geometry.eye_y,
            scale: geometry.scale,
            timelines,
            header_json,
        })
    }
    pub fn eye_x(&self) -> f64 {
        self.eye_x
    }
    pub fn eye_y(&self) -> f64 {
        self.eye_y
    }
    pub fn scale(&self) -> f64 {
        self.scale
    }
    pub fn timelines(&self) -> &IdleTimelines {
        &self.timelines
    }
    pub fn header_json(&self) -> String {
        self.header_json.clone()
    }
}

pub(super) struct Library {
    pub bottom: u32,
    pub driver: Arc<[u8]>,
    pub actors: BTreeMap<String, Model>,
}
pub(super) struct Model {
    pub frame: IdleFrame,
    pub gzip: Arc<[u8]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTimelines {
    main: String,
    waiting: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    bottom: u32,
    version: u32,
    pack: String,
    timelines: RawTimelines,
    idle: BTreeMap<String, Selection<Unchecked>>,
    models: BTreeMap<String, serde_json::Value>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Selection<State> {
    model: String,
    eye_x: f64,
    eye_y: f64,
    scale: f64,
    #[serde(skip)]
    _state: State,
}
#[derive(Deserialize)]
struct Entry {
    character: String,
    size: u64,
}

fn read_regular_file(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let info = path.symlink_metadata().map_err(|error| {
        Error::InvalidConfiguration(format!("无法读取本地待机文件 {}: {error}", path.display()))
    })?;
    if !info.is_file() {
        return Err(Error::InvalidConfiguration(format!(
            "本地待机文件不是普通文件 {}",
            path.display()
        )));
    }
    if info.len() > limit {
        return Err(Error::InvalidConfiguration(format!(
            "本地待机文件超出大小上限 {}",
            path.display()
        )));
    }
    let capacity = usize::try_from(info.len()).map_err(|_| {
        Error::InvalidConfiguration(format!("本地待机文件超出大小上限 {}", path.display()))
    })?;
    let mut data = Vec::with_capacity(capacity);
    std::fs::File::open(path)
        .and_then(|file| file.take(limit + 1).read_to_end(&mut data))
        .map_err(|error| {
            Error::InvalidConfiguration(format!("读取本地待机文件失败 {}: {error}", path.display()))
        })?;
    if data.len() as u64 != info.len() {
        return Err(Error::InvalidConfiguration(format!(
            "本地待机文件在读取期间发生变化 {}",
            path.display()
        )));
    }
    Ok(data)
}

fn require_regular_dir(path: &Path) -> Result<()> {
    let info = path.symlink_metadata().map_err(|error| {
        Error::InvalidConfiguration(format!("无法读取本地待机目录 {}: {error}", path.display()))
    })?;
    if !info.is_dir() {
        return Err(Error::InvalidConfiguration(format!(
            "本地待机目录不是普通目录 {}",
            path.display()
        )));
    }
    Ok(())
}

fn timeline_name(value: &str) -> bool {
    !value.is_empty()
        && value.trim_matches(space) == value
        && value.chars().count() <= MAX_TIMELINE_CHARS
        && !value.chars().any(char::is_control)
}

fn check_timeline_name(value: &str, field: &str, manifest_path: &Path) -> Result<()> {
    if !timeline_name(value) {
        return Err(Error::InvalidConfiguration(format!(
            "本地待机清单 {} 的 timelines.{field} 无效",
            manifest_path.display()
        )));
    }
    Ok(())
}

impl RawTimelines {
    fn check(
        self,
        manifest_path: &Path,
        binding: &ExpressionTracks,
        neutral: &str,
    ) -> Result<BTreeMap<String, IdleTimelines>> {
        check_timeline_name(&self.main, "main", manifest_path)?;
        check_timeline_name(&self.waiting, "waiting", manifest_path)?;
        if binding.tracks[neutral] != self.main
            || binding.tracks.values().any(|name| *name == self.waiting)
            || binding.lifts.iter().any(|group| matches!(&group.motion, Lift::Native { timeline, .. } if *timeline == self.waiting))
        {
            return Err(Error::InvalidConfiguration(format!(
                "本地待机清单 {} 的 timelines 与表情映射不符",
                manifest_path.display()
            )));
        }
        let mut actors = BTreeMap::new();
        for group in &binding.lifts {
            for id in &group.actors {
                actors.insert(
                    id.clone(),
                    IdleTimelines {
                        main: self.main.clone(),
                        waiting: self.waiting.clone(),
                        lift: group.motion.clone(),
                    },
                );
            }
        }
        Ok(actors)
    }
}

fn model_id(actor: &str, model: &str) -> bool {
    model.len() <= 100
        && model
            .strip_prefix(actor)
            .and_then(|rest| rest.strip_prefix('-'))
            .is_some_and(|suffix| {
                suffix.split('-').all(|seg| {
                    !seg.is_empty()
                        && seg
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                })
            })
}

// Reviewed comic-eye slots on FreeMote `face_eye_open`; excludes unreviewed or hidden slots (e.g. 38).
fn valid_special_eye_slot(value: u8) -> bool {
    matches!(value, 30 | 32 | 34 | 36)
}

// One shared set of main timelines, limited to the exact models reviewed for this cast.
#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct ExpressionTracks {
    models: BTreeMap<String, String>,
    tracks: BTreeMap<String, String>,
    eyes: BTreeMap<String, BTreeMap<String, u8>>,
    lifts: Vec<LiftGroup>,
}

impl ExpressionTracks {
    pub(super) fn check(&self, cast: &Cast<Unchecked>, path: &Path) -> Result<()> {
        let mut names = BTreeSet::new();
        let eyes_valid = self.eyes.keys().eq(cast.expressions.eyes.actors.keys())
            && self.eyes.iter().all(|(actor_id, slots)| {
                let expected = &cast.expressions.eyes.actors[actor_id];
                let mut used_slots = BTreeSet::new();
                slots.len() == expected.len()
                    && expected.iter().all(|eye_id| {
                        slots.get(eye_id).is_some_and(|&slot| {
                            valid_special_eye_slot(slot) && used_slots.insert(slot)
                        })
                    })
            });
        if self.models.len() != cast.actors.len()
            || cast
                .actors
                .iter()
                .any(|a| self.models.get(&a.id).is_none_or(|id| !model_id(&a.id, id)))
            || !self.tracks.keys().eq(cast.expressions.labels.keys())
            || self
                .tracks
                .values()
                .any(|track| !timeline_name(track) || !names.insert(track))
            || !eyes_valid
        {
            return Err(Error::InvalidConfiguration(format!(
                "立绘清单 {} 的 expressionTracks 型号、主轨或特殊眼型映射无效",
                path.display()
            )));
        }
        let mut assigned = BTreeSet::new();
        if !self.lifts.iter().all(|group| {
            !group.actors.is_empty()
                && group.motion.matches_tracks(&self.tracks)
                && group
                    .actors
                    .iter()
                    .all(|id| self.models.contains_key(id) && assigned.insert(id))
        }) || assigned.len() != self.models.len()
        {
            return Err(Error::InvalidConfiguration(format!(
                "立绘清单 {} 的 expressionTracks.lifts 微跳动作或角色分组无效",
                path.display()
            )));
        }
        Ok(())
    }
}

impl Selection<Unchecked> {
    fn check(self, actor: &str, cast: &Cast, manifest_path: &Path) -> Result<Selection<Checked>> {
        let canvas = &cast.canvas;
        if !model_id(actor, &self.model) {
            return Err(Error::InvalidConfiguration(format!(
                "本地待机清单 {} 的角色 {actor} 型号名无效: {}",
                manifest_path.display(),
                self.model
            )));
        }
        if !self.eye_x.is_finite()
            || self.eye_x <= 0.0
            || self.eye_x > f64::from(canvas.width)
            || !self.eye_y.is_finite()
            || self.eye_y <= 0.0
            || self.eye_y > f64::from(canvas.height)
            || !self.scale.is_finite()
            || !(0.01..=20.0).contains(&self.scale)
        {
            return Err(Error::InvalidConfiguration(format!(
                "本地待机清单 {} 的角色 {actor} 定位参数越界",
                manifest_path.display()
            )));
        }
        Ok(Selection {
            model: self.model,
            eye_x: self.eye_x,
            eye_y: self.eye_y,
            scale: self.scale,
            _state: Checked,
        })
    }
}

struct SnapshotContext<'a> {
    characters_dir: &'a Path,
    manifest_path: &'a Path,
    models: &'a BTreeMap<String, serde_json::Value>,
    cast: &'a Cast,
    binding: &'a ExpressionTracks,
    timelines: BTreeMap<String, IdleTimelines>,
}

impl SnapshotContext<'_> {
    fn load_actor(&self, id: &str, selection: Selection<Unchecked>) -> Result<Model> {
        let manifest_path = self.manifest_path;
        let selection = selection.check(id, self.cast, manifest_path)?;
        if self.binding.models.get(id) != Some(&selection.model) {
            return Err(Error::InvalidConfiguration(format!(
                "本地待机清单 {} 的角色 {id} 型号与表情映射不符",
                manifest_path.display()
            )));
        }
        let empty_eyes = BTreeMap::new();
        let eyes = self.binding.eyes.get(id).unwrap_or(&empty_eyes);
        let frame = IdleFrame::new(
            IdleGeometry {
                eye_x: selection.eye_x,
                eye_y: selection.eye_y,
                scale: selection.scale,
            },
            self.timelines[id].clone(),
            &self.binding.tracks,
            eyes,
            manifest_path,
            id,
        )?;
        let entry_value = self.models.get(&selection.model).ok_or_else(|| {
            Error::InvalidConfiguration(format!(
                "本地待机清单 {} 缺少型号条目 {}",
                manifest_path.display(),
                selection.model
            ))
        })?;
        let meta = Entry::deserialize(entry_value).map_err(|error| {
            Error::InvalidConfiguration(format!(
                "本地待机清单 {} 的型号条目 {} 无效: {error}",
                manifest_path.display(),
                selection.model
            ))
        })?;
        if meta.character != id || !(40..=96 * MIB).contains(&meta.size) {
            return Err(Error::InvalidConfiguration(format!(
                "本地待机清单 {} 的型号 {} 归属或大小无效",
                manifest_path.display(),
                selection.model
            )));
        }
        let actor_dir = self.characters_dir.join(id);
        require_regular_dir(&actor_dir)?;
        let path = actor_dir.join(format!("{}.psb.gz", selection.model));
        let gzip = read_regular_file(&path, 32 * MIB)?;
        let mut psb = flate2::bufread::GzDecoder::new(gzip.as_slice()).take(meta.size + 1);
        let mut header = [0; 8];
        psb.read_exact(&mut header).map_err(|error| {
            Error::InvalidConfiguration(format!(
                "本地待机模型 {} 解压头部失败: {error}",
                path.display()
            ))
        })?;
        if !matches!(header, [b'P', b'S', b'B', 0, 3 | 4, 0, 0, 0]) {
            return Err(Error::InvalidConfiguration(format!(
                "本地待机模型 {} 不是受支持的 Pure PSB",
                path.display()
            )));
        }
        let body_len = io::copy(&mut psb, &mut io::sink()).map_err(|error| {
            Error::InvalidConfiguration(format!(
                "本地待机模型 {} 解压或校验失败: {error}",
                path.display()
            ))
        })?;
        if body_len != meta.size - 8 {
            return Err(Error::InvalidConfiguration(format!(
                "本地待机模型 {} 解压大小不匹配（实际 {}，清单 {}）",
                path.display(),
                body_len + 8,
                meta.size
            )));
        }
        if !psb.into_inner().into_inner().is_empty() {
            return Err(Error::InvalidConfiguration(format!(
                "本地待机模型 {} 包含多余尾部数据",
                path.display()
            )));
        }
        Ok(Model {
            frame,
            gzip: gzip.into(),
        })
    }
}

impl Library {
    pub(super) fn read(
        root: &Path,
        pack: &str,
        cast: &Cast,
        mode: Installation,
    ) -> Result<Option<Self>> {
        if mode == Installation::Disabled {
            return Ok(None);
        }
        match root.symlink_metadata() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => match mode {
                Installation::IfInstalled => return Ok(None),
                Installation::Required => {
                    return Err(Error::InvalidConfiguration(format!(
                        "缺少本地动态待机库 {}",
                        root.display()
                    )));
                }
                Installation::Disabled => unreachable!(),
            },
            Err(error) => {
                return Err(Error::InvalidConfiguration(format!(
                    "无法读取本地动态待机库 {}: {error}",
                    root.display()
                )));
            }
            Ok(meta) if !meta.is_dir() => {
                return Err(Error::InvalidConfiguration(format!(
                    "本地动态待机库不是普通目录 {}",
                    root.display()
                )));
            }
            Ok(_) => {}
        }
        Self::snapshot(root, pack, cast).map(Some)
    }

    fn snapshot(root: &Path, pack: &str, cast: &Cast) -> Result<Self> {
        Self::snapshot_with_driver_sha384(root, pack, cast, DRIVER_SHA384)
    }

    fn snapshot_with_driver_sha384(
        root: &Path,
        pack: &str,
        cast: &Cast,
        expected_sha384: &str,
    ) -> Result<Self> {
        require_regular_dir(root)?;
        let manifest_path = root.join("manifest.json");
        let raw = read_regular_file(&manifest_path, 2 * MIB)?;
        let mut manifest: Manifest = serde_json::from_slice(&raw).map_err(|error| {
            Error::InvalidConfiguration(format!(
                "本地待机清单 {} 解析失败: {error}",
                manifest_path.display()
            ))
        })?;
        if manifest.version != 1 {
            return Err(Error::InvalidConfiguration(format!(
                "本地待机清单 {} 版本不受支持: {}",
                manifest_path.display(),
                manifest.version
            )));
        }
        if manifest.pack != pack {
            return Err(Error::InvalidConfiguration(format!(
                "本地待机清单 {} 作品标识不匹配: {}（期望 {pack}）",
                manifest_path.display(),
                manifest.pack
            )));
        }
        let binding = cast.expression_tracks.as_ref().ok_or_else(|| {
            Error::InvalidConfiguration(format!(
                "立绘清单仅支持静态立绘，不能加载本地待机库 {}",
                manifest_path.display()
            ))
        })?;
        let timelines =
            manifest
                .timelines
                .check(&manifest_path, binding, &cast.expressions.neutral)?;
        let max_anchor_y = cast.max_anchor_y();
        let height = cast.canvas.height;
        if manifest.bottom <= max_anchor_y
            || manifest.bottom > height
            || u64::from(manifest.bottom) * 100 <= u64::from(height) * 7
        {
            return Err(Error::InvalidConfiguration(format!(
                "本地待机清单 {} 的 bottom={} 无效（需 > max_anchor_y({max_anchor_y})、<= {height} 且高于 7% 羽化边缘）",
                manifest_path.display(),
                manifest.bottom
            )));
        }
        let driver_dir = root.join("driver");
        require_regular_dir(&driver_dir)?;
        let driver_path = driver_dir.join("FreeMoteDriver.js");
        let driver = read_regular_file(&driver_path, 2 * MIB)?;
        let digest = ring::digest::digest(&ring::digest::SHA384, &driver);
        let mut actual = String::with_capacity(DRIVER_SHA384.len());
        for byte in digest.as_ref() {
            let _ = write!(actual, "{byte:02x}");
        }
        if actual != expected_sha384 {
            return Err(Error::InvalidConfiguration(format!(
                "本地待机驱动 {} 校验和与白名单不匹配",
                driver_path.display()
            )));
        }
        let characters_dir = root.join("characters");
        require_regular_dir(&characters_dir)?;
        let expected_actors: BTreeSet<&str> = cast.actors.iter().map(|a| a.id.as_str()).collect();
        for actor_id in manifest.idle.keys() {
            if !expected_actors.contains(actor_id.as_str()) {
                return Err(Error::InvalidConfiguration(format!(
                    "本地待机清单 {} 包含未知角色 {actor_id}",
                    manifest_path.display()
                )));
            }
        }
        let ctx = SnapshotContext {
            characters_dir: &characters_dir,
            manifest_path: &manifest_path,
            models: &manifest.models,
            cast,
            binding,
            timelines,
        };
        let mut actors = BTreeMap::new();
        for actor in &cast.actors {
            let selection = manifest.idle.remove(&actor.id).ok_or_else(|| {
                Error::InvalidConfiguration(format!(
                    "本地待机清单 {} 缺少角色 {}",
                    manifest_path.display(),
                    actor.id
                ))
            })?;
            let model = ctx.load_actor(&actor.id, selection)?;
            actors.insert(actor.id.clone(), model);
        }
        Ok(Self {
            driver: driver.into(),
            actors,
            bottom: manifest.bottom,
        })
    }
}
