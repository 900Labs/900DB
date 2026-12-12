//! The metadata store engine: open, migrate (atomically), backup, recover,
//! and refuse downgrades (SPRINT-025 / M1 packet 9 part 1, BUILD-SPEC §4.4),
//! plus the typed non-secret APIs over the v2 schema (SPRINT-026 / part 2).
//!
//! Transaction strategy: every migration runs as
//! `BEGIN; <migration script>; INSERT INTO meta_migrations ...; COMMIT` on
//! one [`rusqlite::Connection`], so the schema change and the version bump
//! commit together or not at all. Migration scripts must be plain SQL
//! scripts without their own transaction statements (the production set is
//! fixed in code and complies).
//!
//! Backup path construction: the pre-migration snapshot is produced with
//! `VACUUM INTO ?1`, binding the native-constructed
//! `<dir>/backups/900db-meta-v<N>.db` path as a bound parameter — no SQL
//! string interpolation, no user input reaches the statement. If a backup
//! file for the same pre-migration version already exists (a previous
//! attempt failed and rolled back), it is removed first: the live database
//! is still at that version, so the replacement snapshot is
//! content-equivalent and a retry can never deadlock on its own backup.
//!
//! Recovery: corrupt SQLite contents or incompatible bookkeeping trigger
//! preservation of the database and its sidecars under `<dir>/recovery/`
//! before replacement. Operational failures refuse the open.
//!
//! Concurrency: one store instance per process is the wiring assumption
//! (part 2 wires exactly one into the desktop app); sequential reopen is
//! smoke-tested, cross-process locking is not attempted.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, ErrorCode, OpenFlags};

use crate::error::MetaError;
use crate::recovery::{
    archive_corrupt, create_private_file, present_sidecars, probe_copy, regular_file_exists,
    retire_live_family, sync_directory,
};

/// Fixed file name of the metadata database inside the injected directory.
pub const DB_FILE_NAME: &str = "900db-meta.db";
/// Fixed directory name holding pre-migration backups.
pub const BACKUPS_DIR_NAME: &str = "backups";
/// Fixed directory name holding preserved corrupt originals.
pub const RECOVERY_DIR_NAME: &str = "recovery";

const BACKUP_FILE_PREFIX: &str = "900db-meta-v";
const BOOKKEEPING_TABLE: &str = "meta_migrations";
static STARTUP_LOCK: Mutex<()> = Mutex::new(());

/// The production migration set: v1 = migration bookkeeping, v2 = the first
/// real schema (preferences/drafts/history tables, SPRINT-026 / M1 packet 9
/// part 2) — the first production exercise of backup-before-migration. The
/// tables are non-secret by construction (no credential field exists), and
/// every table is bounded: history rows by [`HISTORY_CAP`], the draft slot
/// by its `CHECK (id = 1)` single-row constraint, and every stored string by
/// the input ceilings below.
static PROD_MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "bookkeeping",
        up: "CREATE TABLE meta_migrations (\
             version INTEGER PRIMARY KEY,\
             applied_at INTEGER NOT NULL\
             );",
    },
    Migration {
        version: 2,
        name: "preferences-drafts-history",
        up: "CREATE TABLE preferences (\
             key TEXT PRIMARY KEY,\
             value TEXT NOT NULL,\
             updated_at INTEGER NOT NULL\
             );\
             CREATE TABLE drafts (\
             id INTEGER PRIMARY KEY CHECK (id = 1),\
             text TEXT NOT NULL,\
             updated_at INTEGER NOT NULL\
             );\
             CREATE TABLE history (\
             id INTEGER PRIMARY KEY AUTOINCREMENT,\
             sql TEXT NOT NULL,\
             kind TEXT NOT NULL,\
             outcome TEXT NOT NULL,\
             executed_at INTEGER NOT NULL\
             );",
    },
];

