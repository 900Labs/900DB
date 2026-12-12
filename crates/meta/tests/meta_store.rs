//! Integration tests for the metadata store engine (SPRINT-025 / M1 packet 9
//! part 1, BUILD-SPEC §4.4 / AC-018).
//!
//! Everything runs against a SYNTHETIC store directory created at test time
//! under the OS temp directory (unique per test; removed on drop). All
//! schema/content is synthetic — no PII, no secrets, no local paths beyond
//! the temp directory itself, and no error string may ever contain it.
//!
//! Proof matrix (sprint item 6):
//! - fresh open applies the production ladder (v1 bookkeeping + v2
//!   preferences/drafts/history since SPRINT-026); reopen is idempotent
//!   (no re-apply);
//! - a schema-empty existing file is treated as brand-new (no backup);
//! - N-1→N ladder: pending migrations apply in order, each atomic, with a
//!   pre-migration backup that is a VALID SQLite file containing the
//!   pre-migration content (and none of the post-migration schema);
//! - backup is skipped for a brand-new file;
//! - migration failure injection: error names the failed version, the
//!   database stays at the previous version with content and bookkeeping
//!   intact, zero partial schema, and the attempt's backup file is NOT
//!   dangling — it is a valid pre-migration snapshot that the retry
//!   REPLACES (no deadlock);
//! - multi-statement migrations run as a whole script;
//! - downgrade is blocked with both versions named, file byte-untouched,
//!   no backup;
//! - garbage bytes and foreign SQLite files fail closed into recovery with
//!   the original preserved; malformed/gapped bookkeeping also recovers;
//! - reopen after recovery is `Opened`;
//! - no `Display` string contains a caller-supplied absolute path;
//! - sequential reopen smoke (single-process wiring assumption).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use db900db_meta::{MetaError, MetaStore, Migration, StartupKind};
use rusqlite::Connection;

static SEQ: AtomicU64 = AtomicU64::new(0);

/// RAII guard removing the synthetic store directory tree on drop.
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "db900db_meta_synth_{label}_{}_{}",
            std::process::id(),
            n
        ));
        fs::create_dir_all(&path).expect("create synthetic store directory");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn db_path(dir: &Path) -> PathBuf {
    dir.join("900db-meta.db")
}

fn sidecar_path(db: &Path, suffix: &str) -> PathBuf {
    let mut name = db.as_os_str().to_os_string();
    name.push(suffix);
    name.into()
}

fn assert_no_probe_directory(dir: &Path) {
    assert!(fs::read_dir(dir).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".900db-meta-probe-")
    }));
}

fn migration(version: u32, name: &'static str, up: &'static str) -> Migration {
    Migration { version, name, up }
}

/// Every test ladder's v1 must create the bookkeeping table itself (the
/// engine records the version inside v1's transaction); these helpers add
/// synthetic fixture tables on top.
fn v1() -> Migration {
    migration(
        1,
        "bookkeeping",
        "CREATE TABLE meta_migrations (\
         version INTEGER PRIMARY KEY,\
         applied_at INTEGER NOT NULL\
         );",
    )
}

fn v1_with_notes() -> Migration {
    migration(
        1,
        "bookkeeping+notes",
        "CREATE TABLE meta_migrations (\
         version INTEGER PRIMARY KEY,\
         applied_at INTEGER NOT NULL\
         );\
         CREATE TABLE meta_notes (id INTEGER PRIMARY KEY, note TEXT NOT NULL);",
    )
}

fn v2() -> Migration {
    migration(
        2,
        "marker-v2",
        "CREATE TABLE meta_marker_v2 (marker TEXT NOT NULL);",
    )
}

fn v3() -> Migration {
    migration(
        3,
        "marker-v3",
        "CREATE TABLE meta_marker_v3 (marker TEXT NOT NULL);",
    )
}

/// Second statement fails: proves mid-script rollback (zero partial schema).
fn v2_bad_second_statement() -> Migration {
    migration(
        2,
        "bad-second-statement",
        "CREATE TABLE meta_partial_v2 (x INTEGER);\
         INSERT INTO meta_missing_entirely VALUES (1);",
    )
}

