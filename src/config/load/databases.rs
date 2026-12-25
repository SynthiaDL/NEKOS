//! Compare database targets before creating any directories or opening SQLite.
use super::{BTreeMap, Error, Path, PathBuf, Result};
use std::{io, path::Component};

#[cfg(windows)]
use nekos_windows_isolation::file_identity;

#[cfg(unix)]
fn file_identity(path: &Path) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let metadata = path.metadata()?;
    Ok((metadata.dev(), metadata.ino()))
}

// A new database has no file ID yet. Use the nearest existing directory's ID
// and the remaining path. For an existing database the suffix is empty, so
// even two hard links to the same file compare equal.
fn destination(path: &Path) -> io::Result<((u64, u64), PathBuf)> {
    let mut full = PathBuf::new();
    for part in std::path::absolute(path)?.components() {
        if part == Component::ParentDir {
            // On Unix a link followed by ".." ascends from its physical target.
            if full.try_exists()? {
                full = full.canonicalize()?;
            }
            full.pop();
        } else {
            full.push(part);
        }
    }
    let mut anchor = full.as_path();
    loop {
        match anchor.symlink_metadata() {
            Ok(_) => break,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                anchor = anchor.parent().ok_or(error)?;
            }
            Err(error) => return Err(error),
        }
    }
    let suffix = full
        .strip_prefix(anchor)
        .expect("ancestor of database path");
    #[cfg(windows)]
    let suffix = PathBuf::from(suffix.to_string_lossy().to_uppercase());
    #[cfg(unix)]
    let suffix = suffix.to_owned();
    Ok((file_identity(anchor)?, suffix))
}

pub(super) fn resolve(
    base: &Path,
    bindings: &BTreeMap<String, PathBuf>,
    selected: &str,
) -> Result<PathBuf> {
    let mut targets = BTreeMap::new();
    let mut database = None;
    for (id, file) in bindings {
        if file.as_os_str().is_empty() {
            return Err(Error::InvalidConfiguration(format!(
                "databases.{id}: empty database path"
            )));
        }
        let path = base.join(file);
        let target = destination(&path).map_err(|source| {
            Error::ReadFile {
                path: path.clone(),
                source,
            }
            .at_field(format!("databases.{id}"))
        })?;
        if let Some(other) = targets.insert(target, id) {
            return Err(Error::InvalidConfiguration(format!(
                "databases: {other} and {id} must each use a separate database"
            )));
        }
        if id == selected {
            database = Some(path);
        }
    }
    database.ok_or_else(|| {
        Error::InvalidConfiguration(format!("databases: missing database for {selected}"))
    })
}