/// Maximum retained history rows (BUILD-SPEC §3.1: history is local,
/// capped, user-controllable). Enforced on EVERY append: the insert and the
/// evict-oldest-beyond-cap delete commit in ONE transaction.
pub const HISTORY_CAP: usize = 100;
/// Maximum number of distinct preference keys (bounds table growth; a
/// refusal leaves the table untouched and updating existing keys still
/// works).
pub const PREFERENCES_CAP: usize = 100;
/// Maximum preference key length in characters.
pub const PREFERENCE_KEY_MAX: usize = 128;
/// Maximum preference value size in bytes (8 KiB).
pub const PREFERENCE_VALUE_MAX: usize = 8 * 1024;
/// Maximum draft text size in bytes (64 KiB — the single M1 query-tab slot).
pub const DRAFT_TEXT_MAX: usize = 64 * 1024;
/// Maximum history statement size in bytes (64 KiB — the same ceiling the
/// native execution paths apply to a statement before it can execute).
pub const HISTORY_SQL_MAX: usize = 64 * 1024;
/// Maximum history `kind` label length in bytes (native classifier tags).
pub const HISTORY_KIND_MAX: usize = 32;
/// Maximum history `outcome` label length in bytes (native outcome tags).
pub const HISTORY_OUTCOME_MAX: usize = 64;

/// One schema migration: `up` is a plain SQL script (no transaction
/// statements; the engine wraps script + version bump in one transaction).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Migration {
    /// Contiguous ladder position, starting at 1.
    pub version: u32,
    /// Short stable name for diagnostics.
    pub name: &'static str,
    /// The forward-only script applied inside the version's transaction.
    pub up: &'static str,
}

/// Honest classification of what happened at open time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartupKind {
    /// No prior store existed (absent or schema-empty file); the full
    /// migration ladder was applied with no backup.
    Fresh,
    /// An existing, classified store was opened (pending migrations, if any,
    /// were applied after a backup).
    Opened,
    /// The existing file was corrupt or had incompatible bookkeeping. The
    /// original was preserved at `backup_of` with any matching SQLite
    /// sidecars and a fresh store was built. The path stays native.
    Recovered { backup_of: PathBuf },
}

/// The result of opening a store: the live store handle plus the honest
/// startup classification.
#[derive(Debug)]
pub struct OpenOutcome {
    /// The open store. The SQLite connection closes when the store drops.
    pub store: MetaStore,
    /// What happened at open time.
    pub startup: StartupKind,
}

/// One executed-statement history row (SPRINT-026). Non-secret by
/// construction: the user's own statement text plus the native classifier's
/// kind tag, the native outcome tag, and the execution time. There is no
/// credential-, path-, or connection-shaped field, and no API of this crate
/// carries one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    /// The exact statement text that executed (user's own SQL; local,
    /// capped, clearable, never auto-executed).
    pub sql: String,
    /// Native classifier kind tag: `read`, `data_write`, or `schema_change`.
    pub kind: String,
    /// Native outcome tag: `succeeded` or `failed`.
    pub outcome: String,
    /// Unix time (seconds) of the append.
    pub executed_at: i64,
}

/// An opened 900DB metadata store (its own SQLite database file).
///
/// The connection stays open for the store's lifetime and closes on drop.
/// Wiring assumption: a single instance per process (part 2); sequential
/// reopen between instances is supported and tested.
pub struct MetaStore {
    conn: Connection,
}

impl fmt::Debug for MetaStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Intentionally opaque: never prints paths or connection state.
        f.write_str("MetaStore { .. }")
    }
}

impl MetaStore {
    /// Opens (or creates) the store at `<dir>/900db-meta.db` with the fixed
    /// production migration set. `dir` is created (with parents) if absent.
    pub fn open(dir: &Path) -> Result<OpenOutcome, MetaError> {
        Self::open_with_migrations(dir, PROD_MIGRATIONS)
    }