fn v2_multi_statement() -> Migration {
    migration(
        2,
        "multi",
        "CREATE TABLE meta_multi (id INTEGER PRIMARY KEY, tag TEXT NOT NULL);\
         CREATE INDEX meta_multi_tag ON meta_multi (tag);\
         INSERT INTO meta_multi (tag) VALUES ('synthetic-tag');",
    )
}

fn table_exists(conn: &Connection, name: &str) -> bool {
    let count: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |row| row.get(0),
        )
        .expect("query sqlite_master");
    count > 0
}

fn open_raw(path: &Path) -> Connection {
    Connection::open(path).expect("raw synthetic connection")
}

#[test]
fn fresh_open_applies_the_ladder_and_reopen_is_idempotent() {
    let dir = TempDir::new("fresh_idempotent");
    let outcome = MetaStore::open(dir.path()).expect("fresh open");
    assert_eq!(outcome.startup, StartupKind::Fresh);
    // SPRINT-026: the production ladder is v1 (bookkeeping) + v2
    // (preferences/drafts/history).
    assert_eq!(outcome.store.applied_versions().unwrap(), vec![1, 2]);
    assert_eq!(outcome.store.current_version().unwrap(), 2);
    drop(outcome);
    // Re-applying would fail (tables already exist); a clean Opened result
    // with versions [1, 2] proves no re-apply happened.
    let reopened = MetaStore::open(dir.path()).expect("reopen");
    assert_eq!(reopened.startup, StartupKind::Opened);
    assert_eq!(reopened.store.applied_versions().unwrap(), vec![1, 2]);
    assert!(!dir.path().join("backups").exists());
}

#[test]
fn schema_empty_existing_file_is_treated_as_fresh_without_backup() {
    let dir = TempDir::new("empty_file");
    fs::write(db_path(dir.path()), b"").expect("write empty db file");
    let outcome = MetaStore::open(dir.path()).expect("open empty file");
    assert_eq!(outcome.startup, StartupKind::Fresh);
    assert_eq!(outcome.store.applied_versions().unwrap(), vec![1, 2]);
    assert!(!dir.path().join("backups").exists());
}

#[test]
fn pending_migrations_apply_in_order_with_valid_content_proven_backup() {
    let dir = TempDir::new("ladder_backup");
    let first = MetaStore::open_with_migrations(dir.path(), &[v1_with_notes()]).expect("v1 open");
    assert_eq!(first.startup, StartupKind::Fresh);
    drop(first);
    // Plant pre-migration content through a raw connection.
    {
        let conn = open_raw(&db_path(dir.path()));
        conn.execute(
            "INSERT INTO meta_notes (note) VALUES ('synthetic-pre-migration-note')",
            [],
        )
        .expect("plant note");
    }
    // N-1→N: reopen with the longer ladder [v1..v3].
    let outcome = MetaStore::open_with_migrations(dir.path(), &[v1_with_notes(), v2(), v3()])
        .expect("ladder");
    assert_eq!(outcome.startup, StartupKind::Opened);
    assert_eq!(outcome.store.applied_versions().unwrap(), vec![1, 2, 3]);
    let conn = open_raw(&db_path(dir.path()));
    assert!(table_exists(&conn, "meta_marker_v2"));
    assert!(table_exists(&conn, "meta_marker_v3"));
    let note: String = conn
        .query_row("SELECT note FROM meta_notes WHERE id = 1", [], |row| {
            row.get(0)
        })
        .expect("planted note survives the migration");
    assert_eq!(note, "synthetic-pre-migration-note");
    // Backup: exists, is a VALID SQLite file, contains the pre-migration
    // content and NONE of the post-migration schema.
    let backup = dir.path().join("backups").join("900db-meta-v1.db");
    assert!(backup.exists(), "pre-migration backup must exist");
    let backup_conn = open_raw(&backup);
    assert!(table_exists(&backup_conn, "meta_migrations"));
    assert!(table_exists(&backup_conn, "meta_notes"));
    assert!(!table_exists(&backup_conn, "meta_marker_v2"));
    assert!(!table_exists(&backup_conn, "meta_marker_v3"));
    let backed_up_note: String = backup_conn
        .query_row("SELECT note FROM meta_notes WHERE id = 1", [], |row| {
            row.get(0)
        })
        .expect("backup holds the pre-migration row");
    assert_eq!(backed_up_note, "synthetic-pre-migration-note");
    let backup_max: i64 = backup_conn
        .query_row("SELECT max(version) FROM meta_migrations", [], |row| {
            row.get(0)
        })
        .expect("backup bookkeeping");
    assert_eq!(backup_max, 1);
}

