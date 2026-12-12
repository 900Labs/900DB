//! Integration tests for the SQLite read-only adapter (M0-07 spike).
//!
//! These are the first real driver + real I/O tests in the project. They prove
//! the risky engine paths against a SYNTHETIC database created at test time in a
//! temp file (no real PII/secret/path; synthetic table/column/row names and
//! values only). The fixture is populated through a SEPARATE writable rusqlite
//! connection (test-only) and then opened READ-ONLY through the adapter, so the
//! adapter itself is never given write capability.
//!
//! Proofs covered:
//! - type fidelity (NULL/INTEGER/REAL/TEXT/BLOB -> correct DbValue variant) +
//!   lossless large integer (2^53+1 round-trips without f64 coercion)
//! - discover (tables/views; columns + affinity via PRAGMA table_xinfo; unknown
//!   table yields empty columns, not an error)
//! - bounded results (absolute row/byte ceiling truncates with a flag; at-limit
//!   passes; per-cell ceiling rejects with a ResourceLimit error)
//! - interrupt (a long cross-join query is aborted via InterruptHandle on a
//!   std::thread; error category is Cancelled; no tokio)
//! - read-only enforcement (INSERT/CREATE/DROP refused; DB unmodified)
//! - no extension / no attach (load_extension() SQL function refused; ATTACH
//!   refused on the read-only connection)
//! - error normalization + redaction (a secret-bearing "no such table" message
//!   is redacted; the raw secret is absent from every public field)

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use db900db_connectors::{
    DbValue, EngineAdapter, Envelope, ErrorCategory, ExecuteRequest, FloatRepr, Interrupt,
    DEFAULT_LIMITS,
};
use db900db_sqlite::{SqliteAdapter, SqliteInterruptHandle, SqliteProfile};
use rusqlite::Connection;

static SEQ: AtomicU64 = AtomicU64::new(0);

/// RAII guard removing the synthetic temp database (and its journals) on drop.
struct TempDb {
    path: String,
}

impl TempDb {
    fn new(label: &str, populate: impl FnOnce(&Connection)) -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "db900db_sqlite_synth_{label}_{}_{}.sqlite",
            std::process::id(),
            n
        ));
        let path_string = path.to_string_lossy().into_owned();
        {
            // Fixture setup only: a writable connection to CREATE/INSERT the
            // synthetic schema and data. This connection is CLOSED before the
            // adapter opens the file read-only.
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
    }
}

/// A writable-connection helper to bind a synthetic i64 without f64 coercion.
fn populate_standard(conn: &Connection) {
    conn.execute_batch(
        "CREATE TABLE synthetic_types (\
            id INTEGER PRIMARY KEY,\
            c_null TEXT,\
            c_int INTEGER,\
            c_real REAL,\
            c_text TEXT,\
            c_blob BLOB,\
            c_req INTEGER NOT NULL\
        );\
        CREATE TABLE synthetic_empty (a INTEGER, b TEXT);\
        CREATE VIEW synthetic_view AS SELECT id, c_text FROM synthetic_types;\
        CREATE TABLE synthetic_small (n INTEGER);\
        CREATE TABLE synthetic_bytetest (payload TEXT);\
        CREATE TABLE synthetic_bigcell (big TEXT);\
        CREATE TABLE synthetic_slow (n INTEGER);\
        CREATE TABLE \"synthetic_odd\"\"name\" (x INTEGER);\
        INSERT INTO synthetic_types (id, c_null, c_int, c_real, c_text, c_blob, c_req) \
            VALUES (1, NULL, 9007199254740993, 3.5, 'synthetic_text_value', x'cafebabe', 100);\
        INSERT INTO synthetic_types (id, c_null, c_int, c_real, c_text, c_blob, c_req) \
            VALUES (2, 'notnull', -42, -0.0, 'second_value', x'00ff', 200);",
    )
    .expect("populate standard schema");
    // NOTE: a bound NaN is normalized to NULL by this SQLite build (real,
    // engine-specific behavior). NaN/Infinity tagging is therefore exercised
    // via SQL expressions below (e.g. 1e400 -> +Infinity) and at the unit
    // level in value::tests::float_special_tags.
    for i in 0..11 {
        conn.execute("INSERT INTO synthetic_small (n) VALUES (?1)", [i])
            .expect("insert small");
    }
    // ~1 KiB text rows for the byte-ceiling test.
    let big_text = "z".repeat(1024);
    for _ in 0..8 {
        conn.execute(
            "INSERT INTO synthetic_bytetest (payload) VALUES (?1)",
            [&big_text[..]],
        )
        .expect("insert byte-test row");
    }
    conn.execute(
        "INSERT INTO synthetic_bigcell (big) VALUES (?1)",
        ["a".repeat(200)],
    )
    .expect("insert big cell");
    for i in 0..1000 {
        conn.execute("INSERT INTO synthetic_slow (n) VALUES (?1)", [i])
            .expect("insert slow");
    }
}

