//! SPRINT-026 (M1 packet 9 part 2) integration proof: local metadata store
//! wiring — `Db900App::with_meta_dir`, honest degradation without a store,
//! native executed-statement history recording, and the persistence surface.
//!
//! Exercises the REAL application core (`app::Db900App`, pulled in via
//! `#[path]` like the sibling suites) against SYNTHETIC per-test temp
//! directories (unique names; removed on drop). Every mutation runs through
//! the TEST-ONLY injected hooks (`with_hooks` / `with_hooks_and_meta_dir`);
//! the shipped binary wires the native rfd dialogs and `app_data_dir`.
//!
//! Negative matrix proven here (sprint item 4, app column):
//! - `with_meta_dir(temp)`: preferences/drafts/history work end to end and
//!   PERSIST on disk across app instances;
//! - store-open failure (blocked directory) degrades honestly: sessions and
//!   queries unaffected, persistence methods return the distinct
//!   "local state unavailable" refusal;
//! - history truth: `execute_query` success records kind `read` +
//!   `succeeded`; `execute_mutation` success records `data_write` /
//!   `schema_change` + `succeeded`; an ENGINE terminal failure (executed
//!   attempt, e.g. a UNIQUE violation) records `failed`; `:memory:` reads
//!   are no exception;
//! - refusals (safe mode, declined native dialog, missing typed word,
//!   read-on-mutation-path, review, pre-classification rejects) record
//!   ZERO rows;
//! - a FAILING store append (read-only meta directory after open) never
//!   fails the user's operation — the query succeeds, history just stays
//!   unrecorded, and recording resumes when the store is writable again.
//!
//! No real credentials, no network, no tokio, no `#[tauri::command]`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use db900db_connectors::DbValue;
use db900db_core::OperationState;
use rusqlite::{Connection, OpenFlags};

#[allow(dead_code)]
#[path = "../src/app.rs"]
mod app;

#[path = "support/review.rs"]
mod review;

use app::{Confirmation, Db900App, ExportFormat, ExportOutcome, HistoryRecord};

static SEQ: AtomicU64 = AtomicU64::new(0);

/// RAII guard removing a synthetic temp directory tree on drop.
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "db900db_app_persist_{label}_{}_{}",
            std::process::id(),
            n
        ));
        fs::create_dir_all(&path).expect("create synthetic temp directory");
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

/// An app whose native hooks never block: the save dialog cancels, the
/// confirmation approves — with a metadata store from `dir`.
fn app_with_meta(dir: &Path) -> Db900App {
    Db900App::with_hooks_and_meta_dir(Arc::new(|_| None), Arc::new(|_| true), dir)
}

/// An app with the same hooks and NO metadata store (the pre-026 shape).
fn app_without_meta() -> Db900App {
    Db900App::with_hooks(Arc::new(|_| None), Arc::new(|_| true))
}

/// A synthetic SQLite database with an items table (5 rows, UNIQUE id).
fn synthetic_db(label: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "db900db_app_persist_{label}_{}_{}.sqlite",
        std::process::id(),
        n
    ));
    {
        let conn = Connection::open(&path).expect("open synthetic fixture");
        conn.execute_batch(
            "CREATE TABLE synthetic_items (id INTEGER PRIMARY KEY, label TEXT NOT NULL);\
             INSERT INTO synthetic_items (id, label) VALUES\
             (1, 'alpha'), (2, 'beta'), (3, 'gamma'), (4, 'delta'), (5, 'epsilon');",
        )
        .expect("populate synthetic fixture");
    }
    path
}

fn remove_db(path: &Path) {
    let _ = fs::remove_file(path);
    let s = path.to_string_lossy().into_owned();
    let _ = fs::remove_file(format!("{s}-wal"));
    let _ = fs::remove_file(format!("{s}-shm"));
    let _ = fs::remove_file(format!("{s}-journal"));
}

/// History sqls via the app surface (newest first, capped by the store).
fn history_sqls(app: &Db900App) -> Vec<String> {
    app.list_history(100)
        .expect("list history")
        .into_iter()
        .map(|r| r.sql)
        .collect()
}

fn assert_preview_history(app: &Db900App, expected: &[(&str, &str)]) {
    let rows = app.list_history(100).unwrap();
    assert!(rows.iter().all(|row| row.kind == "read"));
    let actual: Vec<_> = rows
        .iter()
        .map(|row| (row.sql.as_str(), row.outcome.as_str()))
        .collect();
    assert_eq!(actual, expected);
}

const PAGED_SQL: &str = "WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL
    SELECT n+1 FROM seq WHERE n<102) SELECT n FROM seq";

#[test]
fn history_records_a_failed_later_preview_batch_once() {
    let dir = TempDir::new("preview_late_error");
    let file = dir.path().join("preview.sqlite");
    Connection::open(&file)
        .unwrap()
        .execute_batch(
            "CREATE TABLE items(id INTEGER PRIMARY KEY, label TEXT);
             WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<102)
             INSERT INTO items SELECT n, CASE WHEN n=102 THEN printf('%065537d', n)
                                              ELSE 'ok' END FROM seq;",
        )
        .unwrap();
    let workspace = dir.path().join("workspace");
    let target = dir.path().join("result.ndjson");
    let app = Db900App::with_hooks_and_meta_dir(
        Arc::new(move |_| Some(target.clone())),
        Arc::new(|_| false),
        &workspace,
    );
    let sid = app
        .connect_sqlite(file.to_str().unwrap())
        .unwrap()
        .session_id;
    let export = app
        .export_query(&sid, "SELECT id FROM items", ExportFormat::Ndjson)
        .unwrap();
    assert!(matches!(export, ExportOutcome::Completed { .. }));
    assert_preview_history(&app, &[]);

    let sql = "SELECT label FROM items ORDER BY id";
    let first = app.start_query(&sid, sql).unwrap();
    assert_eq!(first.rows.len(), 100);
    assert_preview_history(&app, &[]);
    let token = first.next_token.unwrap();
    let error = app.next_batch(&sid, &token).unwrap_err();
    assert!(error.to_string().contains("[limit.cell_string]"));
    assert!(!error.to_string().contains(sql));
    assert_preview_history(&app, &[(sql, "failed")]);
    assert!(app.next_batch(&sid, &token).is_err());
    app.close_session(&sid).unwrap();
    drop(app);

    let reopened = app_with_meta(&workspace);
    assert_preview_history(&reopened, &[(sql, "failed")]);
}

