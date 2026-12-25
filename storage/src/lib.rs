//! Persistence facade sharing one SQLite connection across all operations.

use nekos_storage_schema::{DatabaseState, SQL, VERSION};
use std::path::Path;
use tokio_rusqlite::Connection;

mod attempts;
mod backend;
mod cache;
mod commit;
mod derived;
pub use derived::DerivedDocuments;
mod documents;
mod history;
mod session_owner;
mod sessions;
pub use session_owner::{ForegroundOwner, SessionOwner};
pub use sessions::{PlayerChange, SessionSummary};

#[derive(Clone)]
pub struct Storage {
    connection: Connection,
    memory_owners: session_owner::MemoryOwners,
    path: std::path::PathBuf,
}

impl Storage {
    pub async fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if path.exists() {
            // A writable SQLite open/close can recover journals or checkpoint WAL.
            // Refuse incompatible files through a read-only connection first.
            let probe = Connection::open_with_flags(
                path,
                tokio_rusqlite::rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .await?;
            let compatibility = probe
                .call_raw(|db| compatible_state(db).map(|_| ()))
                .await?;
            probe.close().await?;
            compatibility?;
        }
        let connection = Connection::open(path).await?;
        connection.call_raw(initialize).await??;
        Ok(Self {
            connection,
            memory_owners: session_owner::MemoryOwners::default(),
            path: if path == Path::new(":memory:") {
                path.into()
            } else {
                path.canonicalize()?
            },
        })
    }
    pub async fn open_in_memory() -> Result<Self> {
        let connection = Connection::open_in_memory().await?;
        connection.call_raw(initialize).await??;
        Ok(Self {
            connection,
            memory_owners: session_owner::MemoryOwners::default(),
            path: std::path::PathBuf::from(":memory:"),
        })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
}

fn initialize(db: &mut tokio_rusqlite::rusqlite::Connection) -> Result<()> {
    let state = compatible_state(db)?;
    db.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; PRAGMA foreign_keys = ON;",
    )?;
    if state == DatabaseState::Empty {
        let tx =
            db.transaction_with_behavior(tokio_rusqlite::rusqlite::TransactionBehavior::Immediate)?;
        // Another opener may have initialized this file while we acquired the lock.
        match nekos_storage_schema::inspect(&tx)? {
            DatabaseState::Empty => {
                tx.execute_batch(SQL)?;
                nekos_storage_schema::validate(&tx)?;
                tx.pragma_update(None, "user_version", VERSION)?;
            }
            DatabaseState::Current => nekos_storage_schema::validate(&tx)?,
            state => require_compatible(state)?,
        }
        tx.commit()?;
    }
    Ok(())
}

fn compatible_state(db: &tokio_rusqlite::rusqlite::Connection) -> Result<DatabaseState> {
    let state = nekos_storage_schema::inspect(db)?;
    require_compatible(state)?;
    if state == DatabaseState::Current {
        nekos_storage_schema::validate(db).map_err(|error| {
            Error::IncompatibleDatabaseSchema(format!(
                "database declares layout version {VERSION} but its current schema is invalid: {error}"
            ))
        })?;
    }
    Ok(state)
}

fn require_compatible(state: DatabaseState) -> Result<()> {
    let reason = match state {
        DatabaseState::Empty | DatabaseState::Current => return Ok(()),
        DatabaseState::Legacy => "this database needs an explicit layout migration; stop the runtime and run nekos-storage-migrate check --database PATH, then nekos-storage-migrate apply --database PATH".to_owned(),
        DatabaseState::UnsupportedVersion(version) => format!(
            "database layout version {version} is unsupported; this runtime supports {VERSION}; use the matching runtime/tool version"
        ),
        DatabaseState::Unrecognized => "unrecognized database layout; use a new database path or inspect the file with the matching migration tool".to_owned(),
        DatabaseState::RemovedDirector => "this database uses the removed Director schema; use a new database path (the old file was not modified)".to_owned(),
    };
    Err(Error::IncompatibleDatabaseSchema(reason))
}

#[cfg(test)]
mod numeric_tests;

mod error;
pub use error::{Error, Result};
