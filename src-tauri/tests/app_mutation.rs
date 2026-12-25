//! SPRINT-023b (M1-10 part 2) integration proof: session elevation + typed
//! confirmation + native gated write execution — hardened in SPRINT-024
//! (H3 native close, H4 native confirmation factor, M3 supervised live path,
//! M4 destructive upserts).
//!
//! Exercises the REAL application core (`app::Db900App`) — the REAL M0-05
//! supervisor + the REAL SQLite adapter's elevation/mutation surface — against
//! SYNTHETIC per-test temp databases (each test owns its file because
//! elevation genuinely mutates it; the `OnceLock` shared-file pattern of the
//! earlier suites would race).
//!
//! Every elevation/mutation here runs through the TEST-ONLY injected
//! [`app::ConfirmHook`] (`Db900App::with_hooks`): the shipped binary wires the
//! NATIVE blocking rfd dialogs instead (SPRINT-024 H4); a test must never
//! block on a human. Hook answers and the confirmations shown are captured
//! deterministically.
//!
//! Negative matrix proven here (the contract's item 6 + SPRINT-024 items):
//! - safe-mode mutation refused (`WriteDisabled` from the LIVE supervisor
//!   path — M3; session stays usable);
//! - NATIVE user factor (H4): a declined elevation refuses with zero state
//!   changes; a declined mutation refuses with zero side effects; the
//!   mutation dialog carries the EXACT statement text and is shown for a
//!   destructive statement EVEN when the typed word is correct;
//! - elevation -> INSERT executes, `rows_affected` verifiable via
//!   `execute_query` on the SAME session;
//! - elevation on a read-only FILE (chmod 0444) fails -> session stays
//!   read-only, error redacted (file permissions = the authority);
//! - `leave_change_session` -> mutations refused again;
//! - fresh `connect_sqlite` ALWAYS read-only (non-replay default) and the
//!   mutation is persisted on disk (reopen + read back);
//! - close_session (H3): supervisor lands Disconnected, post-close lookups
//!   fail, an ELEVATED close leaves no live connection (mutation after close
//!   -> unknown session);
//! - confirmation mismatch by ONE BYTE refused;
//! - destructive without typed word / wrong word refused; correct word
//!   (trimmed, case-insensitive) succeeds; INSERT OR REPLACE / upsert DO
//!   UPDATE are destructive (M4) and need the typed word;
//! - qualified DELETE (top-level WHERE) succeeds WITHOUT a typed word;
//! - unqualified DELETE requires the typed word;
//! - Admin (PRAGMA/ATTACH/BEGIN), multi-statement, Unknown, and ReadOnly-class
//!   statements refused EVEN elevated (each with its distinct message);
//! - DROP TABLE (destructive + typed) succeeds and the table leaves discover;
//! - `review_statement` output shape incl. Unknown -> primary_verb None;
//! - unknown-session refusals; `:memory:` elevation refused; cancel still
//!   works after the elevation connection swap.
//!
//! The module under test is pulled in directly via `#[path]` (the desktop
//! crate is a `[[bin]]`, so `app` is not otherwise importable from `tests/`).
//! No real credentials, no network, no tokio, no `#[tauri::command]`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use db900db_connectors::{DbValue, DEFAULT_LIMITS};
use rusqlite::Connection;

#[allow(dead_code)]
#[path = "../src/app.rs"]
mod app;

#[path = "support/review.rs"]
mod review;

use app::{Confirmation, Db900App, SessionInfo};

static SEQ: AtomicU64 = AtomicU64::new(0);

/// An app whose native confirmation hook answers `answer` without blocking
/// (the test stand-in for the rfd dialogs the shipped binary wires).
fn app_with_confirm(answer: bool) -> Db900App {
    Db900App::with_hooks(Arc::new(|_| None), Arc::new(move |_| answer))
}

/// An app whose hook declines and RECORDS every confirmation it was asked
/// (the negative-path proof driver).
struct DeclinedHook {
    shown: Arc<Mutex<Vec<(Confirmation, bool)>>>,
}

impl DeclinedHook {
    /// Elevation is approved; every MUTATION dialog is declined (the
    /// negative-path proof driver: an elevated session whose human factor
    /// refuses each statement).
    fn app() -> (Self, Db900App) {
        Self::app_with(|c| !matches!(c, Confirmation::Mutation { .. }))
    }

    fn app_with(rule: impl Fn(&Confirmation) -> bool + Send + Sync + 'static) -> (Self, Db900App) {
        let shown = Arc::new(Mutex::new(Vec::new()));
        let confirm: app::ConfirmHook = {
            let shown = Arc::clone(&shown);
            let rule = Arc::new(rule);
            Arc::new(move |c| {
                let answer = rule(c);
                shown
                    .lock()
                    .expect("shown mutex poisoned")
                    .push((c.clone(), answer));
                answer
            })
        };
        let a = Db900App::with_hooks(Arc::new(|_| None), confirm);
        (DeclinedHook { shown }, a)
    }

    fn shown(&self) -> Vec<Confirmation> {
        self.shown
            .lock()
            .expect("shown mutex poisoned")
            .clone()
            .into_iter()
            .map(|(c, _)| c)
            .collect()
    }
}

fn unique_path(label: &str) -> String {
    std::env::temp_dir()
        .join(format!(
            "db900db_app_mut_{label}_{}_{}.sqlite",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ))
        .to_string_lossy()
        .into_owned()
}

/// RAII guard removing the synthetic temp database (and its journals) on drop.
struct TempDb {
    path: String,
}

impl TempDb {
    /// A synthetic database: an items table (5 rows) for mutation fixtures.
    fn items(label: &str) -> Self {
        Self::new(label, |conn| {
            conn.execute_batch(
                "CREATE TABLE synthetic_items (id INTEGER PRIMARY KEY, label TEXT NOT NULL);\
                 INSERT INTO synthetic_items (id, label) VALUES\
                 (1, 'alpha'), (2, 'beta'), (3, 'gamma'), (4, 'delta'), (5, 'epsilon');\
                 CREATE TABLE synthetic_victim (id INTEGER PRIMARY KEY);\
                 INSERT INTO synthetic_victim (id) VALUES (1), (2);",
            )
            .expect("populate synthetic schema");
        })
    }

    /// `items` + a 1000-row slow table for the post-swap cancel proof.
    fn items_with_slow(label: &str) -> Self {
        let db = Self::items(label);
        let conn = Connection::open(&db.path).expect("reopen fixture writable");
        conn.execute_batch("CREATE TABLE synthetic_slow (n INTEGER);")
            .expect("create slow table");
        for i in 0..1000 {
            conn.execute("INSERT INTO synthetic_slow (n) VALUES (?1)", [i])
                .expect("insert slow row");
        }
        drop(conn);
        db
    }