#[test]
fn history_records_first_preview_failures_and_terminal_truncation() {
    let dir = TempDir::new("preview_terminal");
    let app = app_with_meta(dir.path());
    let sid = app.connect_sqlite(":memory:").unwrap().session_id;
    for sql in ["DROP TABLE items", "SELECT 1; SELECT 2"] {
        assert!(app.start_query(&sid, sql).is_err());
    }
    assert_preview_history(&app, &[]);

    let invalid = "SELECT n FROM missing_table";
    assert!(app.start_query(&sid, invalid).is_err());
    assert_preview_history(&app, &[(invalid, "failed")]);

    let limited = PAGED_SQL.replace("n<102", "n<1001");
    let mut batch = app.start_query(&sid, &limited).unwrap();
    for _ in 1..10 {
        assert_eq!(batch.rows.len(), 100);
        assert_preview_history(&app, &[(invalid, "failed")]);
        batch = app
            .next_batch(&sid, batch.next_token.as_deref().unwrap())
            .unwrap();
    }
    assert_eq!(batch.rows.len(), 100);
    assert!(batch.truncated);
    assert!(batch.next_token.is_none());
    assert_preview_history(&app, &[(&limited, "succeeded"), (invalid, "failed")]);
}

#[test]
fn history_uses_one_terminal_outcome_across_stale_tokens_and_cancel() {
    let dir = TempDir::new("preview_tokens");
    let app = app_with_meta(dir.path());
    let first = app.connect_sqlite(":memory:").unwrap().session_id;
    let second = app.connect_sqlite(":memory:").unwrap().session_id;
    let stale = app
        .start_query(&first, PAGED_SQL)
        .unwrap()
        .next_token
        .unwrap();
    let other = app
        .start_preview(&second, PAGED_SQL, Some(11))
        .unwrap()
        .next_token
        .unwrap();
    let current = app
        .start_query(&first, PAGED_SQL)
        .unwrap()
        .next_token
        .unwrap();
    assert!(app.next_batch(&first, &stale).is_err());
    assert!(app.next_batch(&first, &other).is_err());
    assert_preview_history(&app, &[]);

    let terminal = app.next_batch(&first, &current).unwrap();
    assert_eq!(terminal.rows.len(), 2);
    assert!(!terminal.truncated);
    assert!(terminal.next_token.is_none());
    assert!(app.next_batch(&first, &current).is_err());
    assert_preview_history(&app, &[(PAGED_SQL, "succeeded")]);

    app.cancel_matching(&second, Some(11)).unwrap();
    app.cancel_matching(&second, Some(11)).unwrap();
    for _ in 0..2 {
        let error = app.next_batch(&second, &other).unwrap_err();
        assert_eq!(error.to_string(), "query preview cancelled");
    }
    let unrelated = app.next_batch(&second, &current).unwrap_err();
    assert_eq!(
        unrelated.to_string(),
        "no remaining batch: start a query first"
    );
    let abandoned = app
        .start_preview(&second, PAGED_SQL, Some(12))
        .unwrap()
        .next_token
        .unwrap();
    app.cancel_matching(&second, Some(11)).unwrap();
    let error = app.next_batch(&second, &other).unwrap_err();
    assert_eq!(error.to_string(), "query preview cancelled");
    app.close_session(&second).unwrap();
    assert!(app.next_batch(&second, &abandoned).is_err());
    assert_preview_history(&app, &[(PAGED_SQL, "cancelled"), (PAGED_SQL, "succeeded")]);
}

#[test]
fn tagged_review_can_be_cancelled_before_start_is_polled() {
    let dir = TempDir::new("preview_admission_cancel");
    let app = app_with_meta(dir.path());
    let session = app.connect_sqlite(":memory:").unwrap().session_id;
    let sql = "SELECT 12";
    let review = app
        .review_statement_with_preview(&session, sql, Some(1))
        .unwrap();
    assert_eq!(review.class, "read_only");

    app.cancel_operation(&session).unwrap();
    app.cancel_matching(&session, Some(2)).unwrap();
    app.cancel_matching(&session, Some(1)).unwrap();
    app.cancel_matching(&session, Some(1)).unwrap();

    let error = app
        .prepare_start_preview(&session, sql.into(), Some(1))
        .err()
        .unwrap();
    assert_eq!(
        error.to_string(),
        "operation cancelled before SQLite execution"
    );
    assert_eq!(app.supervisor_operation_state(&session), None);
    assert_preview_history(&app, &[]);

    // Replaying the same review cannot rearm the cancelled Run. A new review
    // of identical SQL is independent of every Cancel sent for the old ID.
    assert!(app
        .review_statement_with_preview(&session, sql, Some(1))
        .is_err());
    app.review_statement_with_preview(&session, sql, Some(2))
        .unwrap();
    app.cancel_matching(&session, Some(1)).unwrap();
    let result = app.start_preview(&session, sql, Some(2)).unwrap();
    assert!(matches!(&result.rows[0][0], DbValue::Integer { digits, .. } if digits == "12"));
    assert!(app.start_preview(&session, sql, Some(2)).is_err());
    assert_preview_history(&app, &[(sql, "succeeded")]);
}

#[test]
fn queued_first_and_later_pulls_cancel_before_sqlite_execution() {
    let dir = TempDir::new("preview_queued_cancel");
    let app = app_with_meta(dir.path());
    let session = app.connect_sqlite(":memory:").unwrap().session_id;
    let first_sql = "SELECT 42";
    app.review_statement_with_preview(&session, first_sql, Some(3))
        .unwrap();
    let first = app
        .prepare_start_preview(&session, first_sql.into(), Some(3))
        .unwrap();
    assert_eq!(
        app.supervisor_operation_state(&session),
        Some(OperationState::Running)
    );
    app.cancel_matching(&session, Some(3)).unwrap();
    assert_eq!(
        app.supervisor_operation_state(&session),
        Some(OperationState::CancelRequested)
    );
    let error = app.run_preview(first).unwrap_err();
    assert_eq!(
        error.to_string(),
        "operation cancelled before SQLite execution"
    );
    assert_eq!(
        app.supervisor_operation_state(&session),
        Some(OperationState::Canceled)
    );

    app.review_statement_with_preview(&session, PAGED_SQL, Some(4))
        .unwrap();
    let token = app
        .start_preview(&session, PAGED_SQL, Some(4))
        .unwrap()
        .next_token
        .unwrap();
    let next = app.prepare_next_batch(&session, &token).unwrap();
    assert!(app.prepare_next_batch(&session, &token).is_err());
    app.cancel_matching(&session, Some(3)).unwrap();
    app.cancel_operation(&session).unwrap();
    assert_eq!(
        app.supervisor_operation_state(&session),
        Some(OperationState::Running)
    );
    app.cancel_matching(&session, Some(4)).unwrap();
    let error = app.run_preview(next).unwrap_err();
    assert_eq!(
        error.to_string(),
        "operation cancelled before SQLite execution"
    );
    assert_eq!(
        app.supervisor_operation_state(&session),
        Some(OperationState::Canceled)
    );
    assert_preview_history(&app, &[(PAGED_SQL, "cancelled"), (first_sql, "cancelled")]);

    app.review_statement_with_preview(&session, "SELECT 6", Some(5))
        .unwrap();
    assert!(app.start_preview(&session, "SELECT 6", Some(5)).is_ok());
}

