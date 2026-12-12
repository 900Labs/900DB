//! Integration tests for the SPRINT-023b gated mutation surface of the
//! SQLite adapter: `open_read_write` (no create-on-typo, URI-query defense)
//! and `execute_mutation` (single-statement DataWrite/SchemaChange gate,
//! unbound-parameter refusal, changed-row correctness, bounded input).
//!
//! These prove the DEC-0003 M1 gate at the adapter layer. Everything runs
//! against SYNTHETIC temp databases created at test time (no real PII,
//! secret, or path in assertions). The fixture is populated through a
//! SEPARATE writable connection (test-only) and then opened READ-WRITE
//! through the adapter's explicit elevation constructor — the default
//! `connect` path stays read-only and is regression-proven by
//! `sqlite_adapter.rs`.
//!
//! Every refusal asserted here checks the stable contract LABEL (a machine
//! identifier), never message text that could embed untrusted input.

use db900db_connectors::{ErrorCategory, RetryClassification, DEFAULT_LIMITS};
use db900db_sqlite::{SqliteAdapter, SqliteProfile};
use rusqlite::Connection;

static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// RAII guard removing the synthetic temp database (and its journals) on drop.
struct TempDb {
    path: String,
}

impl TempDb {
    fn new(label: &str, populate: impl FnOnce(&Connection)) -> Self {
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "db900db_sqlite_mut_{label}_{}_{}.sqlite",
            std::process::id(),
            n
        ));
        let path_string = path.to_string_lossy().into_owned();
        {
            // Fixture setup only: a plain writable connection (test-side).
            let conn = Connection::open(&path).expect("open synthetic fixture writable");
            populate(&conn);
        }
        TempDb { path: path_string }
    }

    fn profile(&self) -> SqliteProfile {
        SqliteProfile::new(&self.path)
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_file(format!("{}-wal", &self.path));
        let _ = std::fs::remove_file(format!("{}-shm", &self.path));
        let _ = std::fs::remove_file(format!("{}-journal", &self.path));
    }
}

fn populate_standard(conn: &Connection) {
    conn.execute_batch(
        "CREATE TABLE synthetic_items (id INTEGER PRIMARY KEY, n INTEGER);\
         INSERT INTO synthetic_items (id, n) VALUES (1, 10), (2, 20), (3, 30), (4, 40), (5, 50);",
    )
    .expect("populate synthetic schema");
}

fn count_items(conn: &Connection) -> i64 {
    conn.query_row("SELECT count(*) FROM synthetic_items", [], |r| r.get(0))
        .expect("count items")
}

// ---------------------------------------------------------------------------
// open_read_write: no create-on-typo + URI defense
// ---------------------------------------------------------------------------