fn open_ro(db: &TempDb) -> Connection {
    SqliteAdapter
        .connect(&db.profile())
        .expect("open read-only via adapter")
}

fn run(conn: &mut Connection, sql: &str) -> db900db_connectors::BatchResult {
    let adapter = SqliteAdapter;
    adapter
        .execute(&mut *conn, &ExecuteRequest::new(sql), &DEFAULT_LIMITS)
        .expect("execute bounded select")
}

// ---------------------------------------------------------------------------
// Type fidelity
// ---------------------------------------------------------------------------

#[test]
fn type_fidelity_each_variant() {
    let db = TempDb::new("types", populate_standard);
    let mut conn = open_ro(&db);
    let res = run(
        &mut conn,
        "SELECT c_null, c_int, c_real, c_text, c_blob FROM synthetic_types WHERE id = 1",
    );
    let row = &res.envelope.rows[0];
    assert!(matches!(row.values[0], DbValue::Null), "NULL must be Null");
    assert!(
        matches!(row.values[1], DbValue::Integer { .. }),
        "INTEGER must be Integer"
    );
    assert!(
        matches!(row.values[2], DbValue::Float(FloatRepr::Finite(_))),
        "REAL must be Float finite"
    );
    assert!(
        matches!(row.values[3], DbValue::Text(_)),
        "TEXT must be Text"
    );
    assert!(
        matches!(row.values[4], DbValue::Binary(_)),
        "BLOB must be Binary"
    );
}

#[test]
fn type_fidelity_lossless_large_int() {
    // 2^53+1 cannot be represented exactly as f64 (rounds to 2^53). It MUST
    // arrive as DbValue::Integer with the exact decimal string.
    let db = TempDb::new("lossless", populate_standard);
    let mut conn = open_ro(&db);
    let res = run(&mut conn, "SELECT c_int FROM synthetic_types WHERE id = 1");
    let row = &res.envelope.rows[0];
    match &row.values[0] {
        DbValue::Integer {
            digits,
            bits,
            signed,
        } => {
            assert_eq!(digits, "9007199254740993", "large int must be exact");
            assert_eq!(*bits, 64);
            assert!(*signed);
        }
        other => panic!("expected Integer, got {other:?}"),
    }
}

#[test]
fn type_fidelity_blob_has_byte_length_and_base64() {
    let db = TempDb::new("blob", populate_standard);
    let mut conn = open_ro(&db);
    let res = run(&mut conn, "SELECT c_blob FROM synthetic_types WHERE id = 1");
    use db900db_connectors::BinaryContent;
    match &res.envelope.rows[0].values[0] {
        DbValue::Binary(b) => {
            assert_eq!(b.byte_length, 4, "cafebabe is 4 bytes");
            match &b.content {
                BinaryContent::InlineBase64(s) => assert_eq!(s, "yv66vg=="),
                other => panic!("expected inline base64, got {other:?}"),
            }
        }
        other => panic!("expected Binary, got {other:?}"),
    }
}