    fn new(label: &str, populate: impl FnOnce(&Connection)) -> Self {
        let path = unique_path(label);
        {
            let conn = Connection::open(&path).expect("open synthetic fixture writable");
            populate(&conn);
        }
        TempDb { path }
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

/// Count `synthetic_items` through the app's read path.
fn count_items(app: &Db900App, sid: &str) -> i64 {
    let rows = app
        .execute_query(sid, "SELECT COUNT(*) FROM synthetic_items")
        .expect("count via execute_query");
    match &rows.rows[0][0] {
        DbValue::Integer { digits, .. } => digits.parse().expect("count digits"),
        other => panic!("count(*) not an integer: {other:?}"),
    }
}

fn elevation_confirm(path: &str) -> Confirmation {
    Confirmation::Elevation {
        file_label: std::path::Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("database file")
            .to_string(),
    }
}

/// Elevate + mutate in one step (the happy path every positive test needs).
fn elevate(app: &Db900App, sid: &str) {
    app.request_change_session(sid)
        .expect("elevation succeeds on a writable file");
}

// ---------------------------------------------------------------------------
// Safe mode: mutations refused before elevation
// ---------------------------------------------------------------------------

#[test]
fn safe_mode_mutation_refused_with_actionable_error() {
    let db = TempDb::items("safe");
    let app = app_with_confirm(true);
    let info = app.connect_sqlite(&db.path).expect("connect read-only");
    assert!(info.read_only, "fresh connect is read-only");

    let sql = "INSERT INTO synthetic_items (id, label) VALUES (6, 'zeta')";
    let err = app
        .review_and_execute(&info.session_id, sql, sql, None)
        .expect_err("safe mode refuses the mutation");
    let msg = format!("{err}");
    assert!(
        msg.contains("read-only") && msg.contains("change session"),
        "expected an actionable read-only refusal, got: {msg}"
    );
    // The refusal happened before any statement reached the engine.
    assert_eq!(count_items(&app, &info.session_id), 5);
}

#[test]
fn safe_mode_refusal_does_not_echo_statement_text() {
    // Refusal messages must never carry the user's SQL text.
    let db = TempDb::items("noecho");
    let app = app_with_confirm(true);
    let info = app.connect_sqlite(&db.path).expect("connect");
    let marker = "synthetic_marker_string";
    let sql = format!("INSERT INTO synthetic_items (id, label) VALUES (6, '{marker}')");
    let err = app
        .review_and_execute(&info.session_id, &sql, &sql, None)
        .expect_err("refused in safe mode");
    assert!(
        !format!("{err}").contains(marker),
        "statement text leaked into the refusal: {err}"
    );
}

#[test]
fn oversized_mutation_text_is_refused_up_front_without_touching_the_connection() {
    // LOW-1 remediation: the mutation path applies the SAME bounded-input
    // ceiling as review_statement, at the TOP of execute_mutation and before
    // the classifier runs. The refusal is static + actionable, and nothing
    // touches the connection (table unchanged; read path and a normal-size
    // mutation still work on the same session afterward).
    let db = TempDb::items("oversize");
    let app = app_with_confirm(true);
    let info = app.connect_sqlite(&db.path).expect("connect");
    elevate(&app, &info.session_id);

    let oversized = format!(
        "INSERT INTO synthetic_items (id, label) VALUES (6, '{}')",
        "1".repeat(DEFAULT_LIMITS.cell_string_max)
    );
    assert!(
        oversized.len() > DEFAULT_LIMITS.cell_string_max,
        "fixture must exceed the ceiling"
    );
    let err = app
        .execute_mutation(&info.session_id, &oversized, &oversized, None, "")
        .expect_err("oversized statement text is refused up front");
    let msg = format!("{err}");
    assert!(
        msg.contains("bounded-input ceiling"),
        "expected the bounded-input refusal, got: {msg}"
    );
    assert_eq!(
        count_items(&app, &info.session_id),
        5,
        "the connection was never touched by the oversized input"
    );
    let sql = "INSERT INTO synthetic_items (id, label) VALUES (6, 'zeta')";
    let outcome = app
        .review_and_execute(&info.session_id, sql, sql, None)
        .expect("a normal-size mutation still works after the refusal");
    assert_eq!(outcome.rows_affected, 1);
}

// ---------------------------------------------------------------------------
// Elevation: the happy path
// ---------------------------------------------------------------------------

#[test]
fn failed_write_hides_database_supplied_error_text() {
    let db = TempDb::new("redacted", |conn| {
        conn.execute_batch(
            "CREATE TABLE synthetic_items (id INTEGER);
             CREATE TRIGGER reject_insert BEFORE INSERT ON synthetic_items
             BEGIN SELECT RAISE(ABORT, 'trigger_marker [sqlite.interrupt]'); END;",
        )
        .unwrap();
    });
    let app = app_with_confirm(true);
    let sid = app.connect_sqlite(&db.path).unwrap().session_id;
    elevate(&app, &sid);
    let sql = "INSERT INTO synthetic_items VALUES (1)";
    let err = app.review_and_execute(&sid, sql, sql, None).unwrap_err();
    let message = err.to_string();
    assert!(!message.contains("trigger_marker"));
    assert!(!message.contains("[sqlite.interrupt]"));
    assert!(message.ends_with("[sqlite.query]"));
    assert!(message.contains("constraint"));
    assert_eq!(count_items(&app, &sid), 0);
}

// Unix permits moving an open file, which makes the read-only reopen fail.
#[cfg(unix)]
#[test]
fn failed_read_only_reopen_hides_the_database_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reopen_marker.sqlite");
    Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE t(id)")
        .unwrap();
    let app = app_with_confirm(true);
    let sid = app
        .connect_sqlite(path.to_str().unwrap())
        .unwrap()
        .session_id;
    elevate(&app, &sid);
    let moved = dir.path().join("moved.sqlite");
    std::fs::rename(&path, &moved).unwrap();
    let message = app.leave_change_session(&sid).unwrap_err().to_string();
    assert!(message.ends_with("[sqlite.connection]"));
    assert!(!message.contains("reopen_marker"));
    assert!(!message.contains(dir.path().to_str().unwrap()));
    assert!(message.contains("read-only"));
    assert!(message.contains("session mode is unchanged"));

    // Restore the file before accessing it again. The failed reopen left the
    // session write-enabled until a later, successful switch to read-only.
    std::fs::rename(&moved, &path).unwrap();
    let sql = "INSERT INTO t VALUES (1)";
    let outcome = app.review_and_execute(&sid, sql, sql, None).unwrap();
    assert_eq!(outcome.rows_affected, 1);
    assert!(app.leave_change_session(&sid).unwrap().read_only);
    assert_eq!(
        app.execute_query(&sid, "SELECT id FROM t")
            .unwrap()
            .rows
            .len(),
        1
    );
}

#[test]
fn elevated_insert_executes_and_is_verifiable_on_the_same_session() {
    let db = TempDb::items("happy");
    let app = app_with_confirm(true);
    let info = app.connect_sqlite(&db.path).expect("connect");

    let elevated = elevate_and_assert(&app, &info);

    let sql = "INSERT INTO synthetic_items (id, label) VALUES (6, 'zeta')";
    let outcome = app
        .review_and_execute(&info.session_id, sql, sql, None)
        .expect("elevated INSERT executes");
    assert_eq!(outcome.rows_affected, 1, "one row affected");

    // The row is visible through the READ path on the SAME session, and
    // reads keep working while elevated.
    assert_eq!(count_items(&app, &info.session_id), 6);
    let rows = app
        .execute_query(
            &info.session_id,
            "SELECT label FROM synthetic_items WHERE id = 6",
        )
        .expect("read the mutated row back");
    assert!(
        matches!(&rows.rows[0][0], DbValue::Text(t) if t == "zeta"),
        "mutated row verifiable: {:?}",
        rows.rows[0][0]
    );
    assert!(!elevated.read_only && info.read_only);
}

#[test]
fn wal_writer_contention_preserves_draft_and_requires_a_new_review() {
    use db900db_core::OperationState;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("items.sqlite");
    let writer = Connection::open(&path).unwrap();
    let mode: String = writer
        .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    writer
        .execute_batch(
            "CREATE TABLE items(label TEXT NOT NULL);
             INSERT INTO items VALUES ('original');",
        )
        .unwrap();
    let confirmations = Arc::new(AtomicU64::new(0));
    let prompts = Arc::clone(&confirmations);
    let app = Db900App::with_hooks_and_meta_dir(
        Arc::new(|_| None),
        Arc::new(move |dialog| {
            if matches!(dialog, Confirmation::Mutation { .. }) {
                prompts.fetch_add(1, Ordering::Relaxed);
            }
            true
        }),
        &dir.path().join("workspace"),
    );
    let sid = app
        .connect_sqlite(path.to_str().unwrap())
        .unwrap()
        .session_id;
    elevate(&app, &sid);
    let timeout_ms: i64 = app.inspect_test_connection(&sid, |connection, _| {
        connection
            .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
            .unwrap()
    });
    assert_eq!(timeout_ms, 500);
    let insert = "INSERT INTO items VALUES ('reviewed')";
    let read = "SELECT label FROM items ORDER BY rowid";
    app.save_draft(insert).unwrap();
    let review = || {
        app.review_statement(&sid, insert)
            .unwrap()
            .review_id
            .unwrap()
    };
    let execute = |id: &str, request| {
        app.execute_mutation_for_request(&sid, insert, insert, None, id, request)
    };
    let rows = || {
        writer
            .prepare(read)
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };

    let first = review();
    // Take the independent write lock after review. Keep it through the entire
    // request so failure does not depend on timing or a test busy handler.
    writer
        .execute_batch("BEGIN IMMEDIATE; INSERT INTO items VALUES ('other');")
        .unwrap();
    let failure = execute(&first, 1).unwrap_err();
    assert_eq!(
        failure.to_string(),
        "sqlite execute_mutation failed: The database is busy. \
         Wait for other operations to finish. [sqlite.locked]"
    );
    assert_eq!(
        app.supervisor_operation_state(&sid),
        Some(OperationState::Failed)
    );
    assert_eq!(confirmations.load(Ordering::Relaxed), 1);
    assert_eq!(app.load_draft().unwrap().as_deref(), Some(insert));
    assert_eq!(rows(), ["original", "other"]);
    assert_eq!(
        app.execute_query(&sid, read).unwrap().rows,
        vec![vec![DbValue::Text("original".into())]]
    );

    writer.execute_batch("COMMIT").unwrap();
    // Releasing the lock cannot replay the write. A fresh request ID alone
    // cannot reuse the consumed review, either.
    assert_eq!(
        app.execute_query(&sid, read).unwrap().rows,
        vec![
            vec![DbValue::Text("original".into())],
            vec![DbValue::Text("other".into())],
        ]
    );
    let stale = execute(&first, 2).unwrap_err();
    assert!(stale.to_string().contains("review this statement again"));
    assert_eq!(rows(), ["original", "other"]);
    assert_eq!(confirmations.load(Ordering::Relaxed), 1);
    let second = review();
    assert_ne!(first, second);
    assert_eq!(execute(&second, 3).unwrap().rows_affected, 1);
    assert_eq!(
        app.supervisor_operation_state(&sid),
        Some(OperationState::Completed)
    );
    assert_eq!(confirmations.load(Ordering::Relaxed), 2);
    assert_eq!(rows(), ["original", "other", "reviewed"]);

    let history = app.list_history(10).unwrap();
    let entries: Vec<_> = history
        .iter()
        .map(|r| (r.sql.as_str(), r.kind.as_str(), r.outcome.as_str()))
        .collect();
    assert_eq!(
        entries,
        [
            (insert, "data_write", "succeeded"),
            (read, "read", "succeeded"),
            (read, "read", "succeeded"),
            (insert, "data_write", "failed"),
        ]
    );
}

fn elevate_and_assert(app: &Db900App, info: &SessionInfo) -> SessionInfo {
    let elevated = app
        .request_change_session(&info.session_id)
        .expect("elevation succeeds");
    assert!(
        !elevated.read_only,
        "SessionInfo.read_only reflects the write-enabled mode"
    );
    assert_eq!(elevated.session_id, info.session_id);
    elevated
}

#[test]
fn demotion_makes_mutations_refused_again_and_reads_keep_working() {
    let db = TempDb::items("demote");
    let app = app_with_confirm(true);
    let info = app.connect_sqlite(&db.path).expect("connect");
    elevate(&app, &info.session_id);

    let demoted = app
        .leave_change_session(&info.session_id)
        .expect("demotion succeeds");
    assert!(demoted.read_only, "demoted snapshot is read-only");

    let sql = "INSERT INTO synthetic_items (id, label) VALUES (6, 'zeta')";
    let err = app
        .review_and_execute(&info.session_id, sql, sql, None)
        .expect_err("mutation refused after demotion");
    assert!(
        format!("{err}").contains("read-only"),
        "expected the read-only refusal, got: {err}"
    );
    // The demoted connection is a genuine read-only reopen: reads still work.
    assert_eq!(count_items(&app, &info.session_id), 5);
}

#[test]
fn fresh_connect_is_always_read_only_and_mutation_is_persisted_on_disk() {
    // Non-replay default + persistence: after an elevated INSERT, a BRAND NEW
    // app + connection on the same file is read-only AND sees the row.
    let db = TempDb::items("persist");
    let sid = {
        let app = app_with_confirm(true);
        let info = app.connect_sqlite(&db.path).expect("connect");
        elevate(&app, &info.session_id);
        let sql = "INSERT INTO synthetic_items (id, label) VALUES (99, 'persisted-marker')";
        let outcome = app
            .review_and_execute(&info.session_id, sql, sql, None)
            .expect("elevated INSERT executes");
        assert_eq!(outcome.rows_affected, 1);
        info.session_id
    };
    // The elevated app instance is dropped (session gone). A fresh app +
    // fresh connection on the same file:
    let app2 = app_with_confirm(true);
    let info2 = app2.connect_sqlite(&db.path).expect("reconnect read-only");
    assert!(
        info2.read_only,
        "a fresh connect is ALWAYS read-only (elevation never persists)"
    );
    assert_ne!(info2.session_id, sid, "a new session id is minted");
    let sql = "INSERT INTO synthetic_items (id, label) VALUES (100, 'must-refuse')";
    let err = app2
        .review_and_execute(&info2.session_id, sql, sql, None)
        .expect_err("fresh session refuses mutations");
    assert!(format!("{err}").contains("read-only"));
    // The earlier mutation is durable on disk (persisted-across-reopen proof).
    let rows = app2
        .execute_query(
            &info2.session_id,
            "SELECT label FROM synthetic_items WHERE id = 99",
        )
        .expect("read the persisted row");
    assert!(
        matches!(&rows.rows[0][0], DbValue::Text(t) if t == "persisted-marker"),
        "the elevated mutation persisted across the reopen: {:?}",
        rows.rows[0][0]
    );
}

// ---------------------------------------------------------------------------
// Elevation failure rollback: read-only FILE (chmod 0444)
// ---------------------------------------------------------------------------

#[cfg(unix)]
#[test]
fn elevation_failure_on_read_only_file_rolls_back_to_read_only() {
    use std::os::unix::fs::PermissionsExt;

    let db = TempDb::items("chmod");
    // Make the FILE read-only. chmod is a POSIX-permissions operation; some
    // filesystems ignore it — detect that and skip gracefully (documented
    // reason) rather than asserting a no-op proves anything.
    std::fs::set_permissions(&db.path, std::fs::Permissions::from_mode(0o444))
        .expect("chmod 0444 the synthetic db");
    struct Restore<'a>(&'a str);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            if let Err(e) = std::fs::set_permissions(self.0, std::fs::Permissions::from_mode(0o644))
            {
                eprintln!("note: could not restore 0644 on temp fixture: {e}");
            }
        }
    }
    let _restore = Restore(&db.path);

    let mode = std::fs::metadata(&db.path)
        .expect("metadata")
        .permissions()
        .mode();
    if mode & 0o222 != 0 {
        eprintln!(
            "SKIP: filesystem ignores chmod (mode still {mode:o}); the 0444 elevation-failure \
             fixture cannot be exercised here"
        );
        return;
    }

    let app = app_with_confirm(true);
    let info = app
        .connect_sqlite(&db.path)
        .expect("read-only connect works on 0444");
    assert!(info.read_only);

    let err = app
        .request_change_session(&info.session_id)
        .expect_err("elevation must fail on an unwritable file");
    let msg = format!("{err}");
    // Actionable + redacted: no path, no fixture name, no raw OS error text.
    assert!(
        msg.contains("elevation failed") && msg.contains("read-only"),
        "expected the redacted elevation-failure message, got: {msg}"
    );
    assert!(
        !msg.contains(&db.path) && !msg.contains("synthetic"),
        "elevation failure leaked detail: {msg}"
    );

    // The session is STILL read-only and fully functional on the rolled-back
    // connection: reads work, mutations stay refused.
    assert_eq!(count_items(&app, &info.session_id), 5);
    let sql = "INSERT INTO synthetic_items (id, label) VALUES (6, 'zeta')";
    let refused = app
        .review_and_execute(&info.session_id, sql, sql, None)
        .expect_err("mutation still refused after failed elevation");
    assert!(format!("{refused}").contains("read-only"));
    // Demotion is still coherent on the never-elevated session.
    let after = app
        .leave_change_session(&info.session_id)
        .expect("leave on a never-elevated session stays coherent");
    assert!(after.read_only);
}

