use super::{Error, Result};
use crate::components::adv::space;
mod idle;
pub use idle::{IdleFrame, IdleTimelines};
use serde::Deserialize;
const LIMIT: u64 = 12 * 1024 * 1024;
const MAX_EXPRESSIONS: usize = 64;
const MAX_EXPRESSION_EYES: usize = 32;
const MAX_EXPRESSION_LABEL_CHARS: usize = 128;
use std::{
    collections::BTreeMap,
    io::{Cursor, Read},
    path::Path,
    sync::Arc,
};

use super::{Catalog, Checked, Unchecked};
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Actor {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) aliases: Vec<String>,
    group_layer: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pair_left_positions: Option<[u8; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pair_frame: Option<Crop>,
    #[serde(skip_serializing_if = "Option::is_none")]
    near_frame: Option<Crop>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pair_max_height_cqw: Option<f64>,
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Layout {
    positions: Vec<u8>,
    pub(super) lens: String,
}
#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Canvas {
    width: u32,
    height: u32,
}
#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Motion {
    enter_cqw: f64,
    exit_cqw: f64,
    lift_cqh: f64,
}
#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Pair {
    chin_y: u32,
    clearance_px: f64,
}
#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Balance {
    height_pct: f64,
    width_pct: f64,
}
#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Room {
    min_px: f64,
    height_pct: f64,
    add_px: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    balance: Option<Balance>,
}
#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Crop {
    anchor_y: u32,
    crop: u32,
}
#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Lens {
    anchor_y: u32,
    crop: u32,
    max_height_cqw: f64,
    headroom: String,
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Eyes {
    pub(super) labels: BTreeMap<String, String>,
    pub(super) actors: BTreeMap<String, Vec<String>>,
    pub(super) overrides: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Expressions {
    pub(super) neutral: String,
    pub(super) labels: BTreeMap<String, String>,
    pub(super) overrides: BTreeMap<String, BTreeMap<String, String>>,
    pub(super) eyes: Eyes,
}

impl Expressions {
    pub(super) fn actor_has_eye(&self, actor_id: &str, eye_id: &str) -> bool {
        self.eyes
            .actors
            .get(actor_id)
            .is_some_and(|list| list.iter().any(|id| id == eye_id))
    }
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Cast<State = Checked> {
    #[serde(skip)]
    _state: State,
    canvas: Canvas,
    motion: Motion,
    pair: Pair,
    headroom: BTreeMap<String, Room>,
    lenses: BTreeMap<String, Lens>,
    pub(super) layouts: Vec<Layout>,
    pub(super) actors: Vec<Actor>,
    pub(super) expressions: Expressions,
    // Never publish model IDs or native tracks in the public layout.
    #[serde(
        rename = "expressionTracks",
        skip_serializing,
        deserialize_with = "Option::deserialize"
    )]
    expression_tracks: Option<idle::ExpressionTracks>,
}