    /// TEST-ONLY opening with a caller-supplied migration ladder so tests
    /// can exercise arbitrary N-1→N version transitions. Shares the exact
    /// engine used by [`MetaStore::open`]; the production set is the private
    /// `PROD_MIGRATIONS` constant and cannot be influenced through this
    /// entry point.
    #[doc(hidden)]
    pub fn open_with_migrations(
        dir: &Path,
        migrations: &[Migration],
    ) -> Result<OpenOutcome, MetaError> {
        validate_migration_set(migrations)?;
        let _startup = STARTUP_LOCK
            .lock()
            .map_err(|_| MetaError::IoFailed("lock-store-startup"))?;
        fs::create_dir_all(dir).map_err(|_| MetaError::IoFailed("create-store-directory"))?;
        let db_path = dir.join(DB_FILE_NAME);
        if !regular_file_exists(&db_path)? {
            let store = open_fresh(&db_path, migrations)?;
            return Ok(OpenOutcome {
                store,
                startup: StartupKind::Fresh,
            });
        }
        let sidecars = present_sidecars(&db_path)?;
        if !sidecars.is_empty() {
            // SQLite may replay a hot rollback journal, or checkpoint and
            // remove WAL files on close. Decide whether recovery is needed
            // using a copy so those actions cannot change the original set.
            let archived = archive_if_corrupt(dir, &db_path, &sidecars, migrations)?;
            if let Some(archived) = archived {
                return replace_corrupt(&db_path, archived, &sidecars, migrations);
            }
        }
        let Some(mut conn) = open_existing(&db_path)? else {
            return if sidecars.is_empty() {
                recover(dir, &db_path, migrations)
            } else {
                Err(MetaError::Unreadable)
            };
        };
        match classify_existing(&conn, migrations)? {
            Existing::Empty => {
                // Brand-new file (e.g. created by a crashed open before v1
                // committed): apply the ladder from scratch, no backup.
                apply_all(&mut conn, migrations)?;
                Ok(OpenOutcome {
                    store: MetaStore { conn },
                    startup: StartupKind::Fresh,
                })
            }
            Existing::Recorded { version, count } => {
                if count < migrations.len() {
                    backup_before_migration(&mut conn, dir, version)?;
                    for migration in &migrations[count..] {
                        apply_migration(&mut conn, migration)?;
                    }
                }
                Ok(OpenOutcome {
                    store: MetaStore { conn },
                    startup: StartupKind::Opened,
                })
            }
            Existing::Corrupt => {
                // Replacement requires the SQLite handle to be closed (in
                // particular, it can block removal on Windows).
                conn.close().map_err(|_| MetaError::PreserveFailed)?;
                if sidecars.is_empty() {
                    recover(dir, &db_path, migrations)
                } else {
                    // The live contents differ from the successful copy
                    // probe. Require a retry before taking destructive steps.
                    Err(MetaError::Unreadable)
                }
            }
        }
    }