#[test]
fn backup_is_skipped_for_brand_new_file() {
    let dir = TempDir::new("backup_skip");
    let outcome = MetaStore::open_with_migrations(dir.path(), &[v1(), v2()]).expect("fresh ladder");
    assert_eq!(outcome.startup, StartupKind::Fresh);
    assert_eq!(outcome.store.applied_versions().unwrap(), vec![1, 2]);
    assert!(
        !dir.path().join("backups").exists(),
        "brand-new file must not produce a backup"
    );
}

#[test]
fn failed_migration_rolls_back_completely_and_backup_is_replaced_on_retry() {
    let dir = TempDir::new("failure_injection");
    let first = MetaStore::open_with_migrations(dir.path(), &[v1_with_notes()]).expect("v1 open");
    drop(first);
    {
        let conn = open_raw(&db_path(dir.path()));
        conn.execute(
            "INSERT INTO meta_notes (note) VALUES ('synthetic-v1-content')",
            [],
        )
        .expect("plant note");
    }
    let error =
        MetaStore::open_with_migrations(dir.path(), &[v1_with_notes(), v2_bad_second_statement()])
            .expect_err("bad second statement must fail");
    assert_eq!(error, MetaError::MigrationFailed { version: 2 });
    assert!(error.to_string().contains('2'), "error names the version");
    // Previous version intact, consistent bookkeeping, zero partial schema.
    let check = MetaStore::open_with_migrations(dir.path(), &[v1_with_notes()]).expect("reopen v1");
    assert_eq!(check.store.applied_versions().unwrap(), vec![1]);
    let conn = open_raw(&db_path(dir.path()));
    assert!(!table_exists(&conn, "meta_partial_v2"));
    let note: String = conn
        .query_row("SELECT note FROM meta_notes WHERE id = 1", [], |row| {
            row.get(0)
        })
        .expect("v1 content intact");
    assert_eq!(note, "synthetic-v1-content");
    // Backup semantics, precisely: the attempt's backup REMAINS on disk as a
    // valid snapshot of the still-current v1 state (not dangling), and the
    // retry REPLACES it instead of deadlocking on the existing file.
    let backup = dir.path().join("backups").join("900db-meta-v1.db");
    assert!(backup.exists(), "pre-migration backup snapshot remains");
    let backup_conn = open_raw(&backup);
    let backup_max: i64 = backup_conn
        .query_row("SELECT max(version) FROM meta_migrations", [], |row| {
            row.get(0)
        })
        .expect("backup is a valid SQLite database");
    assert_eq!(backup_max, 1);
    drop(backup_conn);
    drop(check);
    let retry =
        MetaStore::open_with_migrations(dir.path(), &[v1_with_notes(), v2()]).expect("retry");
    assert_eq!(retry.store.applied_versions().unwrap(), vec![1, 2]);
}

#[test]
fn multi_statement_migration_applies_whole_script() {
    let dir = TempDir::new("multi_statement");
    let outcome =
        MetaStore::open_with_migrations(dir.path(), &[v1(), v2_multi_statement()]).expect("open");
    assert_eq!(outcome.store.applied_versions().unwrap(), vec![1, 2]);
    let conn = open_raw(&db_path(dir.path()));
    assert!(table_exists(&conn, "meta_multi"));
    let index_count: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'index' AND name = 'meta_multi_tag'",
            [],
            |row| row.get(0),
        )
        .expect("index query");
    assert_eq!(index_count, 1, "second statement applied");
    let rows: i64 = conn
        .query_row("SELECT count(*) FROM meta_multi", [], |row| row.get(0))
        .expect("row count");
    assert_eq!(rows, 1, "third statement applied");
}

