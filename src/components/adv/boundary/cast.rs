use super::{Error, Result};
use serde::Deserialize;
const LIMIT: u64 = 12 * 1024 * 1024;
use std::{
    collections::BTreeMap,
    io::{Cursor, Read},
    path::Path,
    sync::Arc,
};

pub(super) struct Actor {
    pub(super) id: &'static str,
    pub(super) name: &'static str,
    pub(super) aliases: &'static [&'static str],
    pair_left: Option<[u8; 2]>,
}

pub(super) struct Layout {
    positions: &'static [u8],
    pub(super) lens: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/adv_cast.rs"));

pub(super) fn positions(ids: &[&str]) -> &'static [u8] {
    if ids.is_empty() {
        return &[];
    }
    if let [left, _] = ids
        && let Some(xs) = CAST
            .iter()
            .find(|a| a.id == *left)
            .and_then(|a| a.pair_left.as_ref())
    {
        return xs;
    }
    LAYOUTS[ids.len() - 1].positions
}

pub(super) fn actor(label: &str) -> Option<&'static Actor> {
    CAST.iter()
        .find(|a| a.name == label || a.aliases.contains(&label))
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Installation {
    Disabled,
    IfInstalled,
    Required,
}

// This local edition is never linked into the binary or exposed by the public asset server.
pub struct Portraits(BTreeMap<&'static str, Vec<u8>>);

impl Portraits {
    pub fn read(dir: &Path, mode: Installation) -> Result<Option<Arc<Self>>> {
        if mode == Installation::Disabled {
            return Ok(None);
        }
        let mut images = BTreeMap::new();
        for member in CAST {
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
            if bytes.len() as u64 > LIMIT || !matches!(portrait(&bytes), Ok(true)) {
                return Err(Error::InvalidConfiguration(format!(
                    "需要 {}×{} 透明 RGBA 立绘 {}",
                    CANVAS.0,
                    CANVAS.1,
                    path.display()
                )));
            }
            images.insert(member.id, bytes);
        }
        if images.is_empty() && mode == Installation::IfInstalled {
            return Ok(None);
        }
        if images.len() != CAST.len() {
            return Err(Error::InvalidConfiguration(format!(
                "立绘目录 {} 不完整（{} / {}）",
                dir.display(),
                images.len(),
                CAST.len()
            )));
        }
        Ok(Some(Arc::new(Self(images))))
    }
    pub fn get(&self, id: &str) -> Option<&[u8]> {
        self.0.get(id).map(Vec::as_slice)
    }
}

fn portrait(bytes: &[u8]) -> std::result::Result<bool, png::DecodingError> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    let mut reader = decoder.read_info()?;
    let info = reader.info();
    if info.animation_control.is_some()
        || (info.width, info.height) != CANVAS
        || info.color_type != png::ColorType::Rgba
        || info.bit_depth != png::BitDepth::Eight
    {
        return Ok(false);
    }
    let (width, height) = (CANVAS.0 as usize, CANVAS.1 as usize);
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