    /// The recorded versions, ascending (e.g. `[1, 2]`). Fails with
    /// [`MetaError::Unreadable`] if the bookkeeping cannot be read
    /// consistently (external tampering); the store never guesses.
    pub fn applied_versions(&self) -> Result<Vec<u32>, MetaError> {
        let mut statement = self
            .conn
            .prepare(&format!(
                "SELECT version FROM {BOOKKEEPING_TABLE} ORDER BY version"
            ))
            .map_err(|_| MetaError::Unreadable)?;
        let rows = statement
            .query_map([], |row| row.get::<_, i64>(0))
            .map_err(|_| MetaError::Unreadable)?;
        let mut versions = Vec::new();
        for row in rows {
            let version = row.map_err(|_| MetaError::Unreadable)?;
            if !(1..=i64::from(u32::MAX)).contains(&version) {
                return Err(MetaError::Unreadable);
            }
            versions.push(version as u32);
        }
        if versions.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(MetaError::Unreadable);
        }
        Ok(versions)
    }

    /// The highest applied version (0 if none is recorded).
    pub fn current_version(&self) -> Result<u32, MetaError> {
        Ok(self.applied_versions()?.pop().unwrap_or(0))
    }

    // ------------------------------------------------------------------
    // SPRINT-026 (M1 packet 9 part 2): typed, non-secret, bounded APIs.
    // ------------------------------------------------------------------

    /// Store or update one preference (`key` -> `value`). Refusals are
    /// distinct, honest, and never echo the oversized content: key length is
    /// bounded in characters, value size in bytes, and the table is bounded
    /// in rows ([`PREFERENCES_CAP`]; a full table refuses NEW keys but still
    /// updates existing ones). The count probe and the upsert run inside ONE
    /// transaction (SPRINT-026b INFO-3: no count-then-upsert window), so a
    /// refusal stores nothing and the row cap cannot be raced past.
    pub fn set_preference(&mut self, key: &str, value: &str) -> Result<(), MetaError> {
        if key.chars().count() > PREFERENCE_KEY_MAX {
            return Err(MetaError::PreferenceKeyTooLong);
        }
        if value.len() > PREFERENCE_VALUE_MAX {
            return Err(MetaError::PreferenceValueTooLong);
        }
        let read_failed = || MetaError::StoreReadFailed("set-preference");
        let write_failed = || MetaError::StoreWriteFailed("set-preference");
        let tx = self
            .conn
            .transaction()
            .map_err(|_| MetaError::StoreWriteFailed("set-preference"))?;
        let existing: i64 = tx
            .query_row(
                "SELECT count(*) FROM preferences WHERE key = ?1",
                [key],
                |row| row.get(0),
            )
            .map_err(|_| read_failed())?;
        if existing == 0 {
            let total: i64 = tx
                .query_row("SELECT count(*) FROM preferences", [], |row| row.get(0))
                .map_err(|_| read_failed())?;
            if usize::try_from(total).unwrap_or(usize::MAX) >= PREFERENCES_CAP {
                return Err(MetaError::PreferencesFull);
            }
        }
        tx.execute(
            "INSERT INTO preferences (key, value, updated_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT (key) DO UPDATE SET \
             value = excluded.value, updated_at = excluded.updated_at",
            params![key, value, unix_now()],
        )
        .map_err(|_| write_failed())?;
        tx.commit().map_err(|_| write_failed())
    }

    /// All preferences as `(key, value)` pairs, ordered by key
    /// (deterministic). Non-secret by construction: values are bounded
    /// strings this API stored.
    pub fn get_all_preferences(&self) -> Result<Vec<(String, String)>, MetaError> {
        let mut statement = self
            .conn
            .prepare("SELECT key, value FROM preferences ORDER BY key")
            .map_err(|_| MetaError::StoreReadFailed("list-preferences"))?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|_| MetaError::StoreReadFailed("list-preferences"))?;
        let mut out = Vec::new();
        for row in rows {
            let pair = row.map_err(|_| MetaError::StoreReadFailed("list-preferences"))?;
            out.push(pair);
        }
        Ok(out)
    }

    /// Save the single M1 draft slot (one query tab). The slot is a single
    /// row enforced by the schema's `CHECK (id = 1)`; a save replaces the
    /// previous text. Oversized text is refused without echo and the
    /// previous draft survives.
    pub fn save_draft(&self, text: &str) -> Result<(), MetaError> {
        if text.len() > DRAFT_TEXT_MAX {
            return Err(MetaError::DraftTextTooLong);
        }
        self.conn
            .execute(
                "INSERT INTO drafts (id, text, updated_at) VALUES (1, ?1, ?2) \
                 ON CONFLICT (id) DO UPDATE SET \
                 text = excluded.text, updated_at = excluded.updated_at",
                params![text, unix_now()],
            )
            .map_err(|_| MetaError::StoreWriteFailed("save-draft"))?;
        Ok(())
    }

    /// The current draft text, or `None` when nothing was ever saved
    /// (restore is the caller's concern — this crate never executes
    /// anything).
    pub fn load_draft(&self) -> Result<Option<String>, MetaError> {
        match self
            .conn
            .query_row("SELECT text FROM drafts WHERE id = 1", [], |row| {
                row.get::<_, String>(0)
            }) {
            Ok(text) => Ok(Some(text)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(_) => Err(MetaError::StoreReadFailed("load-draft")),
        }
    }

    /// Append one executed-statement history row and enforce
    /// [`HISTORY_CAP`] in the SAME transaction: the insert and the
    /// delete-oldest-beyond-cap commit together or not at all, so a crash
    /// mid-append can never exceed the cap or leave a partial entry.
    /// Oversized statement text or labels are refused without echo.
    pub fn append_history(
        &mut self,
        sql: &str,
        kind: &str,
        outcome: &str,
    ) -> Result<(), MetaError> {
        if sql.len() > HISTORY_SQL_MAX {
            return Err(MetaError::HistorySqlTooLong);
        }
        if kind.len() > HISTORY_KIND_MAX || outcome.len() > HISTORY_OUTCOME_MAX {
            return Err(MetaError::HistoryFieldTooLong);
        }
        let failed = || MetaError::StoreWriteFailed("append-history");
        let tx = self.conn.transaction().map_err(|_| failed())?;
        tx.execute(
            "INSERT INTO history (sql, kind, outcome, executed_at) VALUES (?1, ?2, ?3, ?4)",
            params![sql, kind, outcome, unix_now()],
        )
        .map_err(|_| failed())?;
        tx.execute(
            "DELETE FROM history WHERE id NOT IN (\
             SELECT id FROM history ORDER BY id DESC LIMIT ?1\
             )",
            params![HISTORY_CAP as i64],
        )
        .map_err(|_| failed())?;
        tx.commit().map_err(|_| failed())
    }

    /// The most recent history rows, newest first. `limit` is clamped to
    /// `1..=HISTORY_CAP` (0 means 1; a huge limit means the cap).
    pub fn list_history(&self, limit: usize) -> Result<Vec<HistoryEntry>, MetaError> {
        let clamped = limit.clamp(1, HISTORY_CAP);
        let mut statement = self
            .conn
            .prepare(
                "SELECT sql, kind, outcome, executed_at FROM history \
                 ORDER BY id DESC LIMIT ?1",
            )
            .map_err(|_| MetaError::StoreReadFailed("list-history"))?;
        let rows = statement
            .query_map([clamped as i64], |row| {
                Ok(HistoryEntry {
                    sql: row.get(0)?,
                    kind: row.get(1)?,
                    outcome: row.get(2)?,
                    executed_at: row.get(3)?,
                })
            })
            .map_err(|_| MetaError::StoreReadFailed("list-history"))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|_| MetaError::StoreReadFailed("list-history"))?);
        }
        Ok(out)
    }

    /// Remove every history row (user-controllable, BUILD-SPEC §3.1).
    pub fn clear_history(&self) -> Result<(), MetaError> {
        self.conn
            .execute("DELETE FROM history", [])
            .map_err(|_| MetaError::StoreWriteFailed("clear-history"))?;
        Ok(())
    }
}