#[test]
fn downgrade_is_blocked_with_file_untouched_and_no_backup() {
    let dir = TempDir::new("downgrade_block");
    let built = MetaStore::open_with_migrations(dir.path(), &[v1(), v2(), v3()]).expect("build v3");
    drop(built);
    let before = fs::read(db_path(dir.path())).expect("read db before");
    let error = MetaStore::open_with_migrations(dir.path(), &[v1(), v2()])
        .expect_err("downgrade must be refused");
    assert_eq!(error, MetaError::DowngradeBlocked { db: 3, binary: 2 });
    let text = error.to_string();
    assert!(
        text.contains('3') && text.contains('2'),
        "both versions named: {text}"
    );
    let after = fs::read(db_path(dir.path())).expect("read db after");
    assert_eq!(before, after, "refused open must not touch the file bytes");
    assert!(!dir.path().join("backups").exists(), "no backup on refusal");
    assert!(
        !dir.path().join("recovery").exists(),
        "no recovery on refusal"
    );
    // The file is still perfectly healthy for the matching ladder.
    let reopen = MetaStore::open_with_migrations(dir.path(), &[v1(), v2(), v3()]).expect("reopen");
    assert_eq!(reopen.store.applied_versions().unwrap(), vec![1, 2, 3]);
}

#[test]
fn garbage_bytes_trigger_recovery_with_original_preserved() {
    let dir = TempDir::new("recovery_garbage");
    let garbage: &[u8] = b"synthetic-not-a-sqlite-database-at-all-garbage";
    fs::write(db_path(dir.path()), garbage).expect("write garbage");
    let outcome = MetaStore::open(dir.path()).expect("recovery open");
    let backup_of = match &outcome.startup {
        StartupKind::Recovered { backup_of } => backup_of.clone(),
        other => panic!("expected Recovered, got {other:?}"),
    };
    assert_eq!(
        backup_of
            .parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap(),
        "recovery"
    );
    let name = backup_of.file_name().unwrap().to_str().unwrap();
    assert!(
        name.starts_with("900db-meta-corrupt-") && name.ends_with(".db"),
        "exact preserved-name prefix: {name}"
    );
    assert_eq!(
        fs::read(&backup_of).unwrap(),
        garbage,
        "corrupt original preserved byte-for-byte"
    );
    // The db path now holds the fresh replacement store (it answers queries).
    assert_eq!(outcome.store.applied_versions().unwrap(), vec![1, 2]);
    drop(outcome);
    let reopened = MetaStore::open(dir.path()).expect("reopen after recovery");
    assert_eq!(reopened.startup, StartupKind::Opened);
}

#[test]
fn corrupt_store_preserves_the_complete_family_before_replacement() {
    let dir = TempDir::new("recover_complete_family");
    let live_db = db_path(dir.path());
    let garbage = b"synthetic unreadable SQLite database";
    let sidecars: [(&str, &[u8]); 3] = [
        ("-journal", b"synthetic rollback journal"),
        ("-wal", b"synthetic write-ahead log"),
        ("-shm", b"synthetic shared-memory file"),
    ];
    fs::write(&live_db, garbage).unwrap();
    for (suffix, bytes) in sidecars {
        fs::write(sidecar_path(&live_db, suffix), bytes).unwrap();
    }

    let outcome = MetaStore::open(dir.path()).expect("recover the file family");
    assert_eq!(outcome.store.applied_versions().unwrap(), vec![1, 2]);
    let StartupKind::Recovered { backup_of } = outcome.startup else {
        panic!("expected recovery");
    };
    assert_eq!(fs::read(&backup_of).unwrap(), garbage);
    for (suffix, bytes) in sidecars {
        assert_eq!(fs::read(sidecar_path(&backup_of, suffix)).unwrap(), bytes);
        assert!(!sidecar_path(&live_db, suffix).exists());
    }
    assert_no_probe_directory(dir.path());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for path in [&backup_of, &live_db] {
            assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
        }
    }
}