#[test]
fn type_fidelity_infinity_tag() {
    // This SQLite build produces +Infinity from an overflowing real literal
    // (1e400). The adapter MUST tag it as FloatRepr::PositiveInfinity, never
    // Null. NaN is not producible by this build (division by zero yields NULL;
    // math functions are not compiled in; a bound NaN is normalized to NULL),
    // so the NaN branch is proven at the unit level (value::float_special_tags).
    let db = TempDb::new("inf", populate_standard);
    let mut conn = open_ro(&db);
    let res = run(&mut conn, "SELECT 1e400");
    assert!(
        matches!(
            res.envelope.rows[0].values[0],
            DbValue::Float(FloatRepr::PositiveInfinity)
        ),
        "+Infinity must be FloatRepr::PositiveInfinity, not Null"
    );
    let res2 = run(&mut conn, "SELECT -1e400");
    assert!(
        matches!(
            res2.envelope.rows[0].values[0],
            DbValue::Float(FloatRepr::NegativeInfinity)
        ),
        "-Infinity must be FloatRepr::NegativeInfinity"
    );
}

// ---------------------------------------------------------------------------
// Discover / describe
// ---------------------------------------------------------------------------

#[test]
fn discover_lists_tables_and_views() {
    let db = TempDb::new("discover", populate_standard);
    let conn = open_ro(&db);
    let adapter = SqliteAdapter;
    let objects = adapter.discover(&conn).expect("discover");
    let names: Vec<&str> = objects.iter().map(|o| o.name.as_str()).collect();
    assert!(
        names.contains(&"synthetic_types"),
        "missing table: {names:?}"
    );
    assert!(names.contains(&"synthetic_view"), "missing view: {names:?}");
    let view = objects
        .iter()
        .find(|o| o.name == "synthetic_view")
        .expect("view present");
    assert!(matches!(view.kind, db900db_connectors::ObjectKind::View));
    let tbl = objects
        .iter()
        .find(|o| o.name == "synthetic_types")
        .expect("table present");
    assert!(matches!(tbl.kind, db900db_connectors::ObjectKind::Table));
    // An oddly-named object (quotes in its name) is still enumerated.
    assert!(
        names.iter().any(|n| n.contains("odd")),
        "odd-named table should be discovered: {names:?}"
    );
}

#[test]
fn discover_preserves_sqlite_prefix_names_and_hides_internal_tables() {
    let db = TempDb::new("sqlite_prefix", |conn| {
        conn.execute_batch(
            "CREATE TABLE sqliteSales (id INTEGER PRIMARY KEY AUTOINCREMENT);
             INSERT INTO sqliteSales DEFAULT VALUES;
             CREATE TABLE SQLiteMixed (id INTEGER);
             CREATE VIEW sqliteView AS SELECT id FROM sqliteSales;
             CREATE VIEW SQLiteMixedView AS SELECT id FROM SQLiteMixed;",
        )
        .expect("create prefix fixture");
        let internal: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name = 'sqlite_sequence'",
                [],
                |row| row.get(0),
            )
            .expect("check internal table");
        assert_eq!(internal, 1);
    });
    let conn = open_ro(&db);
    let adapter = SqliteAdapter;
    let objects = adapter.discover(&conn).expect("discover");
    for (name, is_view) in [
        ("sqliteSales", false),
        ("SQLiteMixed", false),
        ("sqliteView", true),
        ("SQLiteMixedView", true),
    ] {
        let object = objects
            .iter()
            .find(|object| object.name == name)
            .unwrap_or_else(|| panic!("missing {name}: {objects:?}"));
        assert_eq!(
            matches!(object.kind, db900db_connectors::ObjectKind::View),
            is_view
        );
        let desc = adapter
            .describe(&conn, object)
            .expect("describe discovered object");
        assert_eq!(
            desc.columns
                .iter()
                .map(|column| column.name.as_str())
                .collect::<Vec<_>>(),
            ["id"]
        );
    }
    assert!(!objects
        .iter()
        .any(|object| object.name.eq_ignore_ascii_case("sqlite_sequence")));
}

