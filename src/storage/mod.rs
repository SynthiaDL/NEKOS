//! Persistence facade sharing one SQLite connection across all operations.

use migrations::table_exists;
use std::path::Path;
use tokio_rusqlite::Connection;

mod attempts;
mod backend;
mod cache;
mod commit;
mod derived;
mod documents;
mod history;
mod migrations;
mod sessions;

#[derive(Clone)]
pub struct Storage {
    connection: Connection,
}

impl Storage {
    pub async fn open(path: impl AsRef<Path>) -> Result<Self> {
        let connection = Connection::open(path).await?;
        let legacy_director = connection
            .call(|db| table_exists(db, "director_decisions"))
            .await?;
        if legacy_director {
            return Err(Error::IncompatibleDatabaseSchema(
                "this database uses the removed Director schema; use --database with a new path (the old file was not modified)".into(),
            ));
        }
        let storage = Self { connection };
        storage.migrate().await?;
        Ok(storage)
    }
}

#[cfg(test)]
mod numeric_tests;

mod error;
pub use error::{Error, Result};