#[test]
fn read_write_open_missing_file_fails_and_never_creates() {
    // NO SQLITE_OPEN_CREATE: a missing file (e.g. a typo) must fail the open
    // AND must not materialize a database file.
    let missing = std::env::temp_dir().join(format!(
        "db900db_sqlite_mut_missing_{}_{}.sqlite",
        std::process::id(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    assert!(!missing.exists());
    let err = SqliteAdapter::open_read_write(&SqliteProfile::new(missing.to_string_lossy()))
        .expect_err("missing file must not open (or be created) read-write");
    assert_eq!(err.category, ErrorCategory::Connection);
    assert!(
        !missing.exists(),
        "a missing file must NOT be created by the read-write open"
    );
}

#[test]
fn read_write_open_rejects_uri_query_string() {
    // Same defense as the read-only path: SQLITE_OPEN_URI must not let a
    // renderer-supplied `?mode=` reach the engine.
    let err = SqliteAdapter::open_read_write(&SqliteProfile::new("file:synthetic.db?mode=rw"))
        .expect_err("URI query string must be refused on the RW open");
    assert_eq!(err.category, ErrorCategory::Connection);
    assert_eq!(err.label.as_str(), "sqlite.uri_query_rejected");
}

#[test]
fn read_write_open_is_genuinely_writable_and_reads_seed() {
    let db = TempDb::new("rw", populate_standard);
    let conn =
        SqliteAdapter::open_read_write(&db.profile()).expect("read-write open on existing file");
    assert_eq!(count_items(&conn), 5, "seed rows visible on the RW open");
}

#[cfg(unix)]
#[test]
fn read_write_open_fails_closed_on_write_protected_file() {
    // SQLITE_OPEN_READ_WRITE alone silently degrades to a read-only open
    // when the file is write-protected (SQLite open semantics). The adapter
    // probes sqlite3_db_readonly and fails the open with
    // `sqlite.readwrite_unavailable` so elevation cannot "succeed" on a
    // connection that cannot write.
    use std::os::unix::fs::PermissionsExt;
    let db = TempDb::new("chmod", populate_standard);
    std::fs::set_permissions(&db.path, std::fs::Permissions::from_mode(0o444)).expect("chmod 0444");
    struct Restore<'a>(&'a str);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(self.0, std::fs::Permissions::from_mode(0o644));
        }
    }
    let _restore = Restore(&db.path);

    let mode = std::fs::metadata(&db.path)
        .expect("metadata")
        .permissions()
        .mode();
    if mode & 0o222 != 0 {
        eprintln!(
            "SKIP: filesystem ignores chmod (mode still {mode:o}); the 0444 fixture cannot \
             be exercised here"
        );
        return;
    }

    let err = SqliteAdapter::open_read_write(&db.profile())
        .expect_err("write-protected file must fail the RW open");
    assert_eq!(err.category, ErrorCategory::Connection);
    assert_eq!(err.label.as_str(), "sqlite.readwrite_unavailable");
}

// ---------------------------------------------------------------------------
// execute_mutation: the class/params gate
// ---------------------------------------------------------------------------

#[test]
fn mutation_execute_insert_returns_changed_rows() {
    let db = TempDb::new("ins", populate_standard);
    let conn = SqliteAdapter::open_read_write(&db.profile()).expect("RW open");
    let changed = SqliteAdapter::execute_mutation(
        &conn,
        "INSERT INTO synthetic_items (id, n) VALUES (6, 60)",
        &DEFAULT_LIMITS,
    )
    .expect("elevated INSERT executes");
    assert_eq!(changed, 1, "one row inserted");
    assert_eq!(
        count_items(&conn),
        6,
        "row is visible on the same connection"
    );
}

#[test]
fn mutation_changed_rows_correctness_update_delete() {
    let db = TempDb::new("rows", populate_standard);
    let conn = SqliteAdapter::open_read_write(&db.profile()).expect("RW open");
    // Qualified UPDATE touches exactly 2 of the 5 rows.
    let changed = SqliteAdapter::execute_mutation(
        &conn,
        "UPDATE synthetic_items SET n = n + 1 WHERE id <= 2",
        &DEFAULT_LIMITS,
    )
    .expect("qualified UPDATE executes");
    assert_eq!(changed, 2, "two rows updated");
    // Qualified DELETE removes exactly 1 row.
    let changed = SqliteAdapter::execute_mutation(
        &conn,
        "DELETE FROM synthetic_items WHERE id = 3",
        &DEFAULT_LIMITS,
    )
    .expect("qualified DELETE executes");
    assert_eq!(changed, 1, "one row deleted");
    assert_eq!(count_items(&conn), 4, "5 - 1 deleted row");
    // DDL: sqlite3_changes() is only defined after INSERT/UPDATE/DELETE (it
    // would otherwise leak the PREVIOUS statement's count), so schema
    // changes deterministically report 0 changed rows.
    let changed = SqliteAdapter::execute_mutation(
        &conn,
        "CREATE TABLE synthetic_ddl (x INTEGER)",
        &DEFAULT_LIMITS,
    )
    .expect("elevated CREATE TABLE executes");
    assert_eq!(changed, 0, "DDL reports a deterministic 0");
    let exists: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name = 'synthetic_ddl'",
            [],
            |r| r.get(0),
        )
        .expect("check sqlite_master");
    assert_eq!(exists, 1, "the DDL landed in the schema");
}