#[test]
fn describe_columns_and_affinity() {
    let db = TempDb::new("describe", populate_standard);
    let conn = open_ro(&db);
    let adapter = SqliteAdapter;
    let object = db900db_connectors::DatabaseObject {
        name: "synthetic_types".to_string(),
        kind: db900db_connectors::ObjectKind::Table,
        schema: Some("main".to_string()),
    };
    let desc = adapter.describe(&conn, &object).expect("describe");
    let names: Vec<&str> = desc.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        names,
        ["id", "c_null", "c_int", "c_real", "c_text", "c_blob", "c_req"]
    );
    let pk = desc.columns.iter().find(|c| c.name == "id").unwrap();
    assert!(pk.primary_key, "id is PRIMARY KEY");
    // An explicitly NOT NULL column reads back notnull=1 -> nullable=false.
    let req = desc.columns.iter().find(|c| c.name == "c_req").unwrap();
    assert!(!req.nullable, "c_req is declared NOT NULL");
    // A column without NOT NULL reads back notnull=0 -> nullable=true.
    let text_col = desc.columns.iter().find(|c| c.name == "c_text").unwrap();
    assert!(text_col.nullable, "c_text is nullable");
    let real_col = desc.columns.iter().find(|c| c.name == "c_real").unwrap();
    assert!(
        real_col.declared_type.eq_ignore_ascii_case("REAL"),
        "c_real affinity: {}",
        real_col.declared_type
    );
}

#[test]
fn describe_unknown_table_is_empty_not_error() {
    let db = TempDb::new("unknown", populate_standard);
    let conn = open_ro(&db);
    let adapter = SqliteAdapter;
    let object = db900db_connectors::DatabaseObject {
        name: "synthetic_does_not_exist".to_string(),
        kind: db900db_connectors::ObjectKind::Table,
        schema: Some("main".to_string()),
    };
    let desc = adapter
        .describe(&conn, &object)
        .expect("unknown table is not an error");
    assert!(desc.columns.is_empty(), "unknown table -> empty columns");
}

// ---------------------------------------------------------------------------
// Bounded results
// ---------------------------------------------------------------------------

#[test]
fn bounded_at_limit_passes() {
    let db = TempDb::new("atlimit", populate_standard);
    let mut conn = open_ro(&db);
    let adapter = SqliteAdapter;
    let mut limits = DEFAULT_LIMITS;
    limits.batch_row_absolute = 11; // exactly the row count
    let res = adapter
        .execute(
            &mut conn,
            &ExecuteRequest::new("SELECT n FROM synthetic_small"),
            &limits,
        )
        .expect("at-limit passes");
    assert_eq!(res.envelope.rows.len(), 11);
    assert!(!res.truncated, "at-limit result must not be truncated");
}

#[test]
fn bounded_limit_plus_one_truncates() {
    let db = TempDb::new("limitplus1", populate_standard);
    let mut conn = open_ro(&db);
    let adapter = SqliteAdapter;
    let mut limits = DEFAULT_LIMITS;
    limits.batch_row_absolute = 10; // one less than the row count (11)
    let res = adapter
        .execute(
            &mut conn,
            &ExecuteRequest::new("SELECT n FROM synthetic_small"),
            &limits,
        )
        .expect("limit+1 truncates (not error)");
    assert_eq!(
        res.envelope.rows.len(),
        10,
        "capped at the absolute row ceiling"
    );
    assert!(res.truncated, "limit+1 must signal truncation");
}

