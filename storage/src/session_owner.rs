//! Exclusive process ownership of a session, shared with its outstanding workers.
use std::{
    collections::{HashMap, hash_map::Entry},
    fs::File,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, Weak},
};

use crate::{Error, Result, Storage};

pub(super) type MemoryOwners = Arc<Mutex<HashMap<String, Weak<SessionOwner>>>>;

struct HeldLock {
    file: File,
    owner: Weak<SessionOwner>,
}

impl Drop for HeldLock {
    fn drop(&mut self) {
        // A concurrently spawned child may still have a duplicate descriptor
        // between fork and exec. Release ownership before reopening this path.
        let _ = self.file.unlock();
    }
}

fn owners() -> &'static Mutex<HashMap<PathBuf, HeldLock>> {
    static OWNERS: OnceLock<Mutex<HashMap<PathBuf, HeldLock>>> = OnceLock::new();
    OWNERS.get_or_init(Mutex::default)
}

#[derive(Debug)]
pub struct SessionOwner {
    id: String,
    lock_path: Option<PathBuf>,
    access: std::sync::atomic::AtomicUsize,
}

impl SessionOwner {
    pub fn session_id(&self) -> &str {
        &self.id
    }
}

/// Unique foreground capability; background operations only share the file lease.
pub struct ForegroundOwner(Arc<SessionOwner>);

impl ForegroundOwner {
    pub fn claim(owner: Arc<SessionOwner>) -> Result<Self> {
        use std::sync::atomic::Ordering;
        if owner
            .access
            .compare_exchange(0, usize::MAX, Ordering::AcqRel, Ordering::Acquire)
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
        self.0.access.store(0, std::sync::atomic::Ordering::Release);
    }
}

/// Registers a standalone native-history/base call for the lifetime of its backend lease.
pub struct StandaloneUse(Arc<SessionOwner>);
impl StandaloneUse {
    pub fn claim(owner: Arc<SessionOwner>) -> Result<Self> {
        use std::sync::atomic::Ordering;
        owner
            .access
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                count.checked_add(1).filter(|&next| next != usize::MAX)
            })
            .map_err(|_| Error::SessionBusy(owner.id.clone()))?;
        Ok(Self(owner))
    }
}
impl Drop for StandaloneUse {
    fn drop(&mut self) {
        self.0
            .access
            .fetch_sub(1, std::sync::atomic::Ordering::Release);
    }
}

impl Drop for SessionOwner {
    fn drop(&mut self) {
        if let Some(path) = &self.lock_path {
            let mut owners = owners().lock().expect("session owner mutex poisoned");
            if owners
                .get(path)
                .is_some_and(|held| std::ptr::eq(held.owner.as_ptr(), self))
            {
                owners.remove(path);
            }
        }
    }
}

impl Storage {
    pub fn own_session(&self, id: &str) -> Result<Arc<SessionOwner>> {
        if self.path() == Path::new(":memory:") {
            let mut owners = self.memory_owners.lock().expect("memory owners poisoned");
            if let Some(owner) = owners.get(id).and_then(Weak::upgrade) {
                return Ok(owner);
            }
            owners.retain(|_, owner| owner.strong_count() > 0);
            let owner = Arc::new(SessionOwner {
                id: id.into(),
                lock_path: None,
                access: 0.into(),
            });
            owners.insert(id.into(), Arc::downgrade(&owner));
            return Ok(owner);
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
        let mut owners = owners().lock().expect("session owner mutex poisoned");
        let held = match owners.entry(path.clone()) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let file = File::options()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(&path)?;
                match file.try_lock() {
                    Ok(()) => {}
                    Err(std::fs::TryLockError::WouldBlock) => {
                        return Err(Error::SessionBusy(id.into()));
                    }
                    Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
                }
                entry.insert(HeldLock {
                    file,
                    owner: Weak::new(),
                })
            }
        };
        if let Some(owner) = held.owner.upgrade() {
            return Ok(owner);
        }
        // If the previous last reference is already dropping, transfer the open
        // file in place. Its destructor checks identity before removing the entry.
        let owner = Arc::new(SessionOwner {
            id: id.into(),
            lock_path: Some(path),
            access: 0.into(),
        });
        held.owner = Arc::downgrade(&owner);
        Ok(owner)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn last_owner_unlocks_even_with_a_duplicated_descriptor() {
        let root = std::env::temp_dir().join(uuid::Uuid::now_v7().to_string());
        std::fs::create_dir(&root).unwrap();
        let storage = Storage::open(root.join("db")).await.unwrap();
        let owner = storage.own_session("test").unwrap();
        let duplicate = owners().lock().unwrap()[owner.lock_path.as_ref().unwrap()]
            .file
            .try_clone()
            .unwrap();
        drop(owner);
        let next = storage.own_session("test").unwrap();
        drop((next, duplicate, storage));
        std::fs::remove_dir_all(root).unwrap();
    }
}
