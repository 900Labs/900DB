//! SPRINT-010 (DB-0010) discover/query/cancel integration proof.
//!
//! Extends [`app_connect.rs`]: now that the REAL application core
//! (`app::Db900App`) composes the REAL M0-05 supervisor with the REAL M0-07
//! SQLite read-only adapter, this module proves the three remaining session
//! operations against a SYNTHETIC temp database:
//!
//! 1. **discover**: enumerate tables/views with their columns + type affinity.
//! 2. **execute_query**: a SELECT returns LOSSLESS typed rows (`DbValue`).
//! 3. **execute_query read-only enforcement**: write/DDL (and the fail-closed
//!    unknown case) are refused at the app core because the session is
//!    read-only (NORTH-STAR invariant; defense-in-depth with the read-only
//!    connection flag).
//! 4. **cancel_operation**: a long-running query is aborted via the connection's
//!    `InterruptHandle` from another thread (std::thread; no tokio).
//!
//! The module under test is pulled in directly via `#[path]` (the desktop crate
//! is a `[[bin]]`, so `app` is not otherwise importable from `tests/`). No real
//! credentials, no network, no `tokio`, no `#[tauri::command]`. The temp DB is
//! created with a writable `rusqlite` connection (dev-only dep) and is fully
//! synthetic.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

use db900db_connectors::{DbValue, FloatRepr, DEFAULT_LIMITS};
use db900db_sqlite::browse::BROWSE_PAGE_SIZE;
use rusqlite::Connection;

// The `app` core lives in the binary crate; include it directly so this
// integration test compiles the SAME source the desktop binary ships.
#[allow(dead_code)]
#[path = "../src/app.rs"]
mod app;
#[path = "support/result_limits.rs"]
mod result_limits;

use app::{ColumnInfo, Db900App};

/// A synthetic SQLite temp database combining a typed schema (for discover/
/// query type-fidelity) and a 1000-row "slow" table (for the cancel test).
///
/// The file path is cached for the process lifetime (held in a `OnceLock`) so
/// the read-only connection opened against it stays valid for the whole test
/// run. Created + populated with a writable connection; the app core and the
/// adapter later open it READ-ONLY.
fn synthetic_db_path() -> String {
    static PATH: OnceLock<String> = OnceLock::new();
    PATH.get_or_init(|| {
        let file = std::env::temp_dir().join(format!(
            "900db-sprint010q-synthetic-{}.sqlite",
            std::process::id()
        ));
        let path = file.to_string_lossy().into_owned();
        let conn = Connection::open(&path).expect("open writable temp db");
        conn.execute_batch(
            "CREATE TABLE synthetic_types (\
                 id INTEGER PRIMARY KEY,\
                 label TEXT NOT NULL,\
                 score REAL,\
                 note TEXT\
             );\
             INSERT INTO synthetic_types (id, label, score, note) \
                 VALUES (1, 'alpha', 1.5, NULL), (2, 'beta', 2.25, 'two');\
             CREATE VIEW synthetic_types_v AS SELECT id, label FROM synthetic_types;\
             CREATE TABLE synthetic_slow (n INTEGER);",
        )
        .expect("create synthetic schema + rows");
        // 1000 rows -> a 3-way self cross-join is O(1000^3) CPU, O(1) memory,
        // so the first step of the aggregate blocks for seconds and gives the
        // interrupt room to fire (mirrors the adapter's interrupt test).
        for i in 0..1000 {
            conn.execute("INSERT INTO synthetic_slow (n) VALUES (?1)", [i])
                .expect("insert slow row");
        }
        // Checkpoint any WAL so the on-disk file is current before the
        // read-only open (the read-only open cannot checkpoint).
        let _ = conn.pragma_update(None, "wal_checkpoint", "TRUNCATE");
        drop(conn);
        path
    })
    .clone()
}

