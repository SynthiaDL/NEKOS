use super::ImageReference;
use crate::Result;
use std::{
    collections::BTreeSet,
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

// Format/safety ceilings for untrusted output, independent of queue budgets.
pub const BYTE_LIMIT: u64 = 32 * 1024 * 1024;
#[derive(Clone, Debug)]
pub struct Cache(PathBuf);
#[derive(Default)]
pub(crate) struct CacheSnapshot {
    pub ready: BTreeSet<Uuid>,
    pub busy: BTreeSet<Uuid>,
}
pub(crate) struct ImageLease {
    _lock: fs::File,
    submitted: PathBuf,
}

impl ImageLease {
    pub(crate) fn submitted(&self) -> std::io::Result<bool> {
        self.submitted.try_exists()
    }

    // A crash between this write and the RPC must fail closed. Explicit retries
    // retain the previous marker, even if the new peer never starts.
    pub(crate) fn mark_submitted(&self) -> std::io::Result<()> {
        match fs::File::create_new(&self.submitted) {
            Ok(file) => file.sync_all(),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
            Err(e) => Err(e),
        }
    }
}

impl Cache {
    pub const LIMIT: u64 = BYTE_LIMIT;
    pub fn for_database(path: &Path) -> Option<Self> {
        if path == Path::new(":memory:") {
            return None;
        }
        let mut root = path.as_os_str().to_owned();
        root.push(".adv");
        Some(Self(root.into()))
    }
    fn path(&self, id: Uuid) -> PathBuf {
        self.0.join(format!("{id}.png"))
    }
    fn check_root(&self) -> Result<bool> {
        match self.0.symlink_metadata() {
            Ok(meta) => {
                anyhow::ensure!(meta.is_dir(), "unsafe ADV cache path");
                Ok(true)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.into()),
        }
    }
    fn regular_file(path: &Path) -> Result<bool> {
        match path.symlink_metadata() {
            Ok(meta) => {
                anyhow::ensure!(meta.is_file(), "unsafe ADV cache path");
                Ok(true)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.into()),
        }
    }
    // Lock files survive crashes and normal completion. Probe an existing
    // regular file without creating it or touching the submission marker.
    fn writer_active(path: &Path) -> Result<bool> {
        let lock = path.with_extension("lock");
        if !Self::regular_file(&lock)? {
            return Ok(false);
        }
        let file = fs::File::open(lock)?;
        match file.try_lock_shared() {
            Ok(()) => Ok(false),
            Err(fs::TryLockError::WouldBlock) => Ok(true),
            Err(fs::TryLockError::Error(error)) => Err(error.into()),
        }
    }

    // Look only at authorized paths. Read the publication flag after the
    // lease so a writer finishing between checks cannot look like a failure.
    // The actual GET still validates the entire PNG.
    pub(crate) fn snapshot(&self, ids: impl IntoIterator<Item = Uuid>) -> Result<CacheSnapshot> {
        let mut snapshot = CacheSnapshot::default();
        if !self.check_root()? {
            return Ok(snapshot);
        }
        for id in ids {
            let path = self.path(id);
            let busy = Self::writer_active(&path);
            match (Self::regular_file(&path), busy) {
                (Ok(true), _) => {
                    snapshot.ready.insert(id);
                }
                (Ok(false), Ok(true)) => {
                    snapshot.busy.insert(id);
                }
                (Ok(false), Ok(false)) => {}
                (Err(error), _) | (_, Err(error)) => {
                    tracing::warn!(%id, %error, "ADV cache entry unavailable");
                }
            }
        }
        Ok(snapshot)
    }
    fn read_file(&self, id: Uuid) -> Result<Option<Vec<u8>>> {
        let path = self.path(id);
        if !self.check_root()? || !Self::regular_file(&path)? {
            return Ok(None);
        }
        let mut bytes = Vec::new();
        fs::File::open(&path)?
            .take(BYTE_LIMIT + 1)
            .read_to_end(&mut bytes)?;
        Ok(Some(bytes))
    }
    pub fn read(&self, id: Uuid) -> Result<Option<Vec<u8>>> {
        let bytes = self.read_file(id)?;
        if let Some(bytes) = &bytes {
            decode(bytes)?;
        }
        Ok(bytes)
    }

    // Only pixels cross the provider boundary. Even a valid PNG may contain
    // private text chunks or trailing data from an externally restored file.
    pub(crate) fn reference(&self, source: &ImageReference) -> Result<Option<Vec<u8>>> {
        let cached;
        let bytes: &[u8] = match source {
            ImageReference::Builtin(bytes) => bytes,
            ImageReference::Local(id) => {
                let Some(bytes) = self.read_file(*id)? else {
                    return Ok(None);
                };
                cached = bytes;
                &cached
            }
        };
        let mut png = Vec::new();
        encode_pixels(bytes, &mut png)?;
        anyhow::ensure!(png.len() as u64 <= BYTE_LIMIT, "PNG too large");
        Ok(Some(png))
    }
    pub(crate) fn claim(&self, id: Uuid) -> Result<Option<ImageLease>> {
        fs::create_dir_all(&self.0)?;
        anyhow::ensure!(
            !self.0.symlink_metadata()?.is_symlink(),
            "unsafe ADV cache root"
        );
        let file = fs::File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.path(id).with_extension("lock"))?;
        let start = std::time::Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => {
                    return Ok(Some(ImageLease {
                        _lock: file,
                        submitted: self.path(id).with_extension("submitted"),
                    }));
                }
                Err(fs::TryLockError::WouldBlock) => {}
                Err(fs::TryLockError::Error(e)) => return Err(e.into()),
            }
            // A brief shared status probe must never cause a real job to
            // surrender its place to a nonexistent writer.
            match file.try_lock_shared() {
                Ok(()) => file.unlock()?,
                Err(fs::TryLockError::WouldBlock) => return Ok(None),
                Err(fs::TryLockError::Error(e)) => return Err(e.into()),
            }
            // An unrelated program may keep a shared lock indefinitely.
            // Bound this local check independently of the generation budget.
            anyhow::ensure!(
                start.elapsed() < std::time::Duration::from_millis(100),
                "ADV cache lock held by readers"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    pub fn install(&self, id: Uuid, bytes: &[u8]) -> Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(&self.0)?;
        encode_pixels(bytes, tmp.as_file_mut())?;
        tmp.flush()?;
        anyhow::ensure!(
            tmp.as_file().metadata()?.len() <= BYTE_LIMIT,
            "PNG too large"
        );
        tmp.persist_noclobber(self.path(id))?;
        Ok(())
    }
}
fn encode_pixels(bytes: &[u8], target: impl Write) -> Result<()> {
    let (info, pixels) = decode(bytes)?;
    let mut encoder = png::Encoder::new(target, info.width, info.height);
    encoder.set_color(info.color_type);
    encoder.set_depth(info.bit_depth);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&pixels)?;
    writer.finish()?;
    Ok(())
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod tests;

fn decode(bytes: &[u8]) -> Result<(png::OutputInfo, Vec<u8>)> {
    anyhow::ensure!(bytes.len() as u64 <= BYTE_LIMIT, "PNG too large");
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    let mut reader = decoder.read_info()?;
    let info = reader.info();
    anyhow::ensure!(
        info.animation_control.is_none()
            && (1024..=4096).contains(&info.width)
            && (f64::from(info.width) / f64::from(info.height) - 16.0 / 9.0).abs() < 0.02
            && matches!(info.color_type, png::ColorType::Rgb | png::ColorType::Rgba)
            && info.bit_depth == png::BitDepth::Eight,
        "expected 16:9 RGB PNG"
    );
    let mut pixels = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or_else(|| anyhow::anyhow!("bad image dimensions"))?
    ];
    let frame = reader.next_frame(&mut pixels)?;
    reader.finish()?;
    Ok((frame, pixels))
}