#[test]
fn memory_session_elevation_is_refused() {
    // A read-write `:memory:` open would be a DIFFERENT database; elevation
    // must refuse rather than silently swap to an empty one.
    let app = app_with_confirm(true);
    let info = app.connect_sqlite(":memory:").expect("memory connect");
    let err = app
        .request_change_session(&info.session_id)
        .expect_err(":memory: elevation is refused");
    assert!(
        format!("{err}").contains("in-memory"),
        "expected the in-memory refusal, got: {err}"
    );
}

// ---------------------------------------------------------------------------
// Confirmation + typed word enforcement
// ---------------------------------------------------------------------------

#[test]
fn confirmation_mismatch_of_one_byte_is_refused() {
    let db = TempDb::items("confirm");
    let app = app_with_confirm(true);
    let info = app.connect_sqlite(&db.path).expect("connect");
    elevate(&app, &info.session_id);

    let sql = "INSERT INTO synthetic_items (id, label) VALUES (6, 'zeta')";
    // One trailing byte (a space) is enough to break byte equality.
    let near_miss = format!("{sql} ");
    let err = app
        .review_and_execute(&info.session_id, sql, &near_miss, None)
        .expect_err("one-byte mismatch refuses the mutation");
    let msg = format!("{err}");
    assert!(
        msg.contains("byte-for-byte") || msg.contains("confirmation"),
        "expected the confirmation-mismatch refusal, got: {msg}"
    );
    // Case difference in ONE character is also a byte mismatch.
    let sql_upper = format!("{}X", &sql[..sql.len() - 1]);
    assert_ne!(sql, sql_upper);
    let err = app
        .review_and_execute(&info.session_id, sql, &sql_upper, None)
        .expect_err("single-character difference refuses the mutation");
    assert!(format!("{err}").contains("confirmation"));
    assert_eq!(count_items(&app, &info.session_id), 5, "nothing executed");
}