#[test]
fn execute_skip_returns_the_next_window() {
    let db = TempDb::new("skip", populate_standard);
    let mut conn = open_ro(&db);
    let adapter = SqliteAdapter;
    let mut limits = DEFAULT_LIMITS;
    limits.batch_row_absolute = 4;
    let mut request = ExecuteRequest::new("SELECT n FROM synthetic_small ORDER BY n");
    request.skip = 4;
    let res = adapter
        .execute(&mut conn, &request, &limits)
        .expect("skip execute");
    let values: Vec<i64> = res
        .envelope
        .rows
        .iter()
        .map(|r| match &r.values[0] {
            DbValue::Integer { digits, .. } => digits.parse().expect("int"),
            other => panic!("expected integer, got {other:?}"),
        })
        .collect();
    // synthetic_small is 0..=10 (11 rows). skip 4, take 4 → 4,5,6,7; more remain.
    assert_eq!(values, [4, 5, 6, 7]);
    assert!(res.truncated);
}

#[test]
fn bounded_byte_ceiling_truncates() {
    let db = TempDb::new("byteceil", populate_standard);
    let mut conn = open_ro(&db);
    let adapter = SqliteAdapter;
    let mut limits = DEFAULT_LIMITS;
    // ~3 KiB of payload rows exist; force a tight byte ceiling so only a couple
    // rows fit before truncation.
    limits.batch_byte_absolute = 3 * 1024;
    let res = adapter
        .execute(
            &mut conn,
            &ExecuteRequest::new("SELECT payload FROM synthetic_bytetest"),
            &limits,
        )
        .expect("byte ceiling truncates (not error)");
    assert!(res.truncated, "byte ceiling must signal truncation");
    assert!(
        res.envelope.rows.len() < 8,
        "fewer than all rows returned: {}",
        res.envelope.rows.len()
    );
    // The returned batch must itself satisfy the contract DoS guard.
    Envelope {
        rows: res.envelope.rows.clone(),
    }
    .validate(&limits)
    .expect("bounded batch passes contract validate");
}

#[test]
fn bounded_oversized_cell_rejects() {
    let db = TempDb::new("cellreject", populate_standard);
    let mut conn = open_ro(&db);
    let adapter = SqliteAdapter;
    let mut limits = DEFAULT_LIMITS;
    limits.cell_string_max = 16; // the 200-char cell far exceeds this
    let err = adapter
        .execute(
            &mut conn,
            &ExecuteRequest::new("SELECT big FROM synthetic_bigcell"),
            &limits,
        )
        .expect_err("oversized cell must reject");
    assert_eq!(err.category, ErrorCategory::ResourceLimit);
}

// ---------------------------------------------------------------------------
// Interrupt (std::thread, no tokio)
// ---------------------------------------------------------------------------

#[test]
fn interrupt_aborts_long_query() {
    let db = TempDb::new("interrupt", populate_standard);
    let conn = open_ro(&db);
    // Derive the interrupt handle BEFORE moving the connection into the worker
    // thread. The handle is safe to call from this thread while the query runs.
    let handle: SqliteInterruptHandle =
        <SqliteAdapter as EngineAdapter>::interrupt_handle(&conn).expect("interrupt handle");

    let outcome: Arc<
        Mutex<Option<Result<db900db_connectors::BatchResult, db900db_connectors::ContractError>>>,
    > = Arc::new(Mutex::new(None));
    let outcome_clone = outcome.clone();

    let join = thread::spawn(move || {
        let mut conn = conn;
        let adapter = SqliteAdapter;
        // A single-row aggregate over a 1000^3 cross-join: the first step
        // blocks for seconds (O(K^3) nested loops, O(1) memory), giving the
        // interrupt room to fire. Without interrupt it would not return here.
        let req = ExecuteRequest::new(
            "SELECT count(*) FROM synthetic_slow a, synthetic_slow b, synthetic_slow c",
        );
        let r = adapter.execute(&mut conn, &req, &DEFAULT_LIMITS);
        *outcome_clone.lock().unwrap() = Some(r);
    });

    // Give the query time to start and be mid-flight, then abort it.
    thread::sleep(Duration::from_millis(150));
    handle.interrupt();
    join.join().expect("worker thread panicked");

    let r = outcome.lock().unwrap().take().expect("outcome recorded");
    let err = r.expect_err("query should have been aborted");
    assert_eq!(
        err.category,
        ErrorCategory::Cancelled,
        "interrupt must map to Cancelled"
    );
}