#[test]
fn discover_enumerates_tables_views_and_columns() {
    let app = Db900App::new();
    let info = app
        .connect_sqlite(&synthetic_db_path())
        .expect("read-only connect succeeds");

    let listed = app
        .discover(&info.session_id)
        .expect("discover returns the object list");
    assert!(!listed.truncated);
    let objects = listed.objects;

    // The table: present, kind "table"; columns load on describe (lazy).
    let table = objects
        .iter()
        .find(|o| o.name == "synthetic_types")
        .expect("the seeded table must be discoverable");
    assert_eq!(table.kind, "table");
    assert!(
        table.columns.is_empty(),
        "discover is names-only; columns come from describe"
    );
    let table = app
        .describe_object(&info.session_id, "synthetic_types")
        .expect("describe the seeded table");
    let table_cols: Vec<&str> = table.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(table_cols, ["id", "label", "score", "note"]);

    // Type affinity text comes straight from PRAGMA table_xinfo's declared type
    // (engine-supplied, untrusted, carried verbatim).
    let affinity: HashMap<&str, &str> = table
        .columns
        .iter()
        .map(|c: &ColumnInfo| (c.name.as_str(), c.type_affinity.as_str()))
        .collect();
    assert_eq!(affinity["id"], "INTEGER");
    assert_eq!(affinity["label"], "TEXT");
    assert_eq!(affinity["score"], "REAL");
    assert_eq!(affinity["note"], "TEXT");

    // The view: present, kind "view", with its projected columns.
    let view = objects
        .iter()
        .find(|o| o.name == "synthetic_types_v")
        .expect("the seeded view must be discoverable");
    assert_eq!(view.kind, "view");
    assert!(view.columns.is_empty());
    let view = app
        .describe_object(&info.session_id, "synthetic_types_v")
        .expect("describe the seeded view");
    let view_cols: Vec<&str> = view.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(view_cols, ["id", "label"]);
}

#[test]
fn execute_query_returns_lossless_typed_rows() {
    let app = Db900App::new();
    let info = app
        .connect_sqlite(&synthetic_db_path())
        .expect("read-only connect succeeds");

    let result = app
        .execute_query(
            &info.session_id,
            "SELECT id, label, score, note FROM synthetic_types ORDER BY id",
        )
        .expect("a SELECT must return typed rows");

    assert_eq!(result.columns, ["id", "label", "score", "note"]);
    assert!(!result.truncated);
    assert_eq!(result.rows.len(), 2, "both seeded rows are returned");

    // Row 1: id=1 (INTEGER), label='alpha' (TEXT), score=1.5 (REAL), note=NULL.
    let r0 = &result.rows[0];
    assert!(
        matches!(&r0[0], DbValue::Integer { digits, bits: 64, signed: true } if digits == "1"),
        "id must be a signed 64-bit integer: {:?}",
        r0[0]
    );
    assert!(
        matches!(&r0[1], DbValue::Text(t) if t == "alpha"),
        "label must be text: {:?}",
        r0[1]
    );
    assert!(
        matches!(&r0[2], DbValue::Float(FloatRepr::Finite(s)) if s == "1.5"),
        "score must be a finite float preserving the shortest round-trip text: {:?}",
        r0[2]
    );
    assert!(
        matches!(&r0[3], DbValue::Null),
        "note must be a distinct NULL: {:?}",
        r0[3]
    );

    // Row 2: id=2, label='beta', score=2.25, note='two'.
    let r1 = &result.rows[1];
    assert!(
        matches!(&r1[0], DbValue::Integer { digits, .. } if digits == "2"),
        "second id: {:?}",
        r1[0]
    );
    assert!(
        matches!(&r1[3], DbValue::Text(t) if t == "two"),
        "second note: {:?}",
        r1[3]
    );
}

#[test]
fn execute_query_rejects_write_ddl_and_unknown() {
    // Read-only is the default. The app core's leading-keyword classification is
    // a SAFETY AID (not the authorization boundary — the read-only connection
    // flag is): write, DDL, and any unrecognized statement are refused here
    // because the session is read-only. "Unknown fails into the stricter
    // mutation barrier" (DEC-0003).
    let app = Db900App::new();
    let info = app
        .connect_sqlite(&synthetic_db_path())
        .expect("read-only connect succeeds");
    let sid = &info.session_id;

    // write / DDL / unknown statements — all must be refused.
    let refused = [
        "INSERT INTO synthetic_types (id, label, score, note) VALUES (9, 'x', 0, NULL)",
        "UPDATE synthetic_types SET label = 'y'",
        "DELETE FROM synthetic_types",
        "CREATE TABLE nope (x INTEGER)",
        "DROP TABLE synthetic_types",
        "ALTER TABLE synthetic_types ADD COLUMN extra INTEGER",
        "VACUUM",
        "PRAGMA user_version = 1",
        "TOTALLY UNKNOWN KEYWORD SELECT 1",
    ];
    for sql in refused {
        let err = app
            .execute_query(sid, sql)
            .expect_err("write/ddl/unknown must be rejected by the read-only session");
        let msg = format!("{err}");
        assert!(
            msg.contains("read-only"),
            "expected a read-only refusal for {sql:?}, got: {msg}"
        );
    }

    // Discrimination: a genuine read still works after the refused attempts.
    let rows = app
        .execute_query(sid, "SELECT COUNT(*) FROM synthetic_types")
        .expect("a read must still succeed after refused write/ddl attempts");
    assert_eq!(rows.rows.len(), 1, "the count query returns a single row");
    assert!(
        matches!(&rows.rows[0][0], DbValue::Integer { digits, .. } if digits == "2"),
        "count(*) of the two seeded rows: {:?}",
        rows.rows[0][0]
    );
}

