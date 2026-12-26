//! Exercise real SQLite read failures against closed, disposable copies.
//! The test hooks supply chooser paths and refuse any write confirmation.
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use db900db_connectors::DbValue;
use db900db_core::OperationState;
use rusqlite::{Connection, ErrorCode, OpenFlags};

#[allow(dead_code)]
#[path = "../src/app.rs"]
mod app;

use app::{BrowsePageRequest, Db900App, ExportFormat, ExportOutcome};

const PAGE: usize = 1024;
const SQL: &str = "SELECT label FROM items ORDER BY id";
const CORRUPT: &str = "SQLite detected corruption. Check the database against a backup.";
const WRONG_FORMAT: &str = "SQLite could not read the file as a database. Check the file format.";

fn healthy(dir: &Path) -> PathBuf {
    let path = dir.join("healthy.sqlite");
    let db = Connection::open(&path).unwrap();
    db.pragma_update(None, "page_size", PAGE as i64).unwrap();
    db.execute_batch(
        "CREATE TABLE items(id INTEGER PRIMARY KEY, label TEXT NOT NULL);
         WITH RECURSIVE seq(id) AS (VALUES(1) UNION ALL SELECT id+1 FROM seq WHERE id < 180)
         INSERT INTO items SELECT id, printf('%0100d',id) FROM seq;",
    )
    .unwrap();
    path
}

fn read_only(path: &Path) -> Connection {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap()
}

// Only damage the last table leaf. Verify the fault independently with the
// bundled driver: the first batch and its lookahead must succeed, then stepping
// must fail with SQLITE_CORRUPT, not EOF or a preparation error.
fn late_damage(healthy: &[u8], path: &Path) -> Vec<u8> {
    let mut bytes = healthy.to_vec();
    let last = bytes.len() - PAGE;
    assert_eq!(bytes[last], 0x0d);
    bytes[last..].fill(0);
    fs::write(path, &bytes).unwrap();
    let conn = read_only(path);
    let mut stmt = conn.prepare(SQL).unwrap();
    let mut rows = stmt.query([]).unwrap();
    let mut count = 0;
    let err = loop {
        match rows.next() {
            Ok(Some(_)) => count += 1,
            Ok(None) => panic!("damaged leaf did not cause an error"),
            Err(err) => break err,
        }
    };
    assert_eq!(err.sqlite_error_code(), Some(ErrorCode::DatabaseCorrupt));
    assert!((101..180).contains(&count));
    bytes
}

fn connect(app: &Db900App, path: &Path) -> String {
    let session = app.connect_sqlite(path.to_str().unwrap()).unwrap();
    assert!(session.read_only);
    session.session_id
}

fn assert_failure(app: &Db900App, sid: &str, err: app::AppError, operation: &str) {
    // Match the entire diagnostic so a leaked path, SQL or raw driver
    // message would fail this check even if the guidance is still present.
    assert_eq!(
        err.to_string(),
        format!("sqlite {operation} failed: {CORRUPT} [sqlite.corrupt]")
    );
    assert_eq!(
        app.supervisor_operation_state(sid),
        Some(OperationState::Failed)
    );
}

#[test]
fn damaged_open_and_wrong_format_preserve_the_active_session_and_files() {
    let dir = tempfile::tempdir().unwrap();
    let good = healthy(dir.path());
    let original = fs::read(&good).unwrap();
    let selected = dir.path().join("selected.sqlite");
    let picker = selected.clone();
    let app = Db900App::with_open_dialog(
        Arc::new(|_| None),
        Arc::new(|_| false),
        Arc::new(move || Some(picker.clone())),
    );
    let sid = connect(&app, &good);
    // Keep a valid SQLite header but remove a page that header declares.
    for (bytes, code, guidance) in [
        (
            &original[..original.len() - PAGE],
            ErrorCode::DatabaseCorrupt,
            CORRUPT,
        ),
        (
            b"plain text".as_slice(),
            ErrorCode::NotADatabase,
            WRONG_FORMAT,
        ),
    ] {
        fs::write(&selected, bytes).unwrap();
        let err = read_only(&selected)
            .query_row("PRAGMA main.schema_version", [], |row| row.get::<_, i64>(0))
            .unwrap_err();
        assert_eq!(err.sqlite_error_code(), Some(code));
        let err = app.connect_sqlite_from_dialog().unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("sqlite open failed: {guidance} [sqlite.corrupt]")
        );
        assert!(fs::read(&selected).unwrap() == bytes);
        let result = app.start_query(&sid, "SELECT count(*) FROM items").unwrap();
        assert!(matches!(&result.rows[0][0], DbValue::Integer { digits, .. } if digits == "180"));
    }
    app.close_session(&sid).unwrap();
    assert!(fs::read(good).unwrap() == original);
}

fn page(page: u64) -> BrowsePageRequest {
    BrowsePageRequest {
        object_name: "items".into(),
        sort_column: Some("id".into()),
        sort_direction: Some("asc".into()),
        filter_column: None,
        filter_value: None,
        page,
    }
}

fn assert_labels(rows: &[Vec<DbValue>], first: usize, last: usize) {
    assert_eq!(rows.len(), last - first + 1);
    for (id, row) in (first..=last).zip(rows) {
        assert_eq!(row.last(), Some(&DbValue::Text(format!("{id:0100}"))));
    }
}