#[test]
fn mutation_refuses_returning_without_changing_the_database() {
    let db = TempDb::new("returning", populate_standard);
    let conn = SqliteAdapter::open_read_write(&db.profile()).expect("RW open");
    for sql in [
        "INSERT INTO synthetic_items (id, n) VALUES (6, 60) RETURNING id",
        "WITH chosen(id) AS (VALUES (2)) \
         UPDATE synthetic_items SET n = 21 WHERE id IN (SELECT id FROM chosen) RETURNING n",
        "DELETE FROM synthetic_items WHERE id = 4 RETURNING *",
        "DELETE FROM synthetic_items WHERE id = 99 RETURNING *",
    ] {
        let err = SqliteAdapter::execute_mutation(&conn, sql, &DEFAULT_LIMITS)
            .expect_err("the changed-row API refuses row-producing mutations");
        assert_eq!(err.category, ErrorCategory::QuerySyntax);
        assert_eq!(err.retry, RetryClassification::Never);
        assert_eq!(err.label.as_str(), "sqlite.mutation_returns_rows");
        assert!(err.redacted_message.as_str().contains("RETURNING"));
        assert_eq!(
            conn.total_changes(),
            0,
            "the refused mutation changed no rows"
        );
    }
    drop(conn);

    let reopened = SqliteAdapter::open(&db.profile()).expect("reopen fixture read-only");
    let mut statement = reopened
        .prepare("SELECT id, n FROM synthetic_items ORDER BY id")
        .expect("prepare seed-row check");
    let rows = statement
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))
        .expect("read seed rows")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("decode seed rows");
    assert_eq!(rows, [(1, 10), (2, 20), (3, 30), (4, 40), (5, 50)]);
}

#[test]
fn mutation_refuses_read_only_class_with_not_mutation_label() {
    let db = TempDb::new("roclass", populate_standard);
    let conn = SqliteAdapter::open_read_write(&db.profile()).expect("RW open");
    let err = SqliteAdapter::execute_mutation(&conn, "SELECT 1", &DEFAULT_LIMITS)
        .expect_err("a read query is not a mutation");
    assert_eq!(err.category, ErrorCategory::AuthPermission);
    assert_eq!(err.label.as_str(), "sqlite.not_mutation_class");
    assert_eq!(count_items(&conn), 5, "nothing executed");
}

#[test]
fn mutation_refuses_admin_class_even_on_rw_connection() {
    let db = TempDb::new("admin", populate_standard);
    let conn = SqliteAdapter::open_read_write(&db.profile()).expect("RW open");
    for sql in [
        "PRAGMA user_version = 7",
        "ATTACH DATABASE ':memory:' AS aux",
        "BEGIN",
    ] {
        let err = SqliteAdapter::execute_mutation(&conn, sql, &DEFAULT_LIMITS)
            .expect_err("admin statement must be refused: class check ran first");
        assert_eq!(
            err.category,
            ErrorCategory::AuthPermission,
            "admin refusal category for {sql}"
        );
        assert_eq!(
            err.label.as_str(),
            "sqlite.not_mutation_class",
            "admin refusal label for {sql}"
        );
    }
    // The refused PRAGMA never ran.
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .expect("read user_version");
    assert_eq!(version, 0, "refused PRAGMA did not execute");
}

#[test]
fn mutation_refuses_multi_statement_with_read_gate_label() {
    let db = TempDb::new("multi", populate_standard);
    let conn = SqliteAdapter::open_read_write(&db.profile()).expect("RW open");
    let err = SqliteAdapter::execute_mutation(
        &conn,
        "INSERT INTO synthetic_items (id, n) VALUES (6, 60); SELECT 1",
        &DEFAULT_LIMITS,
    )
    .expect_err("multi-statement input is rejected, never split");
    assert_eq!(err.category, ErrorCategory::AuthPermission);
    assert_eq!(err.label.as_str(), "sqlite.non_read_statement");
    assert_eq!(count_items(&conn), 5, "no part of the multi-statement ran");
}