#[test]
fn closing_or_dropping_a_queued_pull_releases_only_its_own_reservations() {
    let dir = TempDir::new("preview_worker_bound");
    let mut app = app_with_meta(dir.path());
    app.set_test_concurrency_cap(1);
    let closing = app.connect_sqlite(":memory:").unwrap().session_id;
    let continuing = app.connect_sqlite(":memory:").unwrap().session_id;
    let first = app.start_query(&continuing, PAGED_SQL).unwrap();
    assert_eq!(first.rows.len(), 100);
    let token = first.next_token.unwrap();
    assert_preview_history(&app, &[]);

    let held = app
        .prepare_start_preview(&closing, "SELECT 7".into(), None)
        .unwrap();
    app.close_session(&closing).unwrap();
    let busy = app.prepare_next_batch(&continuing, &token).err().unwrap();
    assert!(busy.to_string().contains("preview worker limit"));
    assert!(app.run_preview(held).is_err());
    assert!(app.cancel_operation(&closing).is_err());
    assert_preview_history(&app, &[(PAGED_SQL, "failed")]);
    assert!(app.next_batch(&continuing, &token).is_err());
    assert_preview_history(&app, &[(PAGED_SQL, "failed")]);

    // A worker dropped before it runs retires its exact supervisor operation
    // and releases the worker slot.
    let dropped = app
        .prepare_start_preview(&continuing, "SELECT 9".into(), None)
        .unwrap();
    drop(dropped);
    assert_eq!(
        app.supervisor_operation_state(&continuing),
        Some(OperationState::Unknown)
    );
    let fresh = app
        .start_query(&continuing, PAGED_SQL)
        .unwrap()
        .next_token
        .unwrap();
    assert_eq!(app.next_batch(&continuing, &fresh).unwrap().rows.len(), 2);
    assert_preview_history(&app, &[(PAGED_SQL, "succeeded"), (PAGED_SQL, "failed")]);
}

#[test]
fn late_browse_cancel_cannot_record_a_discarded_query_as_cancelled() {
    let dir = TempDir::new("browse_cancel");
    let file = dir.path().join("sample.sqlite");
    Connection::open(&file)
        .unwrap()
        .execute_batch("CREATE TABLE items(id INTEGER PRIMARY KEY); INSERT INTO items VALUES (42);")
        .unwrap();
    let app = app_with_meta(&dir.path().join("workspace"));
    let sid = app
        .connect_sqlite(file.to_str().unwrap())
        .unwrap()
        .session_id;
    // Clear result stops future pulls without sending a native command.
    let first = app.start_preview(&sid, PAGED_SQL, Some(42)).unwrap();
    assert!(first.next_token.is_some());
    let page = app
        .browse_page(
            &sid,
            app::BrowsePageRequest {
                object_name: "items".into(),
                filter_column: None,
                filter_value: None,
                sort_column: None,
                sort_direction: None,
                page: 0,
            },
        )
        .unwrap();
    assert_eq!(page.rows.len(), 1);
    let before = app.list_history(10).unwrap();
    assert_eq!(before.len(), 1);
    assert!(before[0].sql.contains("items"));
    assert_eq!(before[0].outcome, "succeeded");

    // Browse completed just before the cancellation reached the core.
    app.cancel_operation(&sid).unwrap();
    assert_eq!(app.list_history(10).unwrap(), before);
}

#[test]
fn old_cancel_cannot_consume_a_replacement_preview_even_with_identical_sql() {
    let dir = TempDir::new("preview_identity");
    let app = app_with_meta(dir.path());
    let sid = app.connect_sqlite(":memory:").unwrap().session_id;
    app.start_preview(&sid, PAGED_SQL, Some(1)).unwrap();
    let token = app
        .start_preview(&sid, PAGED_SQL, Some(2))
        .unwrap()
        .next_token
        .unwrap();
    app.cancel_matching(&sid, Some(1)).unwrap();
    app.cancel_operation(&sid).unwrap();
    assert_preview_history(&app, &[]);
    assert_eq!(app.next_batch(&sid, &token).unwrap().rows.len(), 2);
    assert_preview_history(&app, &[(PAGED_SQL, "succeeded")]);
}

#[test]
fn history_does_not_restore_a_preview_cleared_between_batches() {
    let dir = TempDir::new("preview_clear");
    let app = app_with_meta(dir.path());
    let first = app.connect_sqlite(":memory:").unwrap().session_id;
    let second = app.connect_sqlite(":memory:").unwrap().session_id;
    app.execute_query(&first, "SELECT 1").unwrap();
    let completes = app
        .start_query(&first, PAGED_SQL)
        .unwrap()
        .next_token
        .unwrap();
    let cancelled = app
        .start_preview(&second, PAGED_SQL, Some(11))
        .unwrap()
        .next_token
        .unwrap();
    assert_preview_history(&app, &[("SELECT 1", "succeeded")]);
    app.clear_history().unwrap();
    let terminal = app.next_batch(&first, &completes).unwrap();
    assert_eq!(terminal.rows.len(), 2);
    app.cancel_matching(&second, Some(11)).unwrap();
    assert!(app.next_batch(&second, &cancelled).is_err());
    assert_preview_history(&app, &[]);
    app.start_query(&first, "SELECT 2").unwrap();
    assert_preview_history(&app, &[("SELECT 2", "succeeded")]);
}

#[test]
fn history_resolves_an_interrupted_preview_once_and_respects_concurrent_clear() {
    use std::sync::mpsc::channel;
    use std::time::Duration;

    let dir = TempDir::new("preview_interrupt");
    let app = app_with_meta(dir.path());
    let sid = app.connect_sqlite(":memory:").unwrap().session_id;
    let timeout = Duration::from_secs(10);
    for clear in [false, true] {
        let token = app
            .start_preview(&sid, PAGED_SQL, Some(19))
            .unwrap()
            .next_token
            .unwrap();
        let (entered, waiting) = channel();
        let (release, proceed) = channel();
        let mut proceed = Some(proceed);
        app.inspect_test_connection(&sid, |connection, _| {
            connection
                .progress_handler(
                    1,
                    Some(move || {
                        if let Some(proceed) = proceed.take() {
                            let _ = entered.send(());
                            let _ = proceed.recv_timeout(timeout);
                        }
                        false
                    }),
                )
                .unwrap();
        });
        std::thread::scope(|scope| {
            let pull = scope.spawn(|| app.next_batch(&sid, &token));
            waiting
                .recv_timeout(timeout)
                .expect("SQLite began the second pull");
            if clear {
                app.clear_history().unwrap();
            }
            app.cancel_matching(&sid, Some(19)).unwrap();
            app.cancel_matching(&sid, Some(19)).unwrap();
            release.send(()).unwrap();
            let error = pull.join().unwrap().unwrap_err().to_string();
            assert!(error.contains("[sqlite.interrupt]"), "{error}");
        });
        assert!(app.next_batch(&sid, &token).is_err());
        if clear {
            assert_preview_history(&app, &[]);
        } else {
            assert_preview_history(&app, &[(PAGED_SQL, "cancelled")]);
        }
    }
}