/// What an existing database file turned out to be.
enum Existing {
    /// Opens and queries fine, zero non-internal schema objects: treat as
    /// brand-new (full ladder, no backup).
    Empty,
    /// Healthy bookkeeping that matches a prefix of the migration ladder.
    Recorded { version: u32, count: usize },
    /// SQLite corruption, foreign schema, or incompatible bookkeeping.
    Corrupt,
}

/// A migration set must be a contiguous ladder starting at 1 with non-empty
/// names and scripts. (Programming error if violated; fail-closed.)
fn validate_migration_set(migrations: &[Migration]) -> Result<(), MetaError> {
    if migrations.is_empty() {
        return Err(MetaError::InvalidMigrationSet);
    }
    for (index, migration) in migrations.iter().enumerate() {
        if migration.version != index as u32 + 1
            || migration.name.is_empty()
            || migration.up.is_empty()
        {
            return Err(MetaError::InvalidMigrationSet);
        }
    }
    Ok(())
}

/// Current unix time in seconds (best effort; never panics).
fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

/// Create the database file and apply the whole ladder.
fn open_fresh(db_path: &Path, migrations: &[Migration]) -> Result<MetaStore, MetaError> {
    // This also catches an interrupted quarantine that removed the main
    // file but could not remove every old sidecar.
    if !present_sidecars(db_path)?.is_empty() {
        return Err(MetaError::PreserveFailed);
    }
    // Persist the absence of the old live names, including on a restart
    // between removal and replacement.
    let dir = db_path.parent().ok_or(MetaError::OpenFailed)?;
    sync_directory(dir).map_err(|_| MetaError::OpenFailed)?;
    create_private_file(db_path).map_err(|_| MetaError::OpenFailed)?;
    let mut conn = open_existing(db_path)?.ok_or(MetaError::OpenFailed)?;
    apply_all(&mut conn, migrations)?;
    Ok(MetaStore { conn })
}

fn open_existing(db_path: &Path) -> Result<Option<Connection>, MetaError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    match Connection::open_with_flags(db_path, flags) {
        Ok(conn) => Ok(Some(conn)),
        Err(error) if sqlite_reports_corruption(&error) => Ok(None),
        Err(_) => Err(MetaError::OpenFailed),
    }
}