#[test]
fn healthy_wal_store_uses_a_committed_draft_still_in_its_wal() {
    let source = TempDir::new("healthy_wal_source");
    drop(MetaStore::open(source.path()).expect("create source schema"));
    let source_db = db_path(source.path());
    let conn = open_raw(&source_db);
    conn.pragma_update(None, "journal_mode", "WAL").unwrap();
    conn.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
    conn.execute(
        "INSERT INTO drafts VALUES (1, 'draft only in the WAL', 0)",
        [],
    )
    .expect("commit an uncheckpointed draft");
    let source_wal = sidecar_path(&source_db, "-wal");
    let source_shm = sidecar_path(&source_db, "-shm");
    assert!(source_wal.exists() && source_shm.exists());

    // Clone the disposable fixture while no transaction is writing, before
    // SQLite's last-close checkpoint can move the committed draft.
    let dir = TempDir::new("healthy_wal_copy");
    let live_db = db_path(dir.path());
    fs::copy(&source_db, &live_db).unwrap();
    fs::copy(source_wal, sidecar_path(&live_db, "-wal")).unwrap();
    fs::copy(source_shm, sidecar_path(&live_db, "-shm")).unwrap();
    let main_only = TempDir::new("healthy_main_without_wal");
    fs::copy(&source_db, db_path(main_only.path())).unwrap();
    drop(conn);
    assert_eq!(
        MetaStore::open(main_only.path())
            .unwrap()
            .store
            .load_draft()
            .unwrap(),
        None
    );

    let outcome = MetaStore::open(dir.path()).expect("open known SQLite with WAL");
    assert_eq!(outcome.startup, StartupKind::Opened);
    assert_eq!(
        outcome.store.load_draft().unwrap().as_deref(),
        Some("draft only in the WAL")
    );
    assert!(!dir.path().join("recovery").exists());
    assert_no_probe_directory(dir.path());
}

#[test]
fn healthy_store_rolls_back_a_hot_journal_without_being_quarantined() {
    let source = TempDir::new("hot_journal_source");
    let source_db = db_path(source.path());
    let store = MetaStore::open(source.path()).unwrap().store;
    store.save_draft("committed draft").unwrap();
    drop(store);

    let conn = open_raw(&source_db);
    conn.execute_batch(
        "CREATE TABLE spill (entry BLOB);
         PRAGMA journal_mode=DELETE;
         PRAGMA synchronous=FULL;
         PRAGMA cache_size=4;
         BEGIN IMMEDIATE;
         UPDATE drafts SET text = 'uncommitted draft';
         INSERT INTO spill VALUES (zeroblob(65536));",
    )
    .expect("spill uncommitted writes into the source file with a hot journal");
    let source_journal = sidecar_path(&source_db, "-journal");
    let journal = fs::read(&source_journal).unwrap();
    assert!(journal.starts_with(b"\xd9\xd5\x05\xf9\x20\xa1\x63\xd7"));

    // Take both files while transaction execution is paused, then roll
    // back the separate source. The copied pair still needs SQLite replay.
    let dir = TempDir::new("hot_journal_copy");
    let live_db = db_path(dir.path());
    fs::copy(&source_db, &live_db).unwrap();
    fs::write(sidecar_path(&live_db, "-journal"), journal).unwrap();
    conn.execute_batch("ROLLBACK").unwrap();
    drop(conn);

    let outcome = MetaStore::open(dir.path()).expect("normal SQLite hot journal recovery");
    assert_eq!(outcome.startup, StartupKind::Opened);
    assert_eq!(
        outcome.store.load_draft().unwrap().as_deref(),
        Some("committed draft")
    );
    assert!(!sidecar_path(&live_db, "-journal").exists());
    assert!(!dir.path().join("recovery").exists());
    assert_no_probe_directory(dir.path());
}