#[test]
fn mutation_refuses_unknown_class() {
    let db = TempDb::new("unknown", populate_standard);
    let conn = SqliteAdapter::open_read_write(&db.profile()).expect("RW open");
    let err = SqliteAdapter::execute_mutation(&conn, "TOTALLY UNKNOWN KEYWORD", &DEFAULT_LIMITS)
        .expect_err("unknown statements fail closed");
    assert_eq!(err.category, ErrorCategory::AuthPermission);
    assert_eq!(err.label.as_str(), "sqlite.not_mutation_class");
}

#[test]
fn mutation_refuses_unbound_parameters() {
    let db = TempDb::new("params", populate_standard);
    let conn = SqliteAdapter::open_read_write(&db.profile()).expect("RW open");
    let err = SqliteAdapter::execute_mutation(
        &conn,
        "INSERT INTO synthetic_items (id, n) VALUES (?1, ?2)",
        &DEFAULT_LIMITS,
    )
    .expect_err("statements with unbound parameters are refused");
    assert_eq!(err.category, ErrorCategory::QuerySyntax);
    assert_eq!(err.label.as_str(), "sqlite.mutation_params_unbound");
    assert_eq!(count_items(&conn), 5, "nothing executed");
}

#[test]
fn mutation_refuses_oversized_statement_text() {
    let db = TempDb::new("big", populate_standard);
    let conn = SqliteAdapter::open_read_write(&db.profile()).expect("RW open");
    let oversized = format!(
        "INSERT INTO synthetic_items (id, n) VALUES (6, '{}')",
        "1".repeat(DEFAULT_LIMITS.cell_string_max)
    );
    assert!(oversized.len() > DEFAULT_LIMITS.cell_string_max);
    let err = SqliteAdapter::execute_mutation(&conn, &oversized, &DEFAULT_LIMITS)
        .expect_err("oversized statement text is refused before the scan");
    assert_eq!(err.category, ErrorCategory::ResourceLimit);
}

#[test]
fn mutation_engine_errors_are_redacted_and_labeled() {
    let db = TempDb::new("engine", populate_standard);
    let conn = SqliteAdapter::open_read_write(&db.profile()).expect("RW open");
    // A constraint violation from the engine (duplicate PRIMARY KEY) must
    // surface as a normalized, labeled contract error — not raw text.
    let err = SqliteAdapter::execute_mutation(
        &conn,
        "INSERT INTO synthetic_items (id, n) VALUES (1, 11)",
        &DEFAULT_LIMITS,
    )
    .expect_err("duplicate PK violates the constraint");
    assert_eq!(err.category, ErrorCategory::QuerySyntax);
    assert_eq!(err.label.as_str(), "sqlite.query");
    assert_eq!(count_items(&conn), 5, "failed insert changed nothing");
}

#[test]
fn mutation_on_read_only_connection_fails_at_the_engine() {
    // Defense in depth: even if a mutation were somehow routed to a
    // read-only connection, the engine refuses (SQLITE_READONLY). Proves the
    // connection flag remains the authority behind the classification gate.
    let db = TempDb::new("roconn", populate_standard);
    let conn = SqliteAdapter::open(&db.profile()).expect("RO open");
    let err = SqliteAdapter::execute_mutation(
        &conn,
        "INSERT INTO synthetic_items (id, n) VALUES (6, 60)",
        &DEFAULT_LIMITS,
    )
    .expect_err("the read-only engine flag refuses the write");
    assert_eq!(err.category, ErrorCategory::AuthPermission);
    assert_eq!(err.label.as_str(), "sqlite.readonly");
}