fn apply_all(conn: &mut Connection, migrations: &[Migration]) -> Result<(), MetaError> {
    for migration in migrations {
        apply_migration(conn, migration)?;
    }
    Ok(())
}

/// Apply one migration atomically: the script and the version-bookkeeping
/// insert commit in the SAME transaction, or the transaction rolls back
/// completely (zero partial schema, version unchanged).
fn apply_migration(conn: &mut Connection, migration: &Migration) -> Result<(), MetaError> {
    let version = migration.version;
    let failed = || MetaError::MigrationFailed { version };
    let tx = conn.transaction().map_err(|_| failed())?;
    tx.execute_batch(migration.up).map_err(|_| failed())?;
    tx.execute(
        &format!("INSERT INTO {BOOKKEEPING_TABLE} (version, applied_at) VALUES (?1, ?2)"),
        params![version, unix_now()],
    )
    .map_err(|_| failed())?;
    tx.commit().map_err(|_| failed())
}

/// Snapshot the database before applying pending migrations: `VACUUM INTO`
/// with the target path bound as a parameter (native-constructed, no SQL
/// interpolation). Fail-closed: any failure refuses the migration with the
/// database untouched.
fn backup_before_migration(
    conn: &mut Connection,
    dir: &Path,
    pre_version: u32,
) -> Result<(), MetaError> {
    let backups_dir = dir.join(BACKUPS_DIR_NAME);
    fs::create_dir_all(&backups_dir).map_err(|_| MetaError::BackupFailed { pre_version })?;
    let backup_path = backups_dir.join(format!("{BACKUP_FILE_PREFIX}{pre_version}.db"));
    let path_text = backup_path
        .to_str()
        .ok_or(MetaError::BackupFailed { pre_version })?;
    if backup_path.exists() {
        // A prior attempt failed after writing this snapshot and rolled
        // back; the live database is still at `pre_version`, so replacing
        // the snapshot is content-equivalent and prevents a retry deadlock.
        fs::remove_file(&backup_path).map_err(|_| MetaError::BackupFailed { pre_version })?;
    }
    conn.execute("VACUUM INTO ?1", params![path_text])
        .map(|_| ())
        .map_err(|_| MetaError::BackupFailed { pre_version })
}

/// Classify SQLite and bookkeeping failures separately from environmental
/// failures such as a busy/locked database, I/O or permission errors.
fn classify_existing(conn: &Connection, migrations: &[Migration]) -> Result<Existing, MetaError> {
    let recorded = match inspect_existing(conn) {
        Ok(None) => return Ok(Existing::Empty),
        Ok(Some(versions)) => versions,
        Err(error) if sqlite_reports_corruption(&error) => return Ok(Existing::Corrupt),
        Err(_) => return Err(MetaError::Unreadable),
    };
    let Some(&version) = recorded.last() else {
        return Ok(Existing::Corrupt);
    };
    let binary = migrations
        .last()
        .expect("non-empty validated ladder")
        .version;
    if version > binary {
        return Err(MetaError::DowngradeBlocked {
            db: version,
            binary,
        });
    }
    if recorded
        .iter()
        .copied()
        .ne(migrations.iter().take(recorded.len()).map(|m| m.version))
    {
        return Ok(Existing::Corrupt);
    }
    Ok(Existing::Recorded {
        version,
        count: recorded.len(),
    })
}

fn sqlite_reports_corruption(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

/// Return `None` for an empty database or an empty vector for unsupported
/// bookkeeping (including a foreign schema without bookkeeping).
fn inspect_existing(conn: &Connection) -> rusqlite::Result<Option<Vec<u32>>> {
    let non_internal: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE name NOT LIKE 'sqlite\\_%' ESCAPE '\\'",
        [],
        |row| row.get(0),
    )?;
    let bookkeeping: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [BOOKKEEPING_TABLE],
        |row| row.get(0),
    )?;
    if bookkeeping == 0 {
        return Ok((non_internal > 0).then(Vec::new));
    }
    read_recorded_versions(conn).map(Some)
}