#[test]
fn destructive_matrix_missing_wrong_correct_typed_word() {
    let db = TempDb::items("typed");
    let app = app_with_confirm(true);
    let info = app.connect_sqlite(&db.path).expect("connect");
    elevate(&app, &info.session_id);

    // Unqualified DELETE = destructive.
    let sql = "DELETE FROM synthetic_victim";
    // (a) No typed word at all -> refused.
    let err = app
        .review_and_execute(&info.session_id, sql, sql, None)
        .expect_err("destructive without typed word refused");
    let msg = format!("{err}");
    assert!(
        msg.contains("destructive") && msg.contains("DELETE"),
        "expected a destructive refusal naming the required verb, got: {msg}"
    );
    // (b) Wrong typed word -> refused.
    let err = app
        .review_and_execute(&info.session_id, sql, sql, Some("drop"))
        .expect_err("wrong typed word refused");
    assert!(format!("{err}").contains("destructive"));
    // (c) Correct word, padded + mixed case (trimmed, case-insensitive) -> runs.
    let outcome = app
        .review_and_execute(&info.session_id, sql, sql, Some("  dElEtE  "))
        .expect("correct typed word executes the destructive statement");
    assert_eq!(outcome.rows_affected, 2, "both victim rows deleted");
    let rows = app
        .execute_query(&info.session_id, "SELECT COUNT(*) FROM synthetic_victim")
        .expect("verify deletion");
    assert!(
        matches!(&rows.rows[0][0], DbValue::Integer { digits, .. } if digits == "0"),
        "victim table is empty: {:?}",
        rows.rows[0][0]
    );
}