#[test]
fn history_records_schema_drift_on_a_later_preview_batch_as_failed() {
    let dir = TempDir::new("preview_schema_drift");
    let file = dir.path().join("preview.sqlite");
    let writer = Connection::open(&file).unwrap();
    writer
        .execute_batch(
            "CREATE TABLE items(id INTEGER PRIMARY KEY);
             WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<102)
             INSERT INTO items SELECT n FROM seq;",
        )
        .unwrap();
    let app = app_with_meta(&dir.path().join("workspace"));
    let sid = app
        .connect_sqlite(file.to_str().unwrap())
        .unwrap()
        .session_id;
    let sql = "SELECT * FROM items ORDER BY id";
    let first = app.start_query(&sid, sql).unwrap();
    assert_eq!(first.rows.len(), 100);
    assert_eq!(first.columns, ["id"]);
    assert_preview_history(&app, &[]);
    writer
        .execute_batch("ALTER TABLE items ADD COLUMN label TEXT")
        .unwrap();
    let updated = app.describe_object(&sid, "items").unwrap();
    assert_eq!(updated.columns.len(), 2);

    let error = app
        .next_batch(&sid, &first.next_token.unwrap())
        .unwrap_err();
    assert!(error.to_string().contains("result columns changed"));
    assert_preview_history(&app, &[(sql, "failed")]);
}

// ---------------------------------------------------------------------------
// End-to-end persistence through with_meta_dir
// ---------------------------------------------------------------------------

#[test]
fn with_meta_dir_persists_preferences_drafts_and_history() {
    let meta_dir = TempDir::new("e2e");
    let db = synthetic_db("e2e");
    let app = app_with_meta(meta_dir.path());
    let info = app.connect_sqlite(&db.to_string_lossy()).expect("connect");

    // Preferences roundtrip.
    app.set_preference("ui.theme", "system").expect("set");
    app.set_preference("ui.language", "en").expect("set");
    assert_eq!(
        app.get_all_preferences().expect("get all"),
        vec![
            ("ui.language".to_string(), "en".to_string()),
            ("ui.theme".to_string(), "system".to_string()),
        ]
    );

    // Draft roundtrip (single slot).
    assert_eq!(app.load_draft().expect("load empty"), None);
    app.save_draft("SELECT 1").expect("save draft");
    assert_eq!(
        app.load_draft().expect("load draft"),
        Some("SELECT 1".into())
    );

    // Executed reads are recorded natively.
    app.execute_query(&info.session_id, "SELECT COUNT(*) FROM synthetic_items")
        .expect("query");
    let history = app.list_history(10).expect("list");
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].sql, "SELECT COUNT(*) FROM synthetic_items");
    assert_eq!(history[0].kind, "read");
    assert_eq!(history[0].outcome, "succeeded");
    assert!(history[0].executed_at >= 0);

    // Clear is user-controllable.
    app.clear_history().expect("clear");
    assert_eq!(history_sqls(&app), Vec::<String>::new());

    drop(app);
    // Everything PERSISTED on disk: a second app instance on the same meta
    // directory sees the same preferences, draft, and (fresh) history.
    let app2 = app_with_meta(meta_dir.path());
    assert_eq!(
        app2.get_all_preferences().expect("prefs persisted"),
        vec![
            ("ui.language".to_string(), "en".to_string()),
            ("ui.theme".to_string(), "system".to_string()),
        ]
    );
    assert_eq!(
        app2.load_draft().expect("draft persisted"),
        Some("SELECT 1".to_string())
    );
    assert_eq!(app2.list_history(10).expect("history cleared"), vec![]);
    remove_db(&db);
}

#[test]
fn memory_session_reads_record_history_without_exception() {
    let meta_dir = TempDir::new("memory");
    let app = app_with_meta(meta_dir.path());
    let info = app.connect_sqlite(":memory:").expect("memory connect");
    app.execute_query(&info.session_id, "SELECT 1")
        .expect("query");
    let history = app.list_history(10).expect("list");
    assert_eq!(history.len(), 1, "no exception for :memory: sessions");
    assert_eq!(history[0].sql, "SELECT 1");
    assert_eq!(history[0].kind, "read");
}

// ---------------------------------------------------------------------------
// Honest degradation
// ---------------------------------------------------------------------------

#[test]
fn blocked_meta_dir_degrades_honestly_and_sessions_are_unaffected() {
    // A meta "directory" that is actually a regular FILE: create_dir_all
    // fails, the store open refuses, and with_meta_dir must degrade to
    // NO store — never panic, never take sessions down.
    let parent = TempDir::new("blocked");
    let blocked = parent.path().join("blocked-by-file");
    fs::write(&blocked, b"not-a-directory").expect("block the meta dir");

    let app = Db900App::with_hooks_and_meta_dir(Arc::new(|_| None), Arc::new(|_| true), &blocked);
    let db = synthetic_db("blocked");
    let info = app
        .connect_sqlite(&db.to_string_lossy())
        .expect("sessions are unaffected by the store failure");
    let rows = app
        .execute_query(&info.session_id, "SELECT COUNT(*) FROM synthetic_items")
        .expect("queries are unaffected");
    assert_eq!(rows.rows.len(), 1);

    // Every persistence method returns the DISTINCT honest refusal.
    for msg in [
        app.set_preference("k", "v").err().map(|e| e.to_string()),
        app.get_all_preferences().err().map(|e| e.to_string()),
        app.save_draft("SELECT 1").err().map(|e| e.to_string()),
        app.load_draft().err().map(|e| e.to_string()),
        app.list_history(10).err().map(|e| e.to_string()),
        app.clear_history().err().map(|e| e.to_string()),
    ]
    .iter()
    .flatten()
    {
        assert!(
            msg.contains("local state unavailable"),
            "expected the distinct local-state-unavailable refusal, got: {msg}"
        );
    }
    remove_db(&db);
}

#[test]
fn without_store_new_app_refuses_persistence_honestly() {
    // `new()` (and the test-only `with_hooks`) build NO store; the refusal
    // is the same distinct message and queries still work.
    let app = app_without_meta();
    let info = app.connect_sqlite(":memory:").expect("connect");
    app.execute_query(&info.session_id, "SELECT 1")
        .expect("query works without a store");
    let err = app.set_preference("k", "v").expect_err("no store");
    assert!(format!("{err}").contains("local state unavailable"));
}