impl Cast<Unchecked> {
    pub(super) fn read(path: &Path) -> Result<Cast<Checked>> {
        let raw: Self = super::catalog::decode(path)?;
        raw.check(path)
    }
    fn check(self, path: &Path) -> Result<Cast<Checked>> {
        let cast = self;
        let bad = |field: &str| {
            Error::InvalidConfiguration(format!("立绘清单 {}: {field}", path.display()))
        };
        let Canvas { width, height } = cast.canvas;
        let motion = &cast.motion;
        if width < 3
            || height < 3
            || u64::from(width) * u64::from(height) > 16 * 1024 * 1024
            || [
                motion.enter_cqw,
                motion.exit_cqw,
                motion.lift_cqh,
                cast.pair.clearance_px,
            ]
            .iter()
            .any(|&n| n <= 0.0)
        {
            return Err(bad("canvas/motion/pair"));
        }
        if cast.layouts.len() < 2 || cast.layouts.len() > cast.actors.len() {
            return Err(bad("layouts"));
        }
        let positions =
            |xs: &[u8]| xs.iter().all(|&x| x <= 100) && xs.windows(2).all(|w| w[0] < w[1]);
        let mut used = BTreeSet::from(["near"]);
        let pair = &cast.layouts[1].lens;
        for (i, l) in cast.layouts.iter().enumerate() {
            if l.positions.len() != i + 1
                || !positions(&l.positions)
                || !cast.lenses.contains_key(&l.lens)
                || l.lens == "near"
                || (i != 1 && &l.lens == pair)
            {
                return Err(bad("layouts"));
            }
            used.insert(&l.lens);
        }
        let mut rooms = BTreeSet::new();
        for (name, l) in &cast.lenses {
            if !used.contains(name.as_str())
                || l.crop == 0
                || l.anchor_y.checked_add(l.crop).is_none_or(|n| n > height)
                || l.max_height_cqw <= 0.0
                || !cast.headroom.contains_key(&l.headroom)
            {
                return Err(bad("lenses"));
            }
            rooms.insert(&l.headroom);
        }
        if !cast.lenses.contains_key("near")
            || rooms.len() != cast.headroom.len()
            || cast.headroom.values().any(|h| {
                h.min_px < 0.0
                    || h.height_pct < 0.0
                    || h.add_px < 0.0
                    || h.balance
                        .as_ref()
                        .is_some_and(|b| b.height_pct <= 0.0 || b.width_pct <= 0.0)
            })
        {
            return Err(bad("headroom/lenses"));
        }
        let base = &cast.lenses[pair];
        let chin = cast.pair.chin_y;
        if !(base.anchor_y < chin && chin < base.anchor_y + base.crop) {
            return Err(bad("pair.chinY"));
        }
        let invalid_label = |text: &str| {
            text.is_empty()
                || text.trim_matches(space) != text
                || text
                    .chars()
                    .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        };
        let mut ids = BTreeSet::new();
        let mut names = BTreeSet::new();
        for a in &cast.actors {
            if a.id.is_empty()
                || !a.id.bytes().all(|b| b.is_ascii_lowercase())
                || !ids.insert(&a.id)
                || std::iter::once(&a.name)
                    .chain(&a.aliases)
                    .any(|n| invalid_label(n) || !names.insert(n))
                || a.pair_left_positions.is_some_and(|xs| !positions(&xs))
                || a.pair_max_height_cqw
                    .is_some_and(|v| v <= 0.0 || v > base.max_height_cqw)
                || a.near_frame.as_ref().is_some_and(|p| {
                    p.crop == 0
                        || p.anchor_y
                            .checked_add(p.crop)
                            .is_none_or(|end| end > height)
                })
                || a.pair_frame.as_ref().is_some_and(|p| {
                    p.anchor_y >= base.anchor_y
                        || p.anchor_y
                            .checked_add(p.crop)
                            .is_none_or(|end| end <= chin || end > height)
                })
            {
                return Err(bad(&format!("actors.{}", a.id)));
            }
        }
        let labels = &cast.expressions.labels;
        let valid_expression_id = |id: &str| {
            id.len() <= 64
                && id.starts_with(|c: char| c.is_ascii_lowercase())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        };
        let valid_expression_label = |label: &str| {
            !invalid_label(label) && label.chars().count() <= MAX_EXPRESSION_LABEL_CHARS
        };
        if labels.len() > MAX_EXPRESSIONS
            || !labels.contains_key(&cast.expressions.neutral)
            || labels
                .iter()
                .any(|(id, label)| !valid_expression_id(id) || !valid_expression_label(label))
            || cast.expressions.overrides.iter().any(|(actor_id, entries)| {
                !ids.contains(actor_id)
                    || entries.is_empty()
                    || entries.iter().any(|(expr_id, label)| {
                        labels
                            .get(expr_id)
                            .is_none_or(|shared| shared == label || !valid_expression_label(label))
                    })
            })
        {
            return Err(bad("expressions"));
        }
        let eyes = &cast.expressions.eyes;
        let mut used_eyes = BTreeSet::new();
        if eyes.labels.len() > MAX_EXPRESSION_EYES
            || eyes
                .labels
                .iter()
                .any(|(id, label)| !valid_expression_id(id) || !valid_expression_label(label))
            || eyes.actors.iter().any(|(actor_id, list)| {
                let mut seen = BTreeSet::new();
                !ids.contains(actor_id)
                    || list.is_empty()
                    || list.iter().any(|eye_id| {
                        !eyes.labels.contains_key(eye_id)
                            || !seen.insert(eye_id.as_str())
                            || {
                                used_eyes.insert(eye_id.as_str());
                                false
                            }
                    })
            })
            || used_eyes.len() != eyes.labels.len()
            || eyes.overrides.iter().any(|(actor_id, entries)| {
                entries.is_empty()
                    || eyes.actors.get(actor_id).is_none_or(|allowed| {
                        entries.iter().any(|(eye_id, label)| {
                            !allowed.iter().any(|id| id == eye_id)
                                || eyes.labels.get(eye_id).is_none_or(|shared| {
                                    shared == label || !valid_expression_label(label)
                                })
                        })
                    })
            })
        {
            return Err(bad("expressions.eyes"));
        }
        if let Some(binding) = &cast.expression_tracks {
            binding.check(&cast, path)?;
        }
        Ok(Cast {
            expressions: cast.expressions,
            expression_tracks: cast.expression_tracks,
            canvas: cast.canvas,
            motion: cast.motion,
            pair: cast.pair,
            headroom: cast.headroom,
            lenses: cast.lenses,
            layouts: cast.layouts,
            actors: cast.actors,
            _state: Checked,
        })
    }
}
impl Cast<Checked> {
    pub(super) fn positions(&self, ids: &[&str]) -> &[u8] {
        if ids.is_empty() {
            return &[];
        }
        if let [left, _] = ids
            && let Some(xs) = self
                .actors
                .iter()
                .find(|a| a.id == *left)
                .and_then(|a| a.pair_left_positions.as_ref())
        {
            return xs;
        }
        &self.layouts[ids.len() - 1].positions
    }
    pub(super) fn actor(&self, label: &str) -> Option<&Actor> {
        self.actors
            .iter()
            .find(|a| a.name == label || a.aliases.iter().any(|n| n == label))
    }
    pub(super) fn max_anchor_y(&self) -> u32 {
        self.lenses
            .values()
            .map(|l| l.anchor_y)
            .chain(
                self.actors
                    .iter()
                    .flat_map(|a| a.pair_frame.iter().chain(&a.near_frame).map(|c| c.anchor_y)),
            )
            .max()
            .unwrap_or(0)
    }
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Installation {
    Disabled,
    IfInstalled,
    Required,
}

// This local edition is never linked into the binary or exposed by the public asset server.
pub struct IdlePortrait {
    frame: IdleFrame,
    model: Arc<[u8]>,
    driver: Arc<[u8]>,
}

impl IdlePortrait {
    pub fn frame(&self) -> &IdleFrame {
        &self.frame
    }
    pub fn model(&self) -> Arc<[u8]> {
        Arc::clone(&self.model)
    }
    pub fn driver(&self) -> Arc<[u8]> {
        Arc::clone(&self.driver)
    }
}

pub struct Portraits {
    pack: String,
    cast: Arc<Cast>,
    images: BTreeMap<String, Vec<u8>>,
    idle: Option<idle::Library>,
}

impl Portraits {
    pub fn read(catalog: &Catalog, dir: &Path, mode: Installation) -> Result<Option<Self>> {
        if mode == Installation::Disabled {
            return Ok(None);
        }
        let mut images = BTreeMap::new();
        let canvas = (catalog.cast.canvas.width, catalog.cast.canvas.height);
        for member in &catalog.cast.actors {
            let path = dir.join(format!("{}.png", member.id));
            if !path.try_exists()? {
                continue;
            }
            if !path.symlink_metadata()?.is_file() {
                return Err(Error::InvalidConfiguration(format!(
                    "立绘不是普通文件 {}",
                    path.display()
                )));
            }
            let mut bytes = vec![];
            std::fs::File::open(&path)?
                .take(LIMIT + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() as u64 > LIMIT || !matches!(portrait(&bytes, canvas), Ok(true)) {
                return Err(Error::InvalidConfiguration(format!(
                    "需要 {}×{} 透明 RGBA 立绘 {}",
                    canvas.0,
                    canvas.1,
                    path.display()
                )));
            }
            images.insert(member.id.clone(), bytes);
        }
        if images.is_empty() && mode == Installation::IfInstalled {
            return Ok(None);
        }
        if images.len() != catalog.cast.actors.len() {
            return Err(Error::InvalidConfiguration(format!(
                "立绘目录 {} 不完整（{} / {}）",
                dir.display(),
                images.len(),
                catalog.cast.actors.len()
            )));
        }
        Ok(Some(Self {
            pack: catalog.id().to_owned(),
            cast: catalog.cast.clone(),
            idle: None,
            images,
        }))
    }
    pub fn with_idle(mut self, root: &Path, mode: Installation) -> Result<Self> {
        self.idle = idle::Library::read(root, &self.pack, &self.cast, mode)?;
        Ok(self)
    }
    pub(crate) fn matches_catalog(&self, catalog: &Catalog) -> bool {
        self.pack == catalog.id() && self.cast == catalog.cast
    }
    pub fn get(&self, id: &str) -> Option<&[u8]> {
        self.images.get(id).map(Vec::as_slice)
    }
    pub fn idle_actor_ids(&self) -> impl Iterator<Item = &str> {
        self.idle
            .iter()
            .flat_map(|lib| lib.actors.keys().map(String::as_str))
    }
    pub fn idle_bottom(&self) -> Option<u32> {
        Some(self.idle.as_ref()?.bottom)
    }
    pub fn idle_for_actor(&self, id: &str) -> Option<IdlePortrait> {
        let lib = self.idle.as_ref()?;
        let actor = lib.actors.get(id)?;
        Some(IdlePortrait {
            frame: actor.frame.clone(),
            model: Arc::clone(&actor.gzip),
            driver: Arc::clone(&lib.driver),
        })
    }
}

fn portrait(bytes: &[u8], canvas: (u32, u32)) -> std::result::Result<bool, png::DecodingError> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    let mut reader = decoder.read_info()?;
    let info = reader.info();
    if info.animation_control.is_some()
        || (info.width, info.height) != canvas
        || info.color_type != png::ColorType::Rgba
        || info.bit_depth != png::BitDepth::Eight
    {
        return Ok(false);
    }
    let (width, height) = (canvas.0 as usize, canvas.1 as usize);
    let mut buf = vec![0; width * height * 4];
    reader.next_frame(&mut buf)?;
    reader.finish()?;
    let mut visible = false;
    for (i, pixel) in buf.as_chunks::<4>().0.iter().enumerate() {
        if pixel[3] > 3 {
            if !(width..width * (height - 1)).contains(&i) || !(1..width - 1).contains(&(i % width))
            {
                return Ok(false);
            }
            visible = true;
        }
    }
    Ok(visible)
}