#[test]
fn a_busy_live_store_remains_untouched_after_a_healthy_probe() {
    let dir = TempDir::new("live_store_busy");
    let live_db = db_path(dir.path());
    drop(MetaStore::open(dir.path()).unwrap());

    let conn = open_raw(&live_db);
    conn.execute_batch("BEGIN EXCLUSIVE")
        .expect("lock the live store");
    let before = fs::read(&live_db).unwrap();
    // An inert journal makes startup exercise its isolated probe first.
    let journal = sidecar_path(&live_db, "-journal");
    fs::write(&journal, b"inert journal").unwrap();
    let error = MetaStore::open(dir.path()).expect_err("live SQLite lock must refuse startup");
    assert_eq!(error, MetaError::Unreadable);
    assert_eq!(fs::read(&live_db).unwrap(), before);
    assert_eq!(fs::read(&journal).unwrap(), b"inert journal");
    assert!(!dir.path().join("recovery").exists());
    assert_no_probe_directory(dir.path());
    conn.execute_batch("ROLLBACK").unwrap();
    assert_eq!(
        MetaStore::open(dir.path()).unwrap().startup,
        StartupKind::Opened
    );
}

#[test]
fn foreign_sqlite_file_fails_closed_into_recovery() {
    let dir = TempDir::new("recovery_foreign");
    {
        let conn = open_raw(&db_path(dir.path()));
        conn.execute_batch(
            "CREATE TABLE foreign_items (id INTEGER PRIMARY KEY, payload TEXT NOT NULL);\
             INSERT INTO foreign_items (payload) VALUES ('synthetic-foreign-row');",
        )
        .expect("build foreign sqlite file");
    }
    let outcome = MetaStore::open(dir.path()).expect("foreign file must recover, not adopt");
    let backup_of = match &outcome.startup {
        StartupKind::Recovered { backup_of } => backup_of.clone(),
        other => panic!("expected Recovered, got {other:?}"),
    };
    assert_eq!(outcome.store.applied_versions().unwrap(), vec![1, 2]);
    let preserved = open_raw(&backup_of);
    let rows: i64 = preserved
        .query_row("SELECT count(*) FROM foreign_items", [], |row| row.get(0))
        .expect("preserved foreign original is a readable SQLite database");
    assert_eq!(rows, 1, "foreign content preserved for inspection");
    drop(preserved);
    drop(outcome);
    let reopened = MetaStore::open(dir.path()).expect("reopen after recovery");
    assert_eq!(reopened.startup, StartupKind::Opened);
}

#[test]
fn malformed_or_gapped_bookkeeping_fails_closed_to_recovery() {
    // Malformed row: applied_at is text, version decode fails.
    let dir = TempDir::new("recovery_malformed_row");
    let built = MetaStore::open_with_migrations(dir.path(), &[v1()]).expect("build v1");
    drop(built);
    {
        let conn = open_raw(&db_path(dir.path()));
        conn.execute(
            "INSERT INTO meta_migrations (version, applied_at) VALUES (2, 'not-a-number')",
            [],
        )
        .expect("plant malformed row");
    }
    let outcome = MetaStore::open_with_migrations(dir.path(), &[v1(), v2()]).expect("recover");
    assert!(matches!(outcome.startup, StartupKind::Recovered { .. }));
    assert_eq!(outcome.store.applied_versions().unwrap(), vec![1, 2]);

    // Gap: versions [1, 3] against ladder [1..3] is unknown state — recover,
    // never guess by "applying the missing v2".
    let dir = TempDir::new("recovery_gap");
    let built = MetaStore::open_with_migrations(dir.path(), &[v1(), v2(), v3()]).expect("build v3");
    drop(built);
    {
        let conn = open_raw(&db_path(dir.path()));
        conn.execute("DELETE FROM meta_migrations WHERE version = 2", [])
            .expect("plant gap");
    }
    let outcome =
        MetaStore::open_with_migrations(dir.path(), &[v1(), v2(), v3()]).expect("recover");
    assert_eq!(outcome.store.applied_versions().unwrap(), vec![1, 2, 3]);
    let StartupKind::Recovered { backup_of } = outcome.startup else {
        panic!("expected recovery");
    };
    let archived = open_raw(&backup_of);
    let versions: String = archived
        .query_row(
            "SELECT group_concat(version, ',') FROM (SELECT version FROM meta_migrations ORDER BY version)",
            [],
            |row| row.get(0),
        )
        .expect("read preserved prefix mismatch");
    assert_eq!(versions, "1,3");
}