// ---------------------------------------------------------------------------
// History truth: kind/outcome match what actually executed
// ---------------------------------------------------------------------------

#[test]
fn mutations_record_kind_outcome_for_success_and_terminal_failure() {
    let meta_dir = TempDir::new("truth");
    let db = synthetic_db("truth");
    let app = app_with_meta(meta_dir.path());
    let info = app.connect_sqlite(&db.to_string_lossy()).expect("connect");
    app.request_change_session(&info.session_id)
        .expect("elevate");

    // data_write success.
    let insert = "INSERT INTO synthetic_items (id, label) VALUES (6, 'zeta')";
    app.review_and_execute(&info.session_id, insert, insert, None)
        .expect("insert executes");

    // schema_change success (destructive class: typed verb required).
    let create = "CREATE TABLE synthetic_extra (x INTEGER)";
    app.review_and_execute(&info.session_id, create, create, Some("create"))
        .expect("create executes");

    // Terminal failure of an EXECUTED attempt: a UNIQUE violation on the id
    // just inserted. All gates pass; the engine refuses — history must
    // record the honest failed outcome.
    let dup = "INSERT INTO synthetic_items (id, label) VALUES (6, 'duplicate')";
    let err = app
        .review_and_execute(&info.session_id, dup, dup, None)
        .expect_err("engine-level UNIQUE violation fails the mutation");
    assert!(
        format!("{err}").contains("sqlite"),
        "the engine error surfaces: {err}"
    );

    let history = app.list_history(10).expect("list");
    assert_eq!(
        history,
        vec![
            HistoryRecord {
                sql: dup.to_string(),
                kind: "data_write".to_string(),
                outcome: "failed".to_string(),
                executed_at: history.first().map(|r| r.executed_at).unwrap_or_default(),
            },
            HistoryRecord {
                sql: create.to_string(),
                kind: "schema_change".to_string(),
                outcome: "succeeded".to_string(),
                executed_at: history.get(1).map(|r| r.executed_at).unwrap_or_default(),
            },
            HistoryRecord {
                sql: insert.to_string(),
                kind: "data_write".to_string(),
                outcome: "succeeded".to_string(),
                executed_at: history.get(2).map(|r| r.executed_at).unwrap_or_default(),
            },
        ],
        "newest first, exact kind/outcome per statement"
    );
    remove_db(&db);
}

#[test]
fn reviewed_row_producing_mutations_are_refused_before_persisting_changes() {
    let directory = tempfile::tempdir().expect("reserve a fixture directory");
    let db = seed_reviewed_mutation_fixture(directory.path());
    let app = app_with_meta(&directory.path().join("meta"));
    let info = app.connect_sqlite(&db.to_string_lossy()).expect("connect");
    let sid = &info.session_id;
    app.request_change_session(sid).expect("elevate");
    let original = persisted_items(&db);

    let returning = [
        "INSERT INTO items VALUES (3, 'gamma', 3) RETURNING id",
        "UPDATE items SET quantity = 9 WHERE id = 1 RETURNING quantity",
        "DELETE FROM items WHERE id = 2 RETURNING label",
    ];
    for sql in returning {
        let review = app.review_statement(sid, sql).expect("review statement");
        assert_eq!(review.class, "data_write");
        let err = app
            .review_and_execute(sid, sql, sql, None)
            .expect_err("the approved row-producing write must be refused");
        assert!(
            err.to_string().contains("sqlite.mutation_returns_rows"),
            "{err}"
        );
        assert_eq!(persisted_items(&db), original);
    }

    let ordinary = "INSERT INTO items VALUES (3, 'gamma', 3)";
    let inserted = app
        .review_and_execute(sid, ordinary, ordinary, None)
        .expect("approved ordinary insert");
    assert_eq!(inserted.rows_affected, 1);
    let no_match = "UPDATE items SET quantity = 0 WHERE id = 99";
    let no_op = app
        .review_and_execute(sid, no_match, no_match, None)
        .expect("approved no-op update");
    assert_eq!(no_op.rows_affected, 0);
    app.close_session(sid).expect("close edited database");

    let mut expected = original;
    expected.push((3, "gamma".to_string(), 3));
    assert_eq!(persisted_items(&db), expected);
    let history = app.list_history(10).expect("list history");
    let operations: Vec<_> = history
        .iter()
        .map(|r| (r.sql.as_str(), r.kind.as_str(), r.outcome.as_str()))
        .collect();
    assert_eq!(
        operations,
        [
            (no_match, "data_write", "succeeded"),
            (ordinary, "data_write", "succeeded"),
            (returning[2], "data_write", "failed"),
            (returning[1], "data_write", "failed"),
            (returning[0], "data_write", "failed"),
        ]
    );
}

#[test]
fn chained_upsert_update_requires_typed_verb_and_native_approval() {
    let directory = tempfile::tempdir().expect("reserve a fixture directory");
    let db = seed_reviewed_mutation_fixture(directory.path());
    let shown = Arc::new(Mutex::new(Vec::new()));
    let app = Db900App::with_hooks_and_meta_dir(
        Arc::new(|_| None),
        {
            let shown = Arc::clone(&shown);
            Arc::new(move |confirmation| {
                let mut dialogs = shown.lock().expect("record the dialog");
                let approve = matches!(confirmation, Confirmation::Elevation { .. })
                    || dialogs
                        .iter()
                        .any(|prompt| matches!(prompt, Confirmation::Mutation { .. }));
                dialogs.push(confirmation.clone());
                approve
            })
        },
        &directory.path().join("meta"),
    );
    let info = app.connect_sqlite(&db.to_string_lossy()).expect("connect");
    let sid = &info.session_id;
    app.request_change_session(sid).expect("elevate");
    let original = persisted_items(&db);
    let sql = "INSERT INTO items VALUES (3, 'beta', 8) \
                ON CONFLICT(id) DO NOTHING \
                ON CONFLICT(label) DO UPDATE SET quantity = excluded.quantity";

    let review = app.review_statement(sid, sql).expect("review statement");
    assert_eq!(review.class, "data_write");
    assert_eq!(review.primary_verb.as_deref(), Some("INSERT"));
    assert!(review.destructive);
    let missing_word = app
        .review_and_execute(sid, sql, sql, None)
        .expect_err("reviewed destructive upsert requires the typed verb");
    assert!(missing_word.to_string().contains("typed confirmation"));
    assert_eq!(shown.lock().expect("read dialogs").len(), 1);
    assert_eq!(persisted_items(&db), original);
    assert!(app.list_history(10).expect("list history").is_empty());

    let declined = app
        .review_and_execute(sid, sql, sql, Some("insert"))
        .expect_err("typed verb alone does not approve the native dialog");
    assert!(declined.to_string().contains("declined"));
    assert_eq!(persisted_items(&db), original);
    assert!(app.list_history(10).expect("list history").is_empty());

    let approved = app
        .review_and_execute(sid, sql, sql, Some("insert"))
        .expect("typed and approved upsert");
    assert_eq!(approved.rows_affected, 1);
    app.close_session(sid).expect("close edited database");
    let mut expected = original;
    expected[1].2 = 8;
    assert_eq!(persisted_items(&db), expected);
    let dialogs = shown.lock().expect("read dialogs");
    assert_eq!(dialogs.len(), 3);
    for dialog in &dialogs[1..] {
        assert!(
            matches!(dialog, Confirmation::Mutation { sql: exact, verb, destructive: true, .. }
                if exact == sql && verb == "INSERT"),
            "each mutation dialog shows the exact reviewed SQL and destructive classification"
        );
    }
    let history = app.list_history(10).expect("list history");
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].sql, sql);
    assert_eq!(history[0].kind, "data_write");
    assert_eq!(history[0].outcome, "succeeded");
}