// ---------------------------------------------------------------------------
// Read-only enforcement
// ---------------------------------------------------------------------------

#[test]
fn readonly_does_not_create_missing_file() {
    // Direct proof the SQLITE_OPEN_CREATE flag is NOT set: opening a path that
    // does not exist must fail (the adapter never creates a database file).
    let missing = std::env::temp_dir().join(format!(
        "db900db_sqlite_missing_{}_{}.sqlite",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    assert!(!missing.exists());
    let err = SqliteAdapter
        .connect(&SqliteProfile::new(missing.to_string_lossy()))
        .expect_err("missing file must not be created/opened");
    assert_eq!(err.category, ErrorCategory::Connection);
}

#[test]
fn uri_query_string_is_rejected() {
    // SQLITE_OPEN_URI would otherwise interpret `?mode=` query parameters.
    // The adapter must refuse any profile path containing `?` (except the
    // `:memory:` pseudo-path, which has none).
    let err = SqliteAdapter
        .connect(&SqliteProfile::new("file:synthetic.db?mode=rw"))
        .expect_err("URI query string must be refused");
    assert_eq!(err.category, ErrorCategory::Connection);
    assert_eq!(err.label.as_str(), "sqlite.uri_query_rejected");
    // Ordinary filesystem paths without `?` still go through (missing file is
    // a connection error from SQLite, not the URI guard).
    let missing = std::env::temp_dir().join(format!(
        "db900db_sqlite_uri_ok_{}_{}.sqlite",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let err = SqliteAdapter
        .connect(&SqliteProfile::new(missing.to_string_lossy()))
        .expect_err("missing ordinary path is still a connection error");
    assert_eq!(err.category, ErrorCategory::Connection);
    assert_ne!(err.label.as_str(), "sqlite.uri_query_rejected");
}

#[test]
fn readonly_refuses_writes_and_leaves_db_unchanged() {
    let db = TempDb::new("readonly", populate_standard);
    // Count the actual data rows via the adapter BEFORE attempting writes.
    let count_rows = |res: db900db_connectors::BatchResult| -> i64 {
        match &res.envelope.rows[0].values[0] {
            DbValue::Integer { digits, .. } => digits.parse().unwrap(),
            other => panic!("count(*) not an integer: {other:?}"),
        }
    };
    let before = {
        let mut conn = open_ro(&db);
        count_rows(run(&mut conn, "SELECT count(*) FROM synthetic_types"))
    };
    assert_eq!(before, 2, "baseline data row count");

    {
        let mut conn = open_ro(&db);
        let adapter = SqliteAdapter;
        for stmt in [
            "INSERT INTO synthetic_types (id, c_int, c_req) VALUES (999, 1, 1)",
            "CREATE TABLE synthetic_should_not_exist (x)",
            "DROP TABLE synthetic_types",
        ] {
            let err = adapter
                .execute(&mut conn, &ExecuteRequest::new(stmt), &DEFAULT_LIMITS)
                .expect_err("write/DDL must be refused on read-only connection");
            assert_eq!(
                err.category,
                ErrorCategory::AuthPermission,
                "write/DDL refusal must be AuthPermission (read-only): {stmt}"
            );
        }
    }

    // Re-open and confirm the DB is unmodified (data row count + objects).
    let mut conn = open_ro(&db);
    let after = count_rows(run(&mut conn, "SELECT count(*) FROM synthetic_types"));
    assert_eq!(after, 2, "data row count unchanged after refused writes");
    let adapter = SqliteAdapter;
    let objects = adapter.discover(&conn).expect("discover after writes");
    assert!(
        !objects
            .iter()
            .any(|o| o.name == "synthetic_should_not_exist"),
        "created table must not exist"
    );
    assert!(
        objects.iter().any(|o| o.name == "synthetic_types"),
        "dropped table must still exist"
    );
}

#[test]
fn readonly_gate_uses_classifier_with_stable_error_code() {
    let db = TempDb::new("classify", populate_standard);
    let mut conn = open_ro(&db);
    let adapter = SqliteAdapter;
    // Rows the M1 classifier (crate::classify) must refuse before the engine:
    // a DataWrite-class statement, an Admin-class statement (PRAGMA), a
    // CTE-prefixed mutation (WITH-resolution -> DataWrite), multi-statement
    // input, and a malformed CTE (fail-closed Unknown). The refusal keeps the
    // exact pre-classifier AuthPermission contract error (category + label),
    // so downstream consumers see no change.
    for stmt in [
        "INSERT INTO synthetic_types (id, c_req) VALUES (999, 1)",
        "PRAGMA writable_schema = ON",
        "WITH x AS (SELECT 1) INSERT INTO synthetic_small (n) SELECT * FROM x",
        "SELECT 1; DROP TABLE synthetic_types",
        "WITH (",
    ] {
        let err = adapter
            .execute(&mut conn, &ExecuteRequest::new(stmt), &DEFAULT_LIMITS)
            .expect_err("non-read-class statement must be refused");
        assert_eq!(
            err.category,
            ErrorCategory::AuthPermission,
            "refusal category for {stmt}"
        );
        assert_eq!(
            err.label.as_str(),
            "sqlite.non_read_statement",
            "stable error code for {stmt}"
        );
    }
    // The read path on the same connection is unaffected.
    run(&mut conn, "SELECT count(*) FROM synthetic_types");
    run(&mut conn, "WITH x AS (SELECT 1) SELECT * FROM x");
}

// ---------------------------------------------------------------------------
// Bundled engine and connection safeguards
// ---------------------------------------------------------------------------

#[test]
fn bundled_sqlite_matches_reviewed_release() {
    let db = TempDb::new("bundle", populate_standard);
    let mut conn = open_ro(&db);
    // Keep this independent of the driver metadata. A system library or a
    // patched amalgamation with the same version must also match the source ID.
    // https://www.sqlite.org/releaselog/3_55_0.html
    let result = run(
        &mut conn,
        "SELECT sqlite_version(), sqlite_source_id(), concat_ws('/', 'Fjäll', NULL, '東京')",
    );
    assert_eq!(rusqlite::version_number(), 3_055_000);
    assert_eq!(result.envelope.rows.len(), 1);
    assert_eq!(
        result.envelope.rows[0].values,
        [
            DbValue::Text("3.55.0".into()),
            DbValue::Text(
                "2026-12-07 14:18:39 c63252be05c68d554991a6c822b67595ea358916c16f2c27d1c611000e56a985"
                    .into()
            ),
            DbValue::Text("Fjäll/東京".into()),
        ]
    );
}

#[test]
fn no_extension_loading() {
    let db = TempDb::new("noext", populate_standard);
    let mut conn = open_ro(&db);
    let adapter = SqliteAdapter;
    // A missing library would fail even if loading were enabled. Require an
    // authorization refusal from SQLite itself, before adapter redaction.
    let elevated = SqliteAdapter::open_read_write(&db.profile()).expect("open for changes");
    for connection in [&conn, &elevated] {
        let refusal = connection
            .query_row("SELECT load_extension(NULL)", [], |row| {
                row.get::<_, Option<String>>(0)
            })
            .expect_err("SQL extension loading must be disabled");
        assert!(matches!(
            refusal,
            rusqlite::Error::SqliteFailure(_, Some(message)) if message == "not authorized"
        ));
    }
    let err = adapter
        .execute(
            &mut conn,
            &ExecuteRequest::new("SELECT load_extension('synthetic_not_a_library')"),
            &DEFAULT_LIMITS,
        )
        .expect_err("load_extension must be disabled");
    assert!(
        matches!(
            err.category,
            ErrorCategory::QuerySyntax | ErrorCategory::Unknown
        ),
        "disabled load_extension should be a query/unknown error: {:?}",
        err.category
    );
    // A normal read on the same connection still works (the failure is specific).
    run(&mut conn, "SELECT 1");
}

#[test]
fn no_attach_database() {
    let db = TempDb::new("noattach", populate_standard);
    let mut conn = open_ro(&db);
    let adapter = SqliteAdapter;
    // The SQLITE_OPEN_READ_ONLY flag does NOT block ATTACH (it attaches a
    // separate DB). The adapter's SELECT-only guard refuses it before it runs.
    let err = adapter
        .execute(
            &mut conn,
            &ExecuteRequest::new("ATTACH DATABASE 'file:synthetic_aux?mode=memory' AS aux"),
            &DEFAULT_LIMITS,
        )
        .expect_err("ATTACH must be refused by the SELECT-only guard");
    assert_eq!(
        err.category,
        ErrorCategory::AuthPermission,
        "ATTACH refusal category"
    );
}

// ---------------------------------------------------------------------------
// Error normalization + redaction
// ---------------------------------------------------------------------------

#[test]
fn syntax_error_is_redacted_and_secret_absent() {
    let db = TempDb::new("redact", populate_standard);
    let mut conn = open_ro(&db);
    let adapter = SqliteAdapter;
    // A non-existent table whose name embeds a secret-bearing kv. SQLite echoes
    // the name back in its "no such table" message. Discard the whole message.
    let secret = "leaktoken99XYZ";
    let sql = format!("SELECT * FROM \"synthetic_password={secret}\"");
    let err = adapter
        .execute(&mut conn, &ExecuteRequest::new(sql), &DEFAULT_LIMITS)
        .expect_err("no such table is an error");
    assert_eq!(err.category, ErrorCategory::QuerySyntax);
    assert_eq!(err.label.as_str(), "sqlite.query");
    assert_eq!(err.engine_code.as_ref().unwrap().as_str(), "SQLITE_ERROR");
    assert!(err.redacted_message.as_str().contains("table names"));
    let fields = format!("{err:?}");
    assert!(!fields.contains("synthetic_password"));
    assert!(!fields.contains(secret));
}

// ---------------------------------------------------------------------------
// Identifier quoting end-to-end (no interpolation)
// ---------------------------------------------------------------------------

#[test]
fn memory_db_opens_read_only_and_is_empty() {
    // The adapter supports the `:memory:` pseudo-path: it opens a fresh EMPTY
    // read-only in-memory database. Discover returns no objects (not an error),
    // and a scalar SELECT works. (Populate-then-read tests use temp files,
    // because a second `:memory:` connection would see a different empty DB.)
    let adapter = SqliteAdapter;
    let conn = adapter
        .connect(&SqliteProfile::new(":memory:"))
        .expect(":memory: opens read-only");
    let objects = adapter.discover(&conn).expect("discover on empty memory");
    assert!(objects.is_empty(), "fresh :memory: has no objects");
    let mut conn = conn;
    let res = run(&mut conn, "SELECT 1");
    assert_eq!(res.envelope.rows.len(), 1);
}

// ---------------------------------------------------------------------------
// Identifier quoting end-to-end (no interpolation)
// ---------------------------------------------------------------------------

#[test]
fn quoted_odd_identifier_describes() {
    let db = TempDb::new("quote", populate_standard);
    let conn = open_ro(&db);
    let adapter = SqliteAdapter;
    let objects = adapter.discover(&conn).expect("discover");
    let odd = objects
        .iter()
        .find(|o| o.name.contains("odd"))
        .expect("odd-named table discovered");
    let desc = adapter
        .describe(&conn, odd)
        .expect("describe odd-named table via quoted identifier");
    assert_eq!(desc.columns.len(), 1);
    assert_eq!(desc.columns[0].name, "x");
}

// Compile-time proof the interrupt handle is safe to use across threads
// (std::thread; no tokio). The handle is held on the caller thread while the
// connection runs a query on a worker thread.
#[test]
fn interrupt_handle_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<SqliteInterruptHandle>();
}