#[test]
fn qualified_delete_executes_without_typed_word() {
    // A top-level WHERE qualifies the DELETE: no typed word required.
    let db = TempDb::items("qualified");
    let app = app_with_confirm(true);
    let info = app.connect_sqlite(&db.path).expect("connect");
    elevate(&app, &info.session_id);

    let sql = "DELETE FROM synthetic_items WHERE id = 1";
    let outcome = app
        .review_and_execute(&info.session_id, sql, sql, None)
        .expect("qualified DELETE needs no typed word");
    assert_eq!(outcome.rows_affected, 1);
    assert_eq!(count_items(&app, &info.session_id), 4);
}

#[test]
fn update_with_where_inside_subquery_is_qualified_by_its_top_level_where() {
    // The contract's "UPDATE with WHERE inside subquery still
    // non-destructive" row: a TOP-LEVEL WHERE (with a subquery carrying its
    // own WHERE inside the parentheses) qualifies the statement, so no typed
    // word is required. The paren-depth-0 scan is not confused by the inner
    // WHERE.
    let db = TempDb::items("subquery");
    let app = app_with_confirm(true);
    let info = app.connect_sqlite(&db.path).expect("connect");
    elevate(&app, &info.session_id);

    let review = app
        .review_statement(
            &info.session_id,
            "UPDATE synthetic_items SET label = 'x' WHERE id IN (SELECT id FROM synthetic_items WHERE id <= 2)",
        )
        .expect("review");
    assert!(!review.destructive, "top-level WHERE qualifies the UPDATE");

    let sql = "UPDATE synthetic_items SET label = 'renamed' WHERE id IN (SELECT id FROM synthetic_items WHERE id <= 2)";
    let outcome = app
        .review_and_execute(&info.session_id, sql, sql, None)
        .expect("qualified-by-top-level-WHERE UPDATE executes without typed word");
    assert_eq!(outcome.rows_affected, 2);
}

#[test]
fn update_with_only_a_subquery_where_is_destructive() {
    // The discriminating counterpart: NO top-level WHERE — the WHERE lives
    // only inside the subquery — so the statement IS destructive and needs
    // the typed word.
    let db = TempDb::items("subonly");
    let app = app_with_confirm(true);
    let info = app.connect_sqlite(&db.path).expect("connect");
    elevate(&app, &info.session_id);

    let sql =
        "UPDATE synthetic_items SET label = (SELECT 'bulk' FROM synthetic_items WHERE id = 1)";
    let err = app
        .review_and_execute(&info.session_id, sql, sql, None)
        .expect_err("no top-level WHERE -> destructive -> typed word required");
    assert!(format!("{err}").contains("destructive"));
    let outcome = app
        .review_and_execute(&info.session_id, sql, sql, Some("update"))
        .expect("typed word executes it");
    assert_eq!(outcome.rows_affected, 5, "every row rewritten");
}

#[test]
fn drop_table_with_typed_word_succeeds_and_leaves_discover() {
    let db = TempDb::items("drop");
    let app = app_with_confirm(true);
    let info = app.connect_sqlite(&db.path).expect("connect");
    elevate(&app, &info.session_id);

    // Without the typed word the destructive DDL is refused...
    let sql = "DROP TABLE synthetic_victim";
    let err = app
        .review_and_execute(&info.session_id, sql, sql, None)
        .expect_err("destructive DDL requires the typed word");
    assert!(format!("{err}").contains("DROP"));
    // ...with it, it executes and the table leaves discovery. DDL reports a
    // deterministic 0 changed rows (sqlite3_changes() is only defined after
    // INSERT/UPDATE/DELETE).
    let outcome = app
        .review_and_execute(&info.session_id, sql, sql, Some("drop"))
        .expect("typed DROP TABLE executes");
    assert_eq!(outcome.rows_affected, 0, "DDL reports 0 changed rows");
    let objects = app
        .discover(&info.session_id)
        .expect("discover after drop")
        .objects;
    assert!(
        !objects.iter().any(|o| o.name == "synthetic_victim"),
        "dropped table must be gone from discover: {:?}",
        objects.iter().map(|o| o.name.as_str()).collect::<Vec<_>>()
    );
    assert!(
        objects.iter().any(|o| o.name == "synthetic_items"),
        "unrelated tables survive"
    );
    let err = app
        .execute_query(&info.session_id, "SELECT COUNT(*) FROM synthetic_victim")
        .expect_err("queries on the dropped table fail");
    assert!(format!("{err}").contains("sqlite"));
}

// ---------------------------------------------------------------------------
// Refused in EVERY mode (even elevated)
// ---------------------------------------------------------------------------