#[test]
fn late_read_errors_fail_browse_and_query_once_then_healthy_pages_load() {
    let dir = tempfile::tempdir().unwrap();
    let good = healthy(dir.path());
    let original = fs::read(&good).unwrap();
    let bad = dir.path().join("damaged.sqlite");
    let damaged = late_damage(&original, &bad);
    let app = Db900App::with_meta_dir(&dir.path().join("workspace"));
    let sid = connect(&app, &bad);
    assert_eq!(app.discover(&sid).unwrap().objects[0].name, "items");
    let first = app.browse_page(&sid, page(0)).unwrap();
    assert!(first.truncated);
    assert_labels(&first.rows, 1, 100);
    let before = app.list_history(100).unwrap();
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].outcome, "succeeded");
    assert!(before[0].sql.contains("items"));
    let err = app.browse_page(&sid, page(1)).unwrap_err();
    assert_failure(&app, &sid, err, "browse");
    assert!(fs::read(&bad).unwrap() == damaged);
    assert_eq!(app.list_history(100).unwrap(), before);

    let batch = app.start_query(&sid, SQL).unwrap();
    assert_labels(&batch.rows, 1, 100);
    assert_eq!(app.list_history(100).unwrap(), before);
    let token = batch.next_token.unwrap();
    let err = app.next_batch(&sid, &token).unwrap_err();
    assert_failure(&app, &sid, err, "execute");
    let history = app.list_history(100).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(&history[1..], before);
    assert_eq!(history[0].kind, "read");
    assert_eq!(history[0].sql, SQL);
    assert_eq!(history[0].outcome, "failed");
    assert!(app.next_batch(&sid, &token).is_err());
    assert_eq!(app.list_history(100).unwrap(), history);
    app.close_session(&sid).unwrap();
    assert!(fs::read(&bad).unwrap() == damaged);

    let sid = connect(&app, &good);
    assert_eq!(app.list_history(100).unwrap(), history);
    assert_labels(&app.browse_page(&sid, page(0)).unwrap().rows, 1, 100);
    let last = app.browse_page(&sid, page(1)).unwrap();
    assert!(!last.truncated);
    assert_labels(&last.rows, 101, 180);
    let batch = app.start_query(&sid, SQL).unwrap();
    assert_labels(&batch.rows, 1, 100);
    let last = app.next_batch(&sid, &batch.next_token.unwrap()).unwrap();
    assert!(last.next_token.is_none() && !last.truncated);
    assert_labels(&last.rows, 101, 180);
    let recovered = app.list_history(100).unwrap();
    assert_eq!(recovered.len(), 5);
    assert_eq!(&recovered[3..], history);
    assert_eq!(recovered[0].sql, SQL);
    assert!(recovered[..3].iter().all(|row| row.outcome == "succeeded"));
    app.close_session(&sid).unwrap();
    assert!(fs::read(&good).unwrap() == original);
}

#[test]
fn damaged_export_never_publishes_partial_rows_and_a_healthy_retry_succeeds() {
    for format in [ExportFormat::Csv, ExportFormat::Ndjson] {
        let dir = tempfile::tempdir().unwrap();
        let good = healthy(dir.path());
        let original = fs::read(&good).unwrap();
        let bad = dir.path().join("damaged.sqlite");
        let damaged = late_damage(&original, &bad);
        let out = dir.path().join("exports");
        fs::create_dir(&out).unwrap();
        let target = out.join("output");
        let sibling = out.join("output.part");
        fs::write(&sibling, b"unrelated").unwrap();
        let picker = target.clone();
        let app = Db900App::with_hooks_and_meta_dir(
            Arc::new(move |_| Some(picker.clone())),
            Arc::new(|_| false),
            &dir.path().join("workspace"),
        );
        let sid = connect(&app, &bad);
        for exists in [false, true] {
            if exists {
                fs::write(&target, b"previous").unwrap();
            }
            let err = app.export_query(&sid, SQL, format).unwrap_err();
            assert_failure(&app, &sid, err, "iterate");
            if exists {
                assert_eq!(fs::read(&target).unwrap(), b"previous");
            } else {
                assert!(!target.try_exists().unwrap());
            }
            assert_eq!(fs::read(&sibling).unwrap(), b"unrelated");
            assert_eq!(fs::read_dir(&out).unwrap().count(), 1 + usize::from(exists));
            assert!(fs::read(&bad).unwrap() == damaged);
        }
        app.close_session(&sid).unwrap();
        let sid = connect(&app, &good);
        assert_eq!(fs::read(&target).unwrap(), b"previous");
        let ExportOutcome::Completed { summary } = app.export_query(&sid, SQL, format).unwrap()
        else {
            panic!("unexpected cancellation")
        };
        assert_eq!(
            app.supervisor_operation_state(&sid),
            Some(OperationState::Completed)
        );
        assert_eq!(summary.rows_written, 180);
        assert_eq!(summary.format, format);
        assert!(!summary.truncated);
        let output = fs::read_to_string(&target).unwrap();
        assert_eq!(summary.bytes_written, output.len() as u64);
        let expected: String = (1..=180)
            .map(|id| match format {
                ExportFormat::Csv => format!("{id:0100}\r\n"),
                ExportFormat::Ndjson => {
                    let row = [DbValue::Text(format!("{id:0100}"))];
                    serde_json::to_string(&row).unwrap() + "\n"
                }
            })
            .collect();
        assert!(output == expected, "recovered export differs from source");
        assert_eq!(fs::read(&sibling).unwrap(), b"unrelated");
        assert_eq!(fs::read_dir(&out).unwrap().count(), 2);
        assert!(app.list_history(100).unwrap().is_empty());
        app.close_session(&sid).unwrap();
        assert!(fs::read(&good).unwrap() == original);
    }
}