#[test]
fn chained_do_nothing_upsert_reports_zero_after_native_approval() {
    let directory = tempfile::tempdir().expect("reserve a fixture directory");
    let db = seed_reviewed_mutation_fixture(directory.path());
    let sql = "INSERT INTO items VALUES (3, 'beta', 8) \
               ON CONFLICT(id) DO NOTHING ON CONFLICT(label) DO NOTHING";
    let mutation_dialogs = Arc::new(AtomicU64::new(0));
    let calls = Arc::clone(&mutation_dialogs);
    let app = Db900App::with_hooks_and_meta_dir(
        Arc::new(|_| None),
        Arc::new(move |confirmation| {
            if let Confirmation::Mutation {
                sql: shown,
                verb,
                destructive,
                ..
            } = confirmation
            {
                assert_eq!(shown, sql);
                assert_eq!(verb, "INSERT");
                assert!(!destructive);
                calls.fetch_add(1, Ordering::Relaxed);
            }
            true
        }),
        &directory.path().join("meta"),
    );
    let info = app.connect_sqlite(&db.to_string_lossy()).expect("connect");
    let sid = &info.session_id;
    app.request_change_session(sid).expect("elevate");
    let original = persisted_items(&db);
    assert!(!app.review_statement(sid, sql).expect("review").destructive);
    let result = app
        .review_and_execute(sid, sql, sql, None)
        .expect("approved upsert");
    assert_eq!(mutation_dialogs.load(Ordering::Relaxed), 1);
    assert_eq!(result.rows_affected, 0);
    app.close_session(sid).expect("close edited database");
    assert_eq!(persisted_items(&db), original);
    let history = app.list_history(10).expect("list history");
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].sql, sql);
    assert_eq!(history[0].kind, "data_write");
    assert_eq!(history[0].outcome, "succeeded");
}

fn seed_reviewed_mutation_fixture(dir: &Path) -> PathBuf {
    let path = dir.join("items.sqlite");
    let conn = Connection::open(&path).expect("open fixture");
    conn.execute_batch(
        "CREATE TABLE items (id INTEGER PRIMARY KEY, label TEXT NOT NULL UNIQUE,
                            quantity INTEGER NOT NULL);
         INSERT INTO items VALUES (1, 'alpha', 1), (2, 'beta', 2);",
    )
    .expect("seed fixture");
    path
}

#[test]
fn a_write_review_cannot_follow_a_switch_or_reopen() {
    let first_dir = tempfile::tempdir().unwrap();
    let second_dir = tempfile::tempdir().unwrap();
    // Deliberately use the same basename, schema, rows and SQL in both files.
    let first_file = seed_reviewed_mutation_fixture(first_dir.path());
    let second_file = seed_reviewed_mutation_fixture(second_dir.path());
    let original = persisted_items(&first_file);
    assert_eq!(persisted_items(&second_file), original);

    let targets = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&targets);
    let app = Db900App::with_hooks_and_meta_dir(
        Arc::new(|_| None),
        Arc::new(move |confirmation| {
            if let Confirmation::Mutation { database_path, .. } = confirmation {
                recorded.lock().unwrap().push(PathBuf::from(database_path));
            }
            true
        }),
        &first_dir.path().join("meta"),
    );
    let sql = "UPDATE items SET quantity = quantity + 1 WHERE id = 2";
    let open = |path: &Path| {
        app.connect_sqlite(path.to_str().unwrap())
            .unwrap()
            .session_id
    };
    let review = |sid: &str| app.review_statement(sid, sql).unwrap().review_id.unwrap();

    let first = open(&first_file);
    let stale = review(&first);
    let second = open(&second_file);
    app.close_session(&first).unwrap();
    // A real review of the identical SQL exists on the new writable target.
    let current = review(&second);
    app.request_change_session(&second).unwrap();
    assert_ne!(stale, current);
    assert!(app
        .execute_mutation(&first, sql, sql, None, &stale)
        .unwrap_err()
        .to_string()
        .contains("unknown session"));
    let wrong_session = app
        .execute_mutation(&second, sql, sql, None, &stale)
        .unwrap_err();
    assert!(wrong_session
        .to_string()
        .contains("review this statement again"));

    let reopened = open(&first_file);
    app.request_change_session(&reopened).unwrap();
    let _fresh_review = review(&reopened);
    assert_ne!(reopened, first);
    assert!(app
        .execute_mutation(&reopened, sql, sql, None, &stale)
        .is_err());
    assert!(targets.lock().unwrap().is_empty());
    assert!(app.list_history(10).unwrap().is_empty());
    assert_eq!(persisted_items(&first_file), original);
    assert_eq!(persisted_items(&second_file), original);

    let result = app
        .execute_mutation(&second, sql, sql, None, &current)
        .unwrap();
    assert_eq!(result.rows_affected, 1);
    assert!(app
        .execute_mutation(&second, sql, sql, None, &current)
        .is_err());
    assert_eq!(
        targets.lock().unwrap().as_slice(),
        std::slice::from_ref(&second_file)
    );
    app.close_session(&second).unwrap();
    app.close_session(&reopened).unwrap();
    let mut expected = original.clone();
    expected[1].2 += 1;
    assert_eq!(persisted_items(&first_file), original);
    assert_eq!(persisted_items(&second_file), expected);
    let history = app.list_history(10).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].sql, sql);
    assert_eq!(history[0].outcome, "succeeded");
}