#[test]
fn admin_multi_unknown_and_read_refused_even_elevated() {
    let db = TempDb::items("refuse");
    let app = app_with_confirm(true);
    let info = app.connect_sqlite(&db.path).expect("connect");
    elevate(&app, &info.session_id);

    // Admin verbs (incl. transactions — autocommit only) — distinct message.
    for sql in [
        "PRAGMA user_version = 7",
        "ATTACH DATABASE ':memory:' AS aux",
        "BEGIN",
        "COMMIT",
    ] {
        let err = app
            .review_and_execute(&info.session_id, sql, sql, None)
            .expect_err("admin statement must be refused");
        let msg = format!("{err}");
        assert!(
            msg.contains("admin"),
            "expected the admin refusal for {sql:?}, got: {msg}"
        );
    }
    // Multi-statement — distinct message.
    let sql = "INSERT INTO synthetic_items (id, label) VALUES (6, 'a'); SELECT 1";
    let err = app
        .review_and_execute(&info.session_id, sql, sql, None)
        .expect_err("multi-statement refused even elevated");
    assert!(
        format!("{err}").contains("one native statement")
            || format!("{err}").contains("one statement"),
        "expected the multi-statement refusal, got: {err}"
    );
    // Unknown — distinct fail-closed message.
    let sql = "TOTALLY UNKNOWN KEYWORD";
    let err = app
        .review_and_execute(&info.session_id, sql, sql, None)
        .expect_err("unknown refused even elevated");
    assert!(
        format!("{err}").contains("classified"),
        "expected the unclassifiable refusal, got: {err}"
    );
    // ReadOnly class — the honest "use the query path" message.
    let sql = "SELECT COUNT(*) FROM synthetic_items";
    let err = app
        .review_and_execute(&info.session_id, sql, sql, None)
        .expect_err("read query refused on the mutation path");
    assert!(
        format!("{err}").contains("read query"),
        "expected the honest use-the-query-path message, got: {err}"
    );
    // Nothing above executed: the table is untouched and reads still work.
    assert_eq!(count_items(&app, &info.session_id), 5);
}

// ---------------------------------------------------------------------------
// review_statement shape
// ---------------------------------------------------------------------------

#[test]
fn review_statement_output_shape() {
    let db = TempDb::items("review");
    let app = app_with_confirm(true);
    let info = app.connect_sqlite(&db.path).expect("connect");

    let r = app
        .review_statement(&info.session_id, "SELECT 1")
        .expect("review read");
    assert_eq!(r.class, "read_only");
    assert_eq!(r.primary_verb.as_deref(), Some("SELECT"));
    assert!(!r.multi_statement && !r.destructive);

    let r = app
        .review_statement(
            &info.session_id,
            "iNsErT INTO synthetic_items VALUES (6, 'x')",
        )
        .expect("review insert");
    assert_eq!(r.class, "data_write");
    assert_eq!(r.primary_verb.as_deref(), Some("INSERT"));
    assert!(!r.destructive, "INSERT is never destructive");

    let r = app
        .review_statement(&info.session_id, "DELETE FROM synthetic_items")
        .expect("review unqualified delete");
    assert_eq!(r.class, "data_write");
    assert_eq!(r.primary_verb.as_deref(), Some("DELETE"));
    assert!(r.destructive, "unqualified DELETE is destructive");

    let r = app
        .review_statement(&info.session_id, "DELETE FROM synthetic_items WHERE id = 1")
        .expect("review qualified delete");
    assert!(!r.destructive, "top-level WHERE qualifies");

    let r = app
        .review_statement(
            &info.session_id,
            "REPLACE INTO synthetic_items VALUES (1, 'x')",
        )
        .expect("review replace");
    assert!(r.destructive, "REPLACE is always destructive");

    let r = app
        .review_statement(&info.session_id, "DROP TABLE synthetic_items")
        .expect("review drop");
    assert_eq!(r.class, "schema_change");
    assert_eq!(r.primary_verb.as_deref(), Some("DROP"));
    assert!(r.destructive, "schema changes are always destructive");

    let r = app
        .review_statement(&info.session_id, "PRAGMA user_version")
        .expect("review pragma");
    assert_eq!(r.class, "admin");
    assert_eq!(r.primary_verb.as_deref(), Some("PRAGMA"));
    assert!(!r.destructive);

    // Unknown -> primary_verb None (the 023a INFO whitelist fix).
    let r = app
        .review_statement(&info.session_id, "FOO BAR")
        .expect("review unknown");
    assert_eq!(r.class, "unknown");
    assert_eq!(r.primary_verb, None);
    assert!(!r.destructive);

    // Multi-statement -> unknown + multi flag. The destructive flag reports
    // the FIRST statement's analysis (here a SELECT: not destructive) — the
    // input is refused by every execution path regardless.
    let r = app
        .review_statement(&info.session_id, "SELECT 1; DROP TABLE t")
        .expect("review multi");
    assert_eq!(r.class, "unknown");
    assert_eq!(r.primary_verb, None);
    assert!(r.multi_statement);
    assert!(!r.destructive);
}

// ---------------------------------------------------------------------------
// Session identity edges
// ---------------------------------------------------------------------------

#[test]
fn unknown_session_is_refused_on_every_surface() {
    let app = app_with_confirm(true);
    let bogus = "SessionId(00000000000000000000000000000000)";
    for err in [
        app.review_statement(bogus, "SELECT 1").unwrap_err(),
        app.request_change_session(bogus).unwrap_err(),
        app.leave_change_session(bogus).unwrap_err(),
        app.execute_mutation(bogus, "SELECT 1", "SELECT 1", None, "")
            .unwrap_err(),
    ] {
        assert_eq!(err.to_string(), "unknown session");
    }
}

// ---------------------------------------------------------------------------
// Cancellation after the elevation connection swap
// ---------------------------------------------------------------------------

#[test]
fn cancel_still_works_after_the_elevation_swap() {
    // The interrupt handle must be re-derived from the SWAPPED-IN read-write
    // connection: a long query started after elevation must remain
    // cancellable (proves the swap updated the cancel path, not just the
    // execution path).
    let db = TempDb::items_with_slow("cancel");
    let app = app_with_confirm(true);
    let info = app.connect_sqlite(&db.path).expect("connect");
    elevate(&app, &info.session_id);
    let sid = info.session_id.clone();

    let long_sql = "SELECT count(*) FROM synthetic_slow a, synthetic_slow b, synthetic_slow c";
    let outcome = thread::scope(|s| -> Result<app::QueryResult, app::AppError> {
        let worker = s.spawn(|| app.execute_query(&sid, long_sql));
        thread::sleep(Duration::from_millis(250));
        app.cancel_operation(&sid)
            .expect("cancel on the elevated session");
        worker.join().expect("worker thread panicked")
    });
    let err = outcome.expect_err("the long query must be aborted post-swap");
    assert!(
        format!("{err}").contains("sqlite.interrupt"),
        "expected the interrupt label after the swap, got: {err}"
    );
}

// ---------------------------------------------------------------------------
// SPRINT-024 H4: the NATIVE user factor
// ---------------------------------------------------------------------------