/// Read and validate the bookkeeping rows. A malformed table returns an
/// empty vector, while an operational failure propagates back to the caller.
fn read_recorded_versions(conn: &Connection) -> rusqlite::Result<Vec<u32>> {
    let mut statement = match conn.prepare(&format!(
        "SELECT version, applied_at FROM {BOOKKEEPING_TABLE} ORDER BY version"
    )) {
        Ok(statement) => statement,
        // The fixed SELECT can raise SQLITE_ERROR if a required column is
        // missing from the bookkeeping table.
        Err(error) if error.sqlite_error_code() == Some(ErrorCode::Unknown) => {
            return Ok(Vec::new());
        }
        Err(rusqlite::Error::SqlInputError { error, .. }) if error.code == ErrorCode::Unknown => {
            return Ok(Vec::new());
        }
        Err(error) => return Err(error),
    };
    let rows = statement.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))?;
    let mut versions = Vec::new();
    for row in rows {
        let (version, _applied_at) = match row {
            Ok(row) => row,
            Err(rusqlite::Error::InvalidColumnType(..)) => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        if !(1..=i64::from(u32::MAX)).contains(&version) {
            return Ok(Vec::new());
        }
        versions.push(version as u32);
    }
    if versions.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Ok(Vec::new());
    }
    Ok(versions)
}

/// Preserve the corrupt family before creating any replacement.
fn recover(dir: &Path, db_path: &Path, migrations: &[Migration]) -> Result<OpenOutcome, MetaError> {
    // This path probed a family without sidecars. Newly appeared files
    // could change that classification, so require a fresh startup probe.
    if !present_sidecars(db_path)?.is_empty() {
        return Err(MetaError::PreserveFailed);
    }
    let archived =
        archive_if_corrupt(dir, db_path, &[], migrations)?.ok_or(MetaError::Unreadable)?;
    replace_corrupt(db_path, archived, &[], migrations)
}

fn archive_if_corrupt(
    dir: &Path,
    db_path: &Path,
    sidecars: &[&str],
    migrations: &[Migration],
) -> Result<Option<PathBuf>, MetaError> {
    probe_copy(dir, db_path, sidecars, |copy, snapshot| {
        let existing = match open_existing(copy)? {
            Some(conn) => classify_existing(&conn, migrations),
            None => Ok(Existing::Corrupt),
        }?;
        if matches!(existing, Existing::Corrupt) {
            archive_corrupt(dir, snapshot, sidecars, unix_now()).map(Some)
        } else {
            Ok(None)
        }
    })
}

fn replace_corrupt(
    db_path: &Path,
    archived: PathBuf,
    sidecars: &[&str],
    migrations: &[Migration],
) -> Result<OpenOutcome, MetaError> {
    retire_live_family(db_path, &archived, sidecars)?;
    let store = open_fresh(db_path, migrations).map_err(|_| MetaError::CorruptRecovered)?;
    Ok(OpenOutcome {
        store,
        startup: StartupKind::Recovered {
            backup_of: archived,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::{validate_migration_set, Migration};

    fn m(version: u32, name: &'static str, up: &'static str) -> Migration {
        Migration { version, name, up }
    }

    #[test]
    fn ladder_validation_accepts_contiguous_sets() {
        let ladder = [
            m(1, "one", "CREATE TABLE t1 (x INTEGER);"),
            m(2, "two", "CREATE TABLE t2 (x INTEGER);"),
        ];
        assert_eq!(validate_migration_set(&ladder), Ok(()));
    }

    #[test]
    fn ladder_validation_rejects_non_contiguous_sets() {
        let empty: [Migration; 0] = [];
        assert_eq!(
            validate_migration_set(&empty),
            Err(super::super::error::MetaError::InvalidMigrationSet)
        );
        let gapped = [m(1, "one", "SELECT 1;"), m(3, "three", "SELECT 1;")];
        assert!(validate_migration_set(&gapped).is_err());
        let not_from_one = [m(2, "two", "SELECT 1;")];
        assert!(validate_migration_set(&not_from_one).is_err());
        let duplicate = [
            m(1, "one", "SELECT 1;"),
            m(2, "two", "SELECT 1;"),
            m(2, "two", "SELECT 1;"),
        ];
        assert!(validate_migration_set(&duplicate).is_err());
        let anonymous = [m(1, "", "SELECT 1;")];
        assert!(validate_migration_set(&anonymous).is_err());
        let scriptless = [m(1, "one", "")];
        assert!(validate_migration_set(&scriptless).is_err());
    }
}
