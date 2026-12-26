//! Explicit offline migration entry points. Stop the runtime before applying migrations.
mod data;
mod migrations;
mod planning;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
pub use nekos_storage_schema::DatabaseState;
use nekos_storage_schema::{SQL, VERSION, inspect, rusqlite, validate};
use rusqlite::{Connection, MAIN_DB, OpenFlags};

/// Inspect only the SQL layout without creating the database or changing SQLite settings.
/// Use [`audit`] to inspect supported persistent data formats as well.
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

/// Persistent-format inspection is separate from the business-neutral layout status.
#[derive(Debug)]
pub struct Inspection {
    pub layout: DatabaseState,
    pub data_checked: bool,
    pub legacy_records: usize,
    pub legacy_locations: Vec<String>,
    pub reset_required: Vec<String>,
    pub issues: Vec<String>,
    pub opaque_documents: Vec<String>,
}
/// Validated, bijective, non-chaining mapping for renaming persisted ADV expression IDs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpressionRenames {
    map: BTreeMap<String, String>,
}

impl ExpressionRenames {
    pub fn none() -> Self {
        Self {
            map: BTreeMap::new(),
        }
    }

    pub fn parse_pairs(entries: impl IntoIterator<Item = String>) -> Result<Self> {
        let mut pairs = Vec::new();
        for entry in entries {
            let (old, new) = entry
                .split_once('=')
                .with_context(|| format!("invalid expression rename `{entry}`: expected OLD=NEW"))?;
            ensure!(
                !new.contains('='),
                "invalid expression rename `{entry}`: expected single `=`"
            );
            pairs.push((old.to_owned(), new.to_owned()));
        }
        Self::from_pairs(pairs)
    }

