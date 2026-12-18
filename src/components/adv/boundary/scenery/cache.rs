use crate::Result;
use std::{
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

// Format/safety ceilings for untrusted output, independent of queue budgets.
pub const BYTE_LIMIT: u64 = 32 * 1024 * 1024;
#[derive(Clone, Debug)]
pub struct Cache(PathBuf);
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
    pub fn read(&self, id: Uuid) -> Result<Option<Vec<u8>>> {
        let path = self.path(id);
        if !path.try_exists()? {
            return Ok(None);
        }
        anyhow::ensure!(
            !self.0.symlink_metadata()?.is_symlink() && path.symlink_metadata()?.is_file(),
            "unsafe ADV cache path"
        );
        let mut bytes = Vec::new();
        fs::File::open(&path)?
            .take(BYTE_LIMIT + 1)
            .read_to_end(&mut bytes)?;
        decode(&bytes)?;
        Ok(Some(bytes))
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
            .write(true)
            .open(self.path(id).with_extension("lock"))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(ImageLease {
                _lock: file,
                submitted: self.path(id).with_extension("submitted"),
            })),
            Err(fs::TryLockError::WouldBlock) => Ok(None),
            Err(fs::TryLockError::Error(e)) => Err(e.into()),
        }
    }
    pub fn install(&self, id: Uuid, bytes: &[u8]) -> Result<()> {
        let (info, pixels) = decode(bytes)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&self.0)?;
        {
            let mut encoder = png::Encoder::new(tmp.as_file_mut(), info.width, info.height);
            encoder.set_color(info.color_type);
            encoder.set_depth(info.bit_depth);
            let mut writer = encoder.write_header()?;
            writer.write_image_data(&pixels)?;
            writer.finish()?;
        }
        tmp.flush()?;
        anyhow::ensure!(
            tmp.as_file().metadata()?.len() <= BYTE_LIMIT,
            "PNG too large"
        );
        tmp.persist_noclobber(self.path(id))?;
        Ok(())
    }
}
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