#[test]
fn backup_failure_refuses_migration_fail_closed() {
    let dir = TempDir::new("backup_refusal");
    let built = MetaStore::open_with_migrations(dir.path(), &[v1()]).expect("build v1");
    drop(built);
    // Block the backups directory with a regular file.
    fs::write(dir.path().join("backups"), b"not-a-directory").expect("block backups dir");
    let error = MetaStore::open_with_migrations(dir.path(), &[v1(), v2()])
        .expect_err("backup failure must refuse the migration");
    assert_eq!(error, MetaError::BackupFailed { pre_version: 1 });
    // Database untouched by the refused attempt.
    fs::remove_file(dir.path().join("backups")).expect("unblock");
    let reopened = MetaStore::open_with_migrations(dir.path(), &[v1()]).expect("reopen v1");
    assert_eq!(reopened.store.applied_versions().unwrap(), vec![1]);
    drop(reopened);
    let retry = MetaStore::open_with_migrations(dir.path(), &[v1(), v2()]).expect("retry");
    assert_eq!(retry.store.applied_versions().unwrap(), vec![1, 2]);
}

#[test]
fn preserve_failure_never_deletes_the_corrupt_original() {
    let dir = TempDir::new("preserve_refusal");
    let garbage: &[u8] = b"synthetic-garbage-that-cannot-be-preserved";
    let live_db = db_path(dir.path());
    let live_wal = sidecar_path(&live_db, "-wal");
    fs::write(&live_db, garbage).expect("write garbage");
    fs::write(&live_wal, b"preserve the WAL even when recovery fails").unwrap();
    // Block the recovery directory with a regular file.
    fs::write(dir.path().join("recovery"), b"not-a-directory").expect("block recovery dir");
    let error = MetaStore::open(dir.path()).expect_err("preserve failure must refuse");
    assert_eq!(error, MetaError::PreserveFailed);
    assert_eq!(
        fs::read(&live_db).unwrap(),
        garbage,
        "original survives a failed preservation, byte-for-byte"
    );
    assert_eq!(
        fs::read(live_wal).unwrap(),
        b"preserve the WAL even when recovery fails"
    );
    assert_no_probe_directory(dir.path());
}

#[test]
fn orphaned_sidecars_block_fresh_creation_and_remain_intact() {
    for suffix in ["-journal", "-wal", "-shm"] {
        let dir = TempDir::new("orphaned_sidecar");
        let live_db = db_path(dir.path());
        let sidecar = sidecar_path(&live_db, suffix);
        fs::write(&sidecar, b"remaining after interrupted cleanup").unwrap();
        let error = MetaStore::open(dir.path()).expect_err("orphan sidecar blocks creation");
        assert_eq!(error, MetaError::PreserveFailed);
        assert!(!live_db.exists());
        assert_eq!(
            fs::read(&sidecar).unwrap(),
            b"remaining after interrupted cleanup"
        );
        assert!(!dir.path().join("recovery").exists());
        fs::remove_file(sidecar).unwrap();
        assert_eq!(
            MetaStore::open(dir.path()).unwrap().startup,
            StartupKind::Fresh
        );
    }
}