    pub fn from_pairs(pairs: impl IntoIterator<Item = (String, String)>) -> Result<Self> {
        let mut map = BTreeMap::new();
        let mut targets = BTreeSet::new();
        for (old, new) in pairs {
            ensure!(
                data::is_expression_id(&old),
                "invalid source expression id `{old}`"
            );
            ensure!(
                data::is_expression_id(&new),
                "invalid target expression id `{new}`"
            );
            ensure!(old != new, "expression rename `{old}={new}` is a no-op");
            ensure!(
                !map.contains_key(&old),
                "duplicate source expression id `{old}`"
            );
            ensure!(
                targets.insert(new.clone()),
                "duplicate target expression id `{new}`"
            );
            map.insert(old, new);
        }
        for target in &targets {
            ensure!(
                !map.contains_key(target),
                "chained expression rename involving `{target}` is not allowed"
            );
        }
        Ok(Self { map })
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub(crate) fn get(&self, id: &str) -> Option<&str> {
        self.map.get(id).map(String::as_str)
    }
}

#[derive(Debug, Clone)]
pub struct MigrationOptions {
    pub reset_unverified_activities: bool,
    pub expression_renames: ExpressionRenames,
}
#[derive(Debug)]
pub struct MigrationReport {
    pub changed_records: usize,
    pub reset_locations: Vec<String>,
    pub backup: Option<PathBuf>,
    pub invalidated_caches: std::collections::BTreeMap<String, u64>,
    pub materialized_documents: usize,
}

pub fn audit(path: impl AsRef<Path>) -> Result<Inspection> {
    audit_with_options(
        path,
        &MigrationOptions {
            reset_unverified_activities: false,
            expression_renames: ExpressionRenames::none(),
        },
    )
}

pub fn audit_with_options(
    path: impl AsRef<Path>,
    options: &MigrationOptions,
) -> Result<Inspection> {
    let layout = check(path.as_ref())?;
    let db = Connection::open_with_flags(path.as_ref(), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let version: i32 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let data_checked =
        matches!(layout, DatabaseState::Current | DatabaseState::Legacy) && version >= 6;
    let inspected = if data_checked {
        data::inspect_with_options(&db, &options.expression_renames)?
    } else {
        data::DataInspection::default()
    };
    Ok(Inspection {
        layout,
        data_checked,
        legacy_records: inspected.legacy_records,
        legacy_locations: inspected.legacy_locations,
        reset_required: inspected.reset_required,
        issues: inspected.issues,
        opaque_documents: inspected.opaque_documents,
    })
}

/// Apply with the non-destructive default: unverified legacy activities require explicit reset.
pub fn apply(path: impl AsRef<Path>) -> Result<()> {
    apply_with_options(
        path,
        &MigrationOptions {
            reset_unverified_activities: false,
            expression_renames: ExpressionRenames::none(),
        },
    )
    .map(|_| ())
}

/// Migrate an existing supported database, keeping a consistent full backup beside it.
///
/// Historical stages retain their transaction boundaries. If a stage fails, earlier
/// stages may already be committed; the reported backup contains the original database.
pub fn apply_with_options(
    path: impl AsRef<Path>,
    options: &MigrationOptions,
) -> Result<MigrationReport> {
    let path = path.as_ref();
    let inspection = audit_with_options(path, options)?;
    let state = inspection.layout;
    match state {
        DatabaseState::Current
            if inspection.legacy_records == 0 && inspection.issues.is_empty() =>
        {
            return Ok(MigrationReport {
                changed_records: 0,
                reset_locations: vec![],
                backup: None,
                invalidated_caches: std::collections::BTreeMap::new(),
                materialized_documents: 0,
            });
        }
        DatabaseState::Current | DatabaseState::Legacy => {}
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
    let result = (|| -> Result<MigrationReport> {
        let version: i32 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version == 0 {
            migrations::migrate(&mut db).context("historical migration stage failed")?;
        }
        let foreign_keys: bool = db.query_row("PRAGMA foreign_keys", [], |row| row.get(0))?;
        if version < 12 {
            // Rebuilding `sessions` to remove its `scenes(id)` FK requires foreign key enforcement
            // disabled outside the transaction; explicit `PRAGMA foreign_key_check` guards both
            // before dropping `scenes` and before commit.
            db.pragma_update(None, "foreign_keys", false)?;
        }
        let tx_result = (|| -> Result<MigrationReport> {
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
            if version < 8 {
                migrations::migrate_v7_to_v8(&tx)
                    .context("add external CLI audit columns to generation_stages")?;
            }
            if version < 9 {
                migrations::migrate_v8_to_v9(&tx)
                    .context("add context limit audit columns to generation_stages")?;
            }
            if version < 10 {
                migrations::migrate_v9_to_v10(&tx).context("add base synchronization identity")?;
            }
            let mut pre_cleared_caches = std::collections::BTreeMap::<String, u64>::new();
            if version < 11 {
                for (category, query) in [
                    (
                        "backend_conversations",
                        "SELECT count(*) FROM backend_conversations",
                    ),
                    (
                        "backend_prefix_caches",
                        "SELECT count(*) FROM backend_prefix_caches",
                    ),
                ] {
                    let count: u64 = tx.query_row(query, [], |r| r.get(0))?;
                    pre_cleared_caches.insert(category.to_owned(), count);
                }
                migrations::migrate_v10_to_v11(&tx)
                    .context("upgrade prefix cache audit columns and clear ephemeral cache tables")?;
            }
            if version < 12 {
                if tx.prepare("PRAGMA foreign_key_check")?.exists([])? {
                    bail!("migrated database contains invalid foreign key references");
                }
                migrations::migrate_v11_to_v12(&tx)
                    .context("snapshot scenes onto sessions and remove scenes table")?;
            }
            let mut conversation_updates = 0usize;
            if version < 13 {
                migrations::migrate_v12_to_v13(&tx)
                    .context("backfill sealed_prefix_count on backend conversations")?;
            }
            if version < 14 {
                let outcome = migrations::migrate_v13_to_v14(&tx)
                    .context("remove sealed_prefix_count and retire legacy antigravity sessions")?;
                conversation_updates = outcome.updated_rows;
                if outcome.removed_antigravity > 0 {
                    *pre_cleared_caches
                        .entry("backend_conversations".to_owned())
                        .or_default() += outcome.removed_antigravity;
                }
            }
            let mut stage_cache_updates = 0usize;
            if version < 15 {
                stage_cache_updates = migrations::migrate_v14_to_v15(&tx)
                    .context("clear legacy implicit_cross_session cache_strategy values")?;
            }
            tx.execute_batch(SQL)?;
            validate(&tx).context("validate migrated database layout")?;
            let mut report = data::migrate(
                &tx,
                version < 12,
                options.reset_unverified_activities,
                &options.expression_renames,
            )
            .context("migrate persistent data formats")?;
            report.changed_records += conversation_updates + stage_cache_updates;
            for (category, count) in pre_cleared_caches {
                *report.invalidated_caches.entry(category).or_default() += count;
            }
            if tx.prepare("PRAGMA foreign_key_check")?.exists([])? {
                bail!("migrated database contains invalid foreign key references");
            }
            tx.pragma_update(None, "user_version", VERSION)?;
            tx.commit()?;
            Ok(report)
        })();
        let restored = db
            .pragma_update(None, "foreign_keys", foreign_keys)
            .context("restore SQLite foreign_keys pragma");
        tx_result.and_then(|report| restored.map(|()| report))
    })();
    let mut report = result.with_context(|| {
        format!(
            "migration failed; earlier stages may have committed; original database backup: {}",
            backup.display()
        )
    })?;
    report.backup = Some(backup);
    Ok(report)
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