#[test]
fn sql_input_errors_keep_the_sqlite_code_without_echoing_sql() {
    let conn = Connection::open_in_memory().unwrap();
    let sql = "SELECT 'literal_marker', FROM synthetic_table";
    let err = conn.prepare(sql).unwrap_err();
    assert!(matches!(err, rusqlite::Error::SqlInputError { .. }));
    let normalized = db900db_sqlite::error::normalize(err);
    let wire = serde_json::to_string(&normalized).unwrap();
    assert!(!wire.contains("literal_marker"));
    assert!(!wire.contains("SELECT"));
    assert_eq!(normalized.engine_code.unwrap().as_str(), "SQLITE_ERROR");
    assert_eq!(normalized.label.as_str(), "sqlite.query");
    assert_eq!(
        normalized.category,
        db900db_connectors::ErrorCategory::QuerySyntax
    );
    assert_eq!(
        normalized.retry,
        db900db_connectors::RetryClassification::Never
    );

    // Both command paths return the AppError display string over IPC.
    let app = Db900App::new();
    let sid = app.connect_sqlite(":memory:").unwrap().session_id;
    for err in [
        app.start_query(&sid, sql).unwrap_err(),
        app.execute_query(&sid, "SELECT * FROM missing_table_marker")
            .unwrap_err(),
    ] {
        let message = err.to_string();
        assert!(!message.contains("_marker"));
        assert!(!message.contains("SELECT"));
        assert!(message.ends_with("[sqlite.query]"));
    }
    let rows = app
        .execute_query(&sid, "SELECT 'literal_marker'")
        .unwrap()
        .rows;
    assert_eq!(rows[0][0], DbValue::Text("literal_marker".into()));
}

#[test]
fn cancel_operation_aborts_a_long_query() {
    // A long query runs on a worker thread holding only the per-session
    // CONNECTION lock; cancel reads the pre-computed InterruptHandle (under the
    // short-lived session-table lock) and aborts it from this thread. No tokio,
    // no deadlock between the running query and its cancel.
    let app = Db900App::new();
    let info = app
        .connect_sqlite(&synthetic_db_path())
        .expect("read-only connect succeeds");
    let sid = info.session_id.clone();

    // O(1000^3) CPU, O(1) memory: the first step of the aggregate blocks for
    // seconds, giving the interrupt room to fire. Without interrupt it would not
    // return here.
    let long_sql = "SELECT count(*) FROM synthetic_slow a, synthetic_slow b, synthetic_slow c";

    let outcome = thread::scope(|s| -> Result<app::QueryResult, app::AppError> {
        let worker = s.spawn(|| app.execute_query(&sid, long_sql));
        // Give the query time to start and be mid-flight, then abort it.
        thread::sleep(Duration::from_millis(250));
        app.cancel_operation(&sid)
            .expect("cancel_operation must succeed for a known session");
        worker.join().expect("worker thread panicked")
    });

    let err = outcome.expect_err("the long query must be aborted by the interrupt");
    let msg = format!("{err}");
    assert!(
        msg.contains("sqlite.interrupt"),
        "expected an interrupt/cancellation error (label sqlite.interrupt), got: {msg}"
    );
}