#[test]
fn declined_elevation_refuses_with_zero_state_changes() {
    // With the confirm hook answering NO, elevation is refused BEFORE any
    // state changes: the supervisor stays read-only, no read-write open is
    // attempted, and the session remains fully usable read-only.
    let db = TempDb::items("decline-elev");
    let (hook, app) = DeclinedHook::app_with(|_| false);
    let info = app.connect_sqlite(&db.path).expect("connect");

    let err = app
        .request_change_session(&info.session_id)
        .expect_err("a declined native confirmation must refuse elevation");
    let msg = format!("{err}");
    assert!(
        msg.contains("declined") && msg.contains("read-only"),
        "expected the declined-confirmation refusal, got: {msg}"
    );
    assert_eq!(
        hook.shown(),
        vec![elevation_confirm(&db.path)],
        "exactly one elevation confirmation was asked"
    );

    // Zero side effects: still read-only (mutations refused with the
    // elevation message), reads still work, and a subsequent APPROVED
    // elevation on a fresh hooked app still succeeds (the refusal poisoned
    // nothing).
    let sql = "INSERT INTO synthetic_items (id, label) VALUES (6, 'zeta')";
    let err = app
        .review_and_execute(&info.session_id, sql, sql, None)
        .expect_err("still read-only after the declined elevation");
    assert!(format!("{err}").contains("read-only"));
    assert_eq!(count_items(&app, &info.session_id), 5);
    // The declined mutation never even reached a dialog: the supervisor's
    // WriteDisabled gate fires before the human is asked (no dialog spam).
    assert_eq!(hook.shown().len(), 1);

    let app2 = app_with_confirm(true);
    let info2 = app2.connect_sqlite(&db.path).expect("reconnect");
    elevate(&app2, &info2.session_id);
}

#[test]
fn declined_mutation_refuses_with_zero_side_effects() {
    // With the confirm hook answering NO, an otherwise fully-approved
    // mutation (elevated session, byte-equal echo, correct typed word for a
    // destructive statement) is refused and NOTHING executes.
    let db = TempDb::items("decline-mut");
    let (hook, app) = DeclinedHook::app();
    let info = app.connect_sqlite(&db.path).expect("connect");
    elevate(&app, &info.session_id);

    let sql = "DELETE FROM synthetic_victim";
    let err = app
        .review_and_execute(&info.session_id, sql, sql, Some("delete"))
        .expect_err("a declined native confirmation must refuse the mutation");
    let msg = format!("{err}");
    assert!(
        msg.contains("declined") && msg.contains("nothing was executed"),
        "expected the declined-mutation refusal, got: {msg}"
    );
    // The dialog carried the EXACT statement text plus classifier evidence —
    // the single place statement text is displayed.
    assert_eq!(
        hook.shown(),
        vec![
            elevation_confirm(&db.path),
            Confirmation::Mutation {
                database_path: db.path.clone(),
                sql: sql.to_string(),
                verb: "DELETE".to_string(),
                destructive: true,
            },
        ],
        "the mutation dialog must show the exact statement with its evidence"
    );
    // Zero side effects: both victim rows survive and reads still work.
    let rows = app
        .execute_query(&info.session_id, "SELECT COUNT(*) FROM synthetic_victim")
        .expect("reads still work after a declined mutation");
    assert!(
        matches!(&rows.rows[0][0], DbValue::Integer { digits, .. } if digits == "2"),
        "declined mutation must not execute: {:?}",
        rows.rows[0][0]
    );
    // A later APPROVED mutation executes normally (the refusal poisoned
    // nothing): swap the app for an approving one on a fresh session.
    let app2 = app_with_confirm(true);
    let info2 = app2.connect_sqlite(&db.path).expect("reconnect");
    elevate(&app2, &info2.session_id);
    let outcome = app2
        .review_and_execute(&info2.session_id, sql, sql, Some("delete"))
        .expect("approved destructive mutation executes");
    assert_eq!(outcome.rows_affected, 2);
}

#[test]
fn destructive_dialog_is_shown_even_when_the_typed_word_is_correct() {
    // The dialog is the unspoofable human gate ON TOP of the renderer-supplied
    // typed word: a correct word does NOT skip the native confirmation, and
    // declining still refuses.
    let db = TempDb::items("dialog-typed");
    let (hook, app) = DeclinedHook::app();
    let info = app.connect_sqlite(&db.path).expect("connect");
    elevate(&app, &info.session_id);

    let sql = "DROP TABLE synthetic_victim";
    let err = app
        .review_and_execute(&info.session_id, sql, sql, Some("drop"))
        .expect_err("declined dialog refuses even with the correct typed word");
    assert!(format!("{err}").contains("declined"));
    assert_eq!(
        hook.shown(),
        vec![
            elevation_confirm(&db.path),
            Confirmation::Mutation {
                database_path: db.path.clone(),
                sql: sql.to_string(),
                verb: "DROP".to_string(),
                destructive: true,
            },
        ],
        "the destructive dialog must be shown despite the correct typed word"
    );
    // The table survived.
    let objects = app.discover(&info.session_id).expect("discover").objects;
    assert!(objects.iter().any(|o| o.name == "synthetic_victim"));
}

// ---------------------------------------------------------------------------
// SPRINT-024 H3: native session close
// ---------------------------------------------------------------------------

#[test]
fn close_session_is_total_and_post_close_lookups_fail() {
    let db = TempDb::items("close");
    let app = app_with_confirm(true);
    let info = app.connect_sqlite(&db.path).expect("connect");

    app.close_session(&info.session_id)
        .expect("close succeeds on a connected session");

    // Supervisor state is terminal: Disconnected.
    assert_eq!(
        app.supervisor_session_state(&info.session_id),
        Some(db900db_core::SessionState::Disconnected)
    );

    // Post-close, every surface refuses with the unknown-session error.
    for msg in [
        app.execute_query(&info.session_id, "SELECT 1")
            .err()
            .map(|e| e.to_string()),
        app.discover(&info.session_id).err().map(|e| e.to_string()),
        app.cancel_operation(&info.session_id)
            .err()
            .map(|e| e.to_string()),
        app.review_statement(&info.session_id, "SELECT 1")
            .err()
            .map(|e| e.to_string()),
        app.request_change_session(&info.session_id)
            .err()
            .map(|e| e.to_string()),
        app.execute_mutation(&info.session_id, "SELECT 1", "SELECT 1", None, "")
            .err()
            .map(|e| e.to_string()),
        app.close_session(&info.session_id)
            .err()
            .map(|e| e.to_string()),
    ]
    .iter()
    .flatten()
    {
        assert!(
            msg.contains("unknown session"),
            "expected the unknown-session refusal after close, got: {msg}"
        );
    }

    // Reconnect is a FRESH read-only session on the same file (non-replay).
    let info2 = app.connect_sqlite(&db.path).expect("reconnect");
    assert!(info2.read_only);
    assert_ne!(info2.session_id, info.session_id);
    assert_eq!(count_items(&app, &info2.session_id), 5);
}