#[test]
fn failed_replacement_keeps_the_archived_family_for_manual_recovery() {
    let dir = TempDir::new("failed_replacement");
    let live_db = db_path(dir.path());
    let journal = sidecar_path(&live_db, "-journal");
    fs::write(&live_db, b"unreadable original").unwrap();
    fs::write(&journal, b"original journal").unwrap();
    let error = MetaStore::open_with_migrations(dir.path(), &[v1(), v2_bad_second_statement()])
        .expect_err("replacement migration fails");
    assert_eq!(error, MetaError::CorruptRecovered);
    let archive: Vec<_> = fs::read_dir(dir.path().join("recovery"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(archive.len(), 2);
    let archived_db = archive
        .iter()
        .find(|path| path.extension().unwrap() == "db")
        .unwrap();
    assert_eq!(fs::read(archived_db).unwrap(), b"unreadable original");
    assert_eq!(
        fs::read(sidecar_path(archived_db, "-journal")).unwrap(),
        b"original journal"
    );
    assert!(!journal.exists());
    let recovered = MetaStore::open_with_migrations(dir.path(), &[v1(), v2()]).unwrap();
    assert_eq!(recovered.startup, StartupKind::Opened);
    assert_eq!(recovered.store.applied_versions().unwrap(), vec![1, 2]);
    assert_no_probe_directory(dir.path());
}

#[test]
fn invalid_ladder_is_refused_before_touching_disk() {
    let dir = TempDir::new("invalid_ladder");
    let nested = dir.path().join("nested");
    let empty: [Migration; 0] = [];
    let error = MetaStore::open_with_migrations(&nested, &empty).expect_err("empty ladder");
    assert_eq!(error, MetaError::InvalidMigrationSet);
    let gapped = [migration(2, "starts-at-two", "CREATE TABLE t (x INTEGER);")];
    let error = MetaStore::open_with_migrations(&nested, &gapped).expect_err("gapped ladder");
    assert_eq!(error, MetaError::InvalidMigrationSet);
    assert!(!nested.exists(), "validation precedes any filesystem work");
}

#[test]
fn error_display_never_contains_absolute_paths() {
    let dir = TempDir::new("redaction");
    let unique = dir.path().to_string_lossy().into_owned();
    let temp_root = std::env::temp_dir().to_string_lossy().into_owned();
    let mut errors: Vec<MetaError> = vec![
        MetaError::InvalidMigrationSet,
        MetaError::Unreadable,
        MetaError::OpenFailed,
        MetaError::CorruptRecovered,
        MetaError::PreserveFailed,
        MetaError::IoFailed("create-store-directory"),
    ];
    // End-to-end errors produced with the caller-supplied directory live in
    // the caller's temp tree.
    let built = MetaStore::open_with_migrations(dir.path(), &[v1(), v2(), v3()]).expect("build");
    drop(built);
    errors.push(
        MetaStore::open_with_migrations(dir.path(), &[v1(), v2()])
            .expect_err("downgrade for redaction"),
    );
    let failure_dir = TempDir::new("redaction_migration");
    let failure_built =
        MetaStore::open_with_migrations(failure_dir.path(), &[v1()]).expect("build v1");
    drop(failure_built);
    errors.push(
        MetaStore::open_with_migrations(failure_dir.path(), &[v1(), v2_bad_second_statement()])
            .expect_err("migration failure for redaction"),
    );
    let io_dir = TempDir::new("redaction_io");
    let io_target = io_dir.path().join("blocked-by-file");
    fs::write(&io_target, b"not-a-directory").expect("block io target");
    errors.push(
        MetaStore::open_with_migrations(&io_target, &[v1()]).expect_err("io failure for redaction"),
    );
    for error in &errors {
        let text = error.to_string();
        assert!(!text.contains(&unique), "absolute path leaked: {text:?}");
        assert!(!text.contains(&temp_root), "temp root leaked: {text:?}");
    }
}

#[test]
fn sequential_reopen_smoke_single_process_assumption() {
    // The engine assumes ONE store instance per process (part 2 wires
    // exactly one); these sequential opens prove reopen between instances
    // is stable and honest across the Fresh -> Opened -> Opened sequence.
    let dir = TempDir::new("sequential_smoke");
    let first = MetaStore::open(dir.path()).expect("first open");
    assert_eq!(first.startup, StartupKind::Fresh);
    assert_eq!(first.store.current_version().unwrap(), 2);
    drop(first);
    let second = MetaStore::open(dir.path()).expect("second open");
    assert_eq!(second.startup, StartupKind::Opened);
    assert_eq!(second.store.current_version().unwrap(), 2);
    drop(second);
    let third = MetaStore::open(dir.path()).expect("third open");
    assert_eq!(third.startup, StartupKind::Opened);
    assert_eq!(third.store.applied_versions().unwrap(), vec![1, 2]);
}