#[test]
fn choosing_an_invalid_database_keeps_the_original_review_usable() {
    let dir = tempfile::tempdir().unwrap();
    let working = seed_reviewed_mutation_fixture(dir.path());
    let invalid = dir.path().join("unreadable.sqlite");
    let contents = b"This is a text document, not a SQLite database.";
    fs::write(&invalid, contents).unwrap();
    let chosen = invalid.clone();
    let app = Db900App::with_open_dialog(
        Arc::new(|_| None),
        Arc::new(|_| true),
        Arc::new(move || Some(chosen.clone())),
    );
    let sid = app
        .connect_sqlite(working.to_str().unwrap())
        .unwrap()
        .session_id;
    app.request_change_session(&sid).unwrap();
    let sql = "UPDATE items SET quantity = quantity + 1 WHERE id = 1";
    let review_id = app.review_statement(&sid, sql).unwrap().review_id.unwrap();
    let err = app
        .connect_sqlite_from_dialog()
        .expect_err("the invalid selection must not produce a replacement session");
    assert!(err.to_string().contains("sqlite.corrupt"));
    let result = app
        .execute_mutation(&sid, sql, sql, None, &review_id)
        .unwrap();
    assert_eq!(result.rows_affected, 1);
    app.close_session(&sid).unwrap();
    assert_eq!(
        persisted_items(&working),
        [(1, "alpha".into(), 2), (2, "beta".into(), 2)]
    );
    assert_eq!(fs::read(&invalid).unwrap(), contents);
}

#[test]
fn a_new_review_replaces_the_prior_statement_in_the_same_session() {
    let dir = tempfile::tempdir().unwrap();
    let path = seed_reviewed_mutation_fixture(dir.path());
    let app = Db900App::with_hooks(Arc::new(|_| None), Arc::new(|_| true));
    let sid = app
        .connect_sqlite(path.to_str().unwrap())
        .unwrap()
        .session_id;
    app.request_change_session(&sid).unwrap();
    let sql = "UPDATE items SET quantity = 0 WHERE id = 1";
    let other = "UPDATE items SET quantity = 1 WHERE id = 2";
    let original = persisted_items(&path);
    let prior = app.review_statement(&sid, sql).unwrap().review_id.unwrap();
    let latest = app
        .review_statement(&sid, other)
        .unwrap()
        .review_id
        .unwrap();
    assert!(app.execute_mutation(&sid, sql, sql, None, &prior).is_err());
    assert!(app.execute_mutation(&sid, sql, sql, None, &latest).is_err());
    assert_eq!(persisted_items(&path), original);
    let read = app.review_statement(&sid, "SELECT 1").unwrap();
    assert!(read.review_id.is_none());
    assert!(app
        .execute_mutation(&sid, other, other, None, &latest)
        .is_err());
    assert_eq!(persisted_items(&path), original);
}

fn persisted_items(path: &Path) -> Vec<(i64, String, i64)> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("reopen fixture on disk");
    let mut statement = conn
        .prepare("SELECT id, label, quantity FROM items ORDER BY id")
        .expect("prepare persisted rows query");
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("query persisted rows")
        .collect::<Result<Vec<_>, _>>()
        .expect("decode persisted rows")
}

#[test]
fn refusals_review_and_preclassification_rejects_record_nothing() {
    let meta_dir = TempDir::new("refusals");
    let db = synthetic_db("refusals");
    let app = app_with_meta(meta_dir.path());
    let info = app.connect_sqlite(&db.to_string_lossy()).expect("connect");

    // One SUCCESSFUL read first (the counterweight: the store works).
    app.execute_query(&info.session_id, "SELECT 1")
        .expect("query");
    assert_eq!(history_sqls(&app), vec!["SELECT 1".to_string()]);

    // Pre-classification reject on the query path: records nothing.
    app.execute_query(
        &info.session_id,
        "INSERT INTO synthetic_items (id, label) VALUES (6, 'x')",
    )
    .expect_err("query path refuses writes");
    // review_statement: pure display data, records nothing.
    app.review_statement(&info.session_id, "SELECT 2")
        .expect("review");
    // Safe-mode mutation refusal: nothing.
    let sql = "INSERT INTO synthetic_items (id, label) VALUES (6, 'zeta')";
    app.review_and_execute(&info.session_id, sql, sql, None)
        .expect_err("safe mode refuses");
    // Unknown-session refusals: nothing.
    app.review_and_execute(
        "SessionId(00000000000000000000000000000000)",
        sql,
        sql,
        None,
    )
    .expect_err("unknown session refuses");

    // Elevated but REFUSED mutations record nothing: declined native dialog,
    // missing typed word for a destructive statement, read-class statement.
    let shown: Arc<std::sync::Mutex<Vec<Confirmation>>> =
        Arc::new(std::sync::Mutex::new(Vec::new()));
    let rule = {
        let shown = Arc::clone(&shown);
        Arc::new(move |c: &Confirmation| {
            shown.lock().expect("shown").push(c.clone());
            !matches!(c, Confirmation::Mutation { .. })
        })
    };
    let hooked = Db900App::with_hooks_and_meta_dir(Arc::new(|_| None), rule, meta_dir.path());
    let info2 = hooked
        .connect_sqlite(&db.to_string_lossy())
        .expect("connect");
    hooked
        .request_change_session(&info2.session_id)
        .expect("elevate (approved)");

    let declined = "INSERT INTO synthetic_items (id, label) VALUES (7, 'eta')";
    hooked
        .review_and_execute(&info2.session_id, declined, declined, None)
        .expect_err("declined native dialog refuses");
    let destructive = "DELETE FROM synthetic_items";
    hooked
        .review_and_execute(&info2.session_id, destructive, destructive, None)
        .expect_err("destructive without typed word refuses");
    let read = "SELECT COUNT(*) FROM synthetic_items";
    hooked
        .review_and_execute(&info2.session_id, read, read, None)
        .expect_err("read on the mutation path refuses");

    // Nothing above appended a single row: still exactly the one success.
    assert_eq!(
        history_sqls(&app),
        vec!["SELECT 1".to_string()],
        "refusals, reviews, and pre-classification rejects record NOTHING"
    );
    // The declined-mutation app shares the same store: same single row.
    assert_eq!(history_sqls(&hooked), vec!["SELECT 1".to_string()]);
    assert_eq!(
        shown.lock().expect("shown").len(),
        2,
        "elevation + exactly one mutation dialog"
    );
    remove_db(&db);
}

// ---------------------------------------------------------------------------
// Best-effort append: a failing store never fails the user operation
// ---------------------------------------------------------------------------

