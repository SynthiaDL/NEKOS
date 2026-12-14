//! Exclusive process ownership of a session, shared with its outstanding workers.
use std::{
    collections::HashSet,
    fs::File,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use crate::{Error, Result, Storage};

pub(super) type MemoryOwners = Arc<Mutex<HashSet<String>>>;

#[derive(Debug)]
enum DatabaseLease {
    File { database: PathBuf, lock: File },
    Memory(MemoryOwners),
}

#[derive(Debug)]
pub struct SessionOwner {
    id: String,
    database: DatabaseLease,
    foreground: std::sync::atomic::AtomicBool,
}

impl SessionOwner {
    pub fn session_id(&self) -> &str {
        &self.id
    }

    pub fn check(&self, storage: &Storage, id: &str) -> Result<()> {
        let same_database = match &self.database {
            DatabaseLease::File { database, .. } => database == storage.path(),
            DatabaseLease::Memory(owners) => Arc::ptr_eq(owners, &storage.memory_owners),
        };
        if self.id != id || !same_database {
            return Err(Error::SessionOwnershipMismatch(id.to_owned()));
        }
        Ok(())
    }
}

/// Unique foreground capability; background operations only share the file lease.
pub struct ForegroundOwner(Arc<SessionOwner>);

impl ForegroundOwner {
    pub fn claim(owner: Arc<SessionOwner>) -> Result<Self> {
        use std::sync::atomic::Ordering;
        if owner
            .foreground
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(Error::SessionBusy(owner.id.clone()));
        }
        Ok(Self(owner))
    }
    pub fn owner(&self) -> &Arc<SessionOwner> {
        &self.0
    }
}
impl Drop for ForegroundOwner {
    fn drop(&mut self) {
        self.0
            .foreground
            .store(false, std::sync::atomic::Ordering::Release);
    }
}

impl Drop for SessionOwner {
    fn drop(&mut self) {
        match &self.database {
            DatabaseLease::File { lock, .. } => {
                let _ = lock.unlock();
            }
            DatabaseLease::Memory(owners) => {
                owners
                    .lock()
                    .expect("memory owners poisoned")
                    .remove(&self.id);
            }
        }
    }
}

impl Storage {
    pub fn own_session(&self, id: &str) -> Result<Arc<SessionOwner>> {
        if self.path() == Path::new(":memory:") {
            if !self
                .memory_owners
                .lock()
                .expect("memory owners poisoned")
                .insert(id.to_owned())
            {
                return Err(Error::SessionBusy(id.to_owned()));
            }
            return Ok(Arc::new(SessionOwner {
                id: id.to_owned(),
                database: DatabaseLease::Memory(self.memory_owners.clone()),
                foreground: false.into(),
            }));
        }
        let mut path = self.path().as_os_str().to_owned();
        // Canonical session UUIDs fit directly in a portable filename. Replay
        // clients may supply long or filesystem-unsafe authority IDs.
        if id.len() <= 64
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            path.push(format!(".session-{id}.lock"));
        } else {
            path.push(format!(
                ".session-_{:032x}.lock",
                xxhash_rust::xxh3::xxh3_128(id.as_bytes())
            ));
        }
        let path = PathBuf::from(path);
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(Error::SessionBusy(id.to_owned()));
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
        }
        Ok(Arc::new(SessionOwner {
            id: id.to_owned(),
            database: DatabaseLease::File {
                database: self.path().to_owned(),
                lock: file,
            },
            foreground: false.into(),
        }))
    }
}

#[cfg(test)]
#[path = "session_owner_tests.rs"]
mod tests;
