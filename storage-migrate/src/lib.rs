//! Explicit offline migration entry points. Stop the runtime before applying migrations.
mod migrations;

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
pub use nekos_storage_schema::DatabaseState;
use nekos_storage_schema::{SQL, VERSION, inspect, rusqlite, validate};
use rusqlite::{Connection, MAIN_DB, OpenFlags};

/// Inspect an existing database without creating it or changing SQLite settings.
/// A current version marker also requires the complete active table/column contract.
pub fn check(path: impl AsRef<Path>) -> Result<DatabaseState> {
    let path = path.as_ref();
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("open database {} for inspection", path.display()))?;
    let state = inspect(&db).context("inspect database layout")?;
    if state == DatabaseState::Current {
        validate(&db).context("validate current database layout")?;
    }
    Ok(state)
}

/// Migrate an existing supported database, keeping a consistent full backup beside it.
///
/// Historical stages retain their transaction boundaries. If a stage fails, earlier
/// stages may already be committed; the reported backup contains the original database.
pub fn apply(path: impl AsRef<Path>) -> Result<()> {
    let path = path.as_ref();
    let state = check(path)?;
    match state {
        DatabaseState::Current => return Ok(()),
        DatabaseState::Legacy => {}
        state => bail!("database cannot be migrated: {state:?}"),
    }
    let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .with_context(|| format!("open existing database {} for migration", path.display()))?;
    if inspect(&db).context("recheck database layout before migration")? != state {
        bail!(
            "database layout changed after inspection; stop concurrent processes before migrating"
        );
    }
    let backup = backup_database(&db, path)?;
    eprintln!("Database backup: {}", backup.display());
    let result = (|| -> Result<()> {
        let version: i32 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version == 0 {
            migrations::migrate(&mut db).context("historical migration stage failed")?;
        }
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if version < 2 {
            tx.execute_batch(
                "ALTER TABLE scenes DROP COLUMN character_canon;
             DROP TABLE character_canon;
             DELETE FROM activity_planner_steps;
             DELETE FROM backend_conversations;
             DELETE FROM backend_prefix_caches;",
            )
            .context("remove character canon from database layout")?;
        }
        if version < 3 {
            tx.execute_batch(
                "UPDATE initial_documents SET kind='nekos.planning' WHERE kind='nekos.world';
                 UPDATE commit_documents SET kind='nekos.planning' WHERE kind='nekos.world';",
            )
            .context("rename planning-state documents")?;
        }
        if version < 4 {
            tx.execute_batch(
                "CREATE TABLE prepared_results (
                     run_key TEXT PRIMARY KEY,
                     request_json TEXT NOT NULL,
                     output_json TEXT NOT NULL
                 );
                 INSERT INTO prepared_results(run_key, request_json, output_json)
                     SELECT run_key, request_json, output_json
                     FROM activity_planner_steps
                     WHERE step_index = 0;
                 DROP TABLE activity_planner_steps;
                 ALTER TABLE scenes RENAME COLUMN in_world_time TO initial_time;
                 ALTER TABLE generation_stages RENAME COLUMN provider TO backend;",
            )
            .context("upgrade prepared results, scene initial time, and stage backend columns")?;
        }
        if version < 5 {
            tx.execute_batch("ALTER TABLE generation_stages ADD COLUMN input TEXT;")
                .context("add input column to generation_stages")?;
        }
        if version < 6 {
            tx.execute_batch(
                "ALTER TABLE generation_attempts ADD COLUMN kind TEXT NOT NULL DEFAULT 'turn';",
            )
            .context("add kind column to generation_attempts")?;
        }
        tx.execute_batch(SQL)?;
        validate(&tx).context("validate migrated database layout")?;
        if tx.prepare("PRAGMA foreign_key_check")?.exists([])? {
            bail!("migrated database contains invalid foreign key references");
        }
        tx.pragma_update(None, "user_version", VERSION)?;
        tx.commit()?;
        Ok(())
    })();
    result.with_context(|| {
        format!(
            "migration failed; earlier stages may have committed; original database backup: {}",
            backup.display()
        )
    })
}

fn backup_database(db: &Connection, path: &Path) -> Result<PathBuf> {
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    for counter in 0..1000 {
        let mut filename: OsString = path.as_os_str().to_owned();
        filename.push(format!(".pre-migration-{timestamp}-{counter}.sqlite3"));
        let backup = PathBuf::from(filename);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&backup) {
            Ok(file) => drop(file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error).context("reserve database backup file"),
        }
        if let Err(error) = db.backup(MAIN_DB, &backup, None) {
            let _ = std::fs::remove_file(&backup);
            return Err(error).context("create consistent SQLite backup before migration");
        }
        return Ok(backup);
    }
    bail!("could not allocate a unique database backup filename")
}