#[test]
fn elevated_close_leaves_no_live_rw_connection() {
    // The H3 core negative fixture: an ELEVATED session is closed; the
    // read-write connection must be gone with it. A mutation attempt on the
    // closed id fails with unknown-session (no resurrected RW conn), and a
    // fresh session on the same file is read-only with the file unchanged.
    let db = TempDb::items("close-rw");
    let app = app_with_confirm(true);
    let info = app.connect_sqlite(&db.path).expect("connect");
    elevate(&app, &info.session_id);

    let sql = "INSERT INTO synthetic_items (id, label) VALUES (6, 'zeta')";
    let outcome = app
        .review_and_execute(&info.session_id, sql, sql, None)
        .expect("elevated mutation before close");
    assert_eq!(outcome.rows_affected, 1);

    app.close_session(&info.session_id)
        .expect("close succeeds on the elevated session");
    assert_eq!(
        app.supervisor_session_state(&info.session_id),
        Some(db900db_core::SessionState::Disconnected),
        "the elevated session lands in the terminal Disconnected state"
    );

    // Attempting a mutation on the closed id: unknown session (the RW conn is
    // gone — not merely demoted).
    let err = app
        .review_and_execute(&info.session_id, sql, sql, None)
        .expect_err("closed sessions cannot mutate");
    assert!(format!("{err}").contains("unknown session"));

    // The file retains exactly the one pre-close mutation (no replay, no
    // phantom conn): a fresh session sees 6 rows and is read-only.
    let info2 = app.connect_sqlite(&db.path).expect("reconnect");
    assert!(info2.read_only);
    assert_eq!(count_items(&app, &info2.session_id), 6);
}

// ---------------------------------------------------------------------------
// SPRINT-024 M3: supervisor transitions on the LIVE path
// ---------------------------------------------------------------------------

#[test]
fn live_operations_drive_supervisor_running_then_terminal() {
    let db = TempDb::items_with_slow("supervised");
    let app = app_with_confirm(true);
    let info = app.connect_sqlite(&db.path).expect("connect");
    let sid = info.session_id.clone();

    // A completed read lands Completed.
    app.execute_query(&sid, "SELECT 1").expect("query");
    assert_eq!(
        app.supervisor_operation_state(&sid),
        Some(db900db_core::OperationState::Completed)
    );

    // A failed read lands Failed.
    app.execute_query(&sid, "SELECT * FROM missing_table_synthetic")
        .expect_err("bad query fails");
    assert_eq!(
        app.supervisor_operation_state(&sid),
        Some(db900db_core::OperationState::Failed)
    );

    // WriteDisabled is enforced BY THE SUPERVISOR on the live path: the
    // safe-mode mutation is refused at start_operation (the message is the
    // actionable elevation refusal) and NO operation is started — the last
    // operation state is still the previous Failed.
    let sql = "INSERT INTO synthetic_items (id, label) VALUES (6, 'zeta')";
    let err = app
        .review_and_execute(&sid, sql, sql, None)
        .expect_err("safe-mode refusal comes from the supervisor");
    assert!(
        format!("{err}").contains("read-only") && format!("{err}").contains("change session"),
        "expected the actionable WriteDisabled mapping, got: {err}"
    );
    assert_eq!(
        app.supervisor_operation_state(&sid),
        Some(db900db_core::OperationState::Failed),
        "the refused mutation must not start an operation"
    );

    // While a long query is mid-flight the live operation is Running, and a
    // canceled one resolves Canceled.
    let long_sql = "SELECT count(*) FROM synthetic_slow a, synthetic_slow b, synthetic_slow c";
    let outcome = thread::scope(|s| -> Result<app::QueryResult, app::AppError> {
        let worker = s.spawn(|| app.execute_query(&sid, long_sql));
        thread::sleep(Duration::from_millis(250));
        assert_eq!(
            app.supervisor_operation_state(&sid),
            Some(db900db_core::OperationState::Running),
            "the in-flight query must be Running in the supervisor"
        );
        app.cancel_operation(&sid).expect("cancel");
        worker.join().expect("worker thread panicked")
    });
    let err = outcome.expect_err("long query aborted");
    assert!(format!("{err}").contains("sqlite.interrupt"));
    assert_eq!(
        app.supervisor_operation_state(&sid),
        Some(db900db_core::OperationState::Canceled),
        "an interrupt-confirmed cancel resolves the honest Canceled terminal"
    );

    // The session still works after all of the above.
    assert_eq!(count_items(&app, &sid), 5);
}

// ---------------------------------------------------------------------------
// SPRINT-024 M4: destructive upserts need the typed word on the live path
// ---------------------------------------------------------------------------

#[test]
fn destructive_upserts_require_the_typed_word_and_the_dialog() {
    let db = TempDb::items("upsert");
    let app = app_with_confirm(true);
    let info = app.connect_sqlite(&db.path).expect("connect");
    elevate(&app, &info.session_id);

    // INSERT OR REPLACE is destructive (M4): no typed word -> refused even
    // with an approved dialog available.
    let replace = "INSERT OR REPLACE INTO synthetic_items (id, label) VALUES (1, 'replaced')";
    let err = app
        .review_and_execute(&info.session_id, replace, replace, None)
        .expect_err("INSERT OR REPLACE requires the typed verb");
    assert!(format!("{err}").contains("destructive"));
    assert_eq!(count_items(&app, &info.session_id), 5, "nothing executed");

    // With the typed verb it executes through the native dialog.
    let outcome = app
        .review_and_execute(&info.session_id, replace, replace, Some("insert"))
        .expect("typed INSERT OR REPLACE executes");
    assert_eq!(outcome.rows_affected, 1);
    let rows = app
        .execute_query(
            &info.session_id,
            "SELECT label FROM synthetic_items WHERE id = 1",
        )
        .expect("verify the replaced row");
    assert!(matches!(&rows.rows[0][0], DbValue::Text(t) if t == "replaced"));

    // ON CONFLICT DO UPDATE is destructive too.
    let upsert = "INSERT INTO synthetic_items (id, label) VALUES (2, 'upserted') \
                  ON CONFLICT (id) DO UPDATE SET label = 'upserted'";
    let err = app
        .review_and_execute(&info.session_id, upsert, upsert, None)
        .expect_err("upsert DO UPDATE requires the typed verb");
    assert!(format!("{err}").contains("destructive"));
    let outcome = app
        .review_and_execute(&info.session_id, upsert, upsert, Some("insert"))
        .expect("typed upsert executes");
    assert_eq!(outcome.rows_affected, 1);

    // DO NOTHING stays non-destructive: no typed word needed.
    let nothing = "INSERT INTO synthetic_items (id, label) VALUES (2, 'ignored') \
                   ON CONFLICT DO NOTHING";
    let outcome = app
        .review_and_execute(&info.session_id, nothing, nothing, None)
        .expect("DO NOTHING is not destructive");
    assert_eq!(outcome.rows_affected, 0);
}