#[test]
fn execute_query_reports_truncation_and_engine_columns() {
    let file = std::env::temp_dir().join(format!(
        "900db-truncation-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time")
            .as_nanos()
    ));
    let path = file.to_string_lossy().into_owned();
    {
        let conn = Connection::open(&path).expect("writable temp");
        conn.execute_batch("CREATE TABLE t (n INTEGER);")
            .expect("create");
        for i in 0..201 {
            conn.execute("INSERT INTO t (n) VALUES (?1)", [i])
                .expect("insert");
        }
        let _ = conn.pragma_update(None, "wal_checkpoint", "TRUNCATE");
    }
    let app = Db900App::new();
    let info = app.connect_sqlite(&path).expect("connect");
    let result = app
        .execute_query(&info.session_id, "SELECT n FROM t ORDER BY n")
        .expect("select");
    assert_eq!(result.columns, ["n"]);
    assert_eq!(result.rows.len(), 200);
    assert!(result.truncated, "201 rows must set the truncation flag");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn start_query_then_next_batch_pulls_100_row_windows() {
    let file = std::env::temp_dir().join(format!(
        "900db-pull-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time")
            .as_nanos()
    ));
    let path = file.to_string_lossy().into_owned();
    {
        let conn = Connection::open(&path).expect("writable temp");
        conn.execute_batch("CREATE TABLE t (n INTEGER);")
            .expect("create");
        for i in 0..250 {
            conn.execute("INSERT INTO t (n) VALUES (?1)", [i])
                .expect("insert");
        }
        let _ = conn.pragma_update(None, "wal_checkpoint", "TRUNCATE");
    }
    let app = Db900App::new();
    let info = app.connect_sqlite(&path).expect("connect");
    let first = app
        .start_query(&info.session_id, "SELECT n FROM t ORDER BY n")
        .expect("start");
    assert_eq!(first.columns, ["n"]);
    assert_eq!(first.rows.len(), 100);
    assert!(first.truncated);

    let first_token = first.next_token.as_deref().expect("next window");
    let second = app.next_batch(&info.session_id, first_token).expect("next");
    assert!(app.next_batch(&info.session_id, first_token).is_err());
    assert_eq!(second.rows.len(), 100);
    assert!(second.truncated);
    let first_last = match &first.rows[99][0] {
        DbValue::Integer { digits, .. } => digits.as_str(),
        _ => panic!("int"),
    };
    let second_first = match &second.rows[0][0] {
        DbValue::Integer { digits, .. } => digits.as_str(),
        _ => panic!("int"),
    };
    assert_eq!(first_last, "99");
    assert_eq!(second_first, "100");

    let second_token = second.next_token.as_deref().expect("last window");
    let third = app
        .next_batch(&info.session_id, second_token)
        .expect("last window");
    assert_eq!(third.rows.len(), 50);
    assert!(!third.truncated);
    assert!(third.next_token.is_none());
    let err = app
        .next_batch(&info.session_id, second_token)
        .expect_err("no remaining batch");
    assert!(format!("{err}").contains("no remaining batch"));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn sqlite_result_limits_match_the_bundled_engine() {
    let limits: serde_json::Value =
        serde_json::from_str(include_str!("data/sqlite-result-limits.json")).unwrap();
    assert_eq!(
        limits,
        serde_json::json!({
            "sqlite_version": rusqlite::version(),
            "browse_page_rows": BROWSE_PAGE_SIZE,
            "query_batch_rows": BROWSE_PAGE_SIZE,
            "query_preview_rows": DEFAULT_LIMITS.preview_row_cap,
            "browse_page_estimated_bytes": DEFAULT_LIMITS.batch_byte_absolute,
            "query_batch_estimated_bytes": DEFAULT_LIMITS.batch_byte_absolute,
            "query_preview_estimated_bytes": DEFAULT_LIMITS.preview_byte_cap,
        })
    );
}

#[test]
fn preview_distinguishes_exact_row_cap_from_extra_rows() {
    let app = Db900App::new();
    let sid = app.connect_sqlite(":memory:").unwrap().session_id;
    for count in [100, 101, 1_000, 1_001] {
        let sql = format!("WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<{count}) SELECT n FROM seq");
        let mut batch = app.start_query(&sid, &sql).unwrap();
        let mut seen = 0;
        let expected = count.min(DEFAULT_LIMITS.preview_row_cap);
        loop {
            assert_eq!(batch.rows.len(), (expected - seen).min(BROWSE_PAGE_SIZE));
            for row in &batch.rows {
                seen += 1;
                assert!(
                    matches!(&row[0], DbValue::Integer { digits, .. } if digits == &seen.to_string())
                );
            }
            assert_eq!(batch.truncated, seen < count);
            assert_eq!(batch.next_token.is_some(), seen < expected);
            let Some(token) = batch.next_token else { break };
            batch = app.next_batch(&sid, &token).unwrap();
        }
    }
}