#[cfg(unix)]
#[test]
fn failing_history_append_never_fails_the_operation() {
    use std::os::unix::fs::PermissionsExt;

    let meta_dir = TempDir::new("readonly_meta");
    let db = synthetic_db("readonly_meta");
    let app = app_with_meta(meta_dir.path());
    let info = app.connect_sqlite(&db.to_string_lossy()).expect("connect");

    // Make the meta DIRECTORY read-only AFTER the open: the store is alive
    // for reads, but every write now fails (no journal can be created), so
    // the native history append fails while the user's operation must not.
    fs::set_permissions(meta_dir.path(), std::fs::Permissions::from_mode(0o555))
        .expect("chmod 0555 the meta dir");
    struct Restore<'a>(&'a Path);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            if let Err(e) = fs::set_permissions(self.0, std::fs::Permissions::from_mode(0o755)) {
                eprintln!("note: could not restore 0755 on temp meta dir: {e}");
            }
        }
    }
    let _restore = Restore(meta_dir.path());

    let mode = fs::metadata(meta_dir.path())
        .expect("meta dir metadata")
        .permissions()
        .mode();
    if mode & 0o222 != 0 {
        eprintln!(
            "SKIP: filesystem ignores chmod (mode still {mode:o}); the read-only-meta-dir \
             append-failure fixture cannot be exercised here"
        );
        remove_db(&db);
        return;
    }

    // The query SUCCEEDS although the history append fails.
    app.execute_query(&info.session_id, "SELECT 1")
        .expect("the operation succeeds while the append fails");
    // Reads still work through the same store: history stayed empty because
    // the append failed (best-effort, honestly skipped).
    assert_eq!(
        history_sqls(&app),
        Vec::<String>::new(),
        "the failed append recorded nothing and did not raise"
    );

    // Once the store is writable again, recording resumes.
    drop(_restore);
    fs::set_permissions(meta_dir.path(), std::fs::Permissions::from_mode(0o755))
        .expect("restore writable meta dir");
    app.execute_query(&info.session_id, "SELECT 2")
        .expect("query after recovery");
    assert_eq!(
        history_sqls(&app),
        vec!["SELECT 2".to_string()],
        "recording resumes when the store is writable again"
    );
    remove_db(&db);
}

#[test]
fn recovery_keeps_the_wal_only_draft_and_starts_a_clean_workspace() {
    let source = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let source_db = source.path().join("900db-meta.db");
    {
        let app = app_with_meta(source.path());
        app.save_draft("SELECT 1").unwrap();
        let session = app.connect_sqlite(":memory:").unwrap();
        app.execute_query(&session.session_id, "SELECT 2").unwrap();
    }

    // The production schema is intact in the main file. Only the WAL contains
    // the missing migration and the latest draft. Capture an idle fixture with
    // a single writer held open so SQLite cannot checkpoint it on last close.
    let writer = Connection::open(&source_db).unwrap();
    writer
        .execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA wal_autocheckpoint=0;
             BEGIN;
             DELETE FROM meta_migrations WHERE version=1;
             UPDATE drafts SET text='SELECT 3';
             COMMIT;",
        )
        .unwrap();
    let files = ["900db-meta.db", "900db-meta.db-wal", "900db-meta.db-shm"];
    let original = files.map(|name| {
        let bytes = fs::read(source.path().join(name)).unwrap();
        assert!(!bytes.is_empty());
        fs::write(workspace.path().join(name), &bytes).unwrap();
        bytes
    });
    drop(writer);

    let fresh = app_with_meta(workspace.path());
    assert_eq!(fresh.load_draft().unwrap(), None);
    assert!(history_sqls(&fresh).is_empty());
    fresh.save_draft("SELECT 4").unwrap();
    drop(fresh);
    let reopened = app_with_meta(workspace.path());
    assert_eq!(reopened.load_draft().unwrap().as_deref(), Some("SELECT 4"));
    assert!(history_sqls(&reopened).is_empty());

    let archive = fs::read_dir(workspace.path().join("recovery"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|ext| ext == "db"))
        .expect("preserved metadata database");
    let restored = tempfile::tempdir().unwrap();
    for ((name, extension), bytes) in files
        .into_iter()
        .zip(["db", "db-wal", "db-shm"])
        .zip(original)
    {
        let saved = fs::read(archive.with_extension(extension)).expect("preserved file set");
        assert!(saved == bytes, "recovery changed {name}");
        fs::write(restored.path().join(name), saved).unwrap();
    }
    // Inspect a copy so opening SQLite cannot change the preserved files.
    let copy = Connection::open(restored.path().join(files[0])).unwrap();
    let recovered: (String, String) = copy
        .query_row(
            "SELECT text, sql FROM drafts CROSS JOIN history",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(recovered, ("SELECT 3".into(), "SELECT 2".into()));
}

#[test]
fn metadata_during_confirmation_cannot_swallow_a_cancelled_write() {
    use db900db_core::operation::OperationLane;
    use std::sync::mpsc;
    use std::time::Duration;

    let dir = tempfile::tempdir().unwrap();
    let file = seed_reviewed_mutation_fixture(dir.path());
    let original = persisted_items(&file);
    let (shown, dialog) = mpsc::channel();
    let (approve, approval) = mpsc::channel();
    let approval = Mutex::new(approval);
    let timeout = Duration::from_secs(10);
    let mut app = Db900App::with_hooks_and_meta_dir(
        Arc::new(|_| None),
        Arc::new(move |confirmation| {
            if matches!(confirmation, Confirmation::Mutation { .. }) {
                shown.send(()).unwrap();
                approval.lock().unwrap().recv_timeout(timeout).unwrap();
            }
            true
        }),
        &dir.path().join("meta"),
    );
    // Exercise both lanes even on a single-core test host.
    app.set_test_concurrency_cap(2);
    let sid = app
        .connect_sqlite(file.to_str().unwrap())
        .unwrap()
        .session_id;
    app.request_change_session(&sid).unwrap();
    let sql = "UPDATE items SET quantity = quantity + 1 WHERE id = 1";
    let (operation, result) = std::thread::scope(|scope| {
        let write = scope.spawn(|| app.review_and_execute(&sid, sql, sql, None));
        dialog.recv_timeout(timeout).unwrap();
        let operation = app
            .active_test_operation(&sid, OperationLane::Interactive)
            .unwrap();
        let schema = app.discover(&sid).unwrap();
        assert!(schema.objects.iter().any(|obj| obj.name == "items"));
        app.cancel_operation(&sid).unwrap();
        assert_eq!(
            app.test_operation_state(operation),
            Some(OperationState::CancelRequested)
        );
        approve.send(()).unwrap();
        (operation, write.join().unwrap())
    });
    assert_eq!(persisted_items(&file), original);
    assert!(history_sqls(&app).is_empty());
    assert_eq!(
        app.test_operation_state(operation),
        Some(OperationState::Canceled)
    );
    assert!(result
        .unwrap_err()
        .to_string()
        .to_lowercase()
        .contains("cancel"));
    app.execute_query(&sid, "SELECT 1").unwrap();
    assert_eq!(history_sqls(&app), ["SELECT 1"]);
}