#[test]
fn preview_byte_cap_stops_even_with_less_than_a_frame_left() {
    let app = Db900App::new();
    let sid = app.connect_sqlite(":memory:").unwrap().session_id;
    // Seven full cells and one variable cell. With width 65,512 the row
    // plus envelope costs exactly 512 KiB under the adapter's estimator.
    let cells = ["printf('%.*c', 65512, char(34))"; 7].join(", ");
    for (width, count, truncated) in [
        (65512, 16, false),
        (65512, 17, true),
        (65511, 17, true),
        (65513, 1, true),
    ] {
        let sql = format!("WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<{count}) SELECT {cells}, printf('%0{width}d', n) FROM seq");
        let mut batch = app.start_query(&sid, &sql).unwrap();
        if width == 65513 {
            assert!(
                batch.rows.is_empty(),
                "a row larger than one batch cannot fit"
            );
        } else {
            for n in 1..=16 {
                assert_eq!(batch.rows.len(), 1);
                let DbValue::Text(value) = &batch.rows[0][7] else {
                    panic!("text expected")
                };
                assert_eq!(value.len(), width);
                assert_eq!(value.trim_start_matches('0'), n.to_string());
                if n < 16 {
                    assert!(batch.truncated);
                    batch = app
                        .next_batch(&sid, batch.next_token.as_deref().unwrap())
                        .unwrap();
                }
            }
        }
        assert_eq!(batch.truncated, truncated);
        assert!(batch.next_token.is_none());
        assert!(serde_json::to_value(&batch).unwrap()["next_token"].is_null());
        if width == 65512 {
            let json_bytes = serde_json::to_vec(&batch).unwrap().len();
            let estimated = result_limits::estimated_bytes(batch.rows);
            assert_eq!(estimated, DEFAULT_LIMITS.batch_byte_absolute);
            assert!(json_bytes > estimated);
        }
    }
}

#[test]
fn preview_stops_when_the_next_row_cannot_fit_the_remaining_budget() {
    let app = Db900App::new();
    let sid = app.connect_sqlite(":memory:").unwrap().session_id;
    // Sixteen batches of eight rows leave exactly 512 estimated bytes.
    // The final envelope needs 80 bytes of framing plus its text.
    for width in [432, 433] {
        let sql = format!(
            "WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<129)
            SELECT printf('%0*d', CASE WHEN n<=128 THEN 65480 ELSE {width} END, n) FROM seq"
        );
        let mut batch = app.start_query(&sid, &sql).unwrap();
        let mut bytes = 0;
        for _ in 0..16 {
            assert_eq!(batch.rows.len(), 8);
            assert!(batch.truncated);
            bytes += result_limits::estimated_bytes(batch.rows);
            batch = app
                .next_batch(&sid, batch.next_token.as_deref().unwrap())
                .unwrap();
        }
        assert_eq!(DEFAULT_LIMITS.preview_byte_cap - bytes, 512);
        assert!(batch.next_token.is_none());
        assert_eq!(batch.truncated, width == 433);
        if width == 432 {
            assert_eq!(batch.rows, [vec![DbValue::Text(format!("{:0432}", 129))]]);
            assert_eq!(
                bytes + result_limits::estimated_bytes(batch.rows),
                DEFAULT_LIMITS.preview_byte_cap
            );
        } else {
            assert!(batch.rows.is_empty());
        }
    }
    assert_eq!(app.execute_query(&sid, "SELECT 1").unwrap().rows.len(), 1);
}

#[test]
fn stale_preview_cannot_consume_a_replacement_or_other_session() {
    let app = Db900App::new();
    let first = app.connect_sqlite(":memory:").unwrap().session_id;
    let second = app.connect_sqlite(":memory:").unwrap().session_id;
    let sql = "WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<101) SELECT n FROM seq";
    let old = app.start_query(&first, sql).unwrap().next_token.unwrap();
    let other = app.start_query(&second, sql).unwrap().next_token.unwrap();
    let current = app.start_query(&first, sql).unwrap().next_token.unwrap();
    assert!(app.next_batch(&first, &old).is_err());
    assert!(app.next_batch(&second, &old).is_err());
    assert_eq!(app.next_batch(&first, &current).unwrap().rows.len(), 1);
    app.cancel_operation(&second).unwrap();
    assert!(app.next_batch(&second, &other).is_err());
}

#[test]
fn next_batch_without_start_is_refused() {
    let app = Db900App::new();
    let info = app.connect_sqlite(&synthetic_db_path()).expect("connect");
    let err = app
        .next_batch(&info.session_id, "stale")
        .expect_err("no active read");
    assert!(format!("{err}").contains("start a query first"));
}

#[test]
fn start_query_refuses_writes_like_execute_query() {
    let app = Db900App::new();
    let info = app.connect_sqlite(&synthetic_db_path()).expect("connect");
    let err = app
        .start_query(&info.session_id, "DELETE FROM synthetic_types")
        .expect_err("write");
    assert!(format!("{err}").contains("reviewed mutation"));
}
