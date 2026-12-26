//! Deterministic concurrency checks against the desktop core and real SQLite.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use db900db_connectors::DbValue;
use db900db_core::{OperationId, OperationLane, OperationState, SessionMode, SessionState};
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::{Connection, MAIN_DB};

#[allow(dead_code)]
#[path = "../src/app.rs"]
mod app;
use app::{BrowsePageRequest, Db900App, ExportFormat, ExportOutcome};

const DEADLINE: Duration = Duration::from_secs(10);
const LONG_QUERY: &str = "SELECT sum(a.id * b.id) FROM items a, items b";
const REQUEST_BUSY: &str = "A Browse or Export request is in progress";
const WRITE_BUSY: &str = "A reviewed write is in progress";
const INSERT: &str = "INSERT INTO items VALUES (1025)";

struct Pause {
    entered: Sender<()>,
    release: Receiver<()>,
}

thread_local! {
    static PAUSE: RefCell<Option<Pause>> = const { RefCell::new(None) };
}

fn pause_gate() -> (Pause, Receiver<()>, Sender<()>) {
    let (entered_tx, entered_rx) = channel();
    let (release_tx, release_rx) = channel();
    (
        Pause {
            entered: entered_tx,
            release: release_rx,
        },
        entered_rx,
        release_tx,
    )
}

fn pause_here() {
    PAUSE.with(|slot| {
        let pause = slot.borrow_mut().take();
        if let Some(pause) = pause {
            let _ = pause.entered.send(());
            let _ = pause.release.recv_timeout(DEADLINE);
        }
    });
}

fn with_pause<T>(pause: Pause, run: impl FnOnce() -> T) -> T {
    PAUSE.with(|slot| *slot.borrow_mut() = Some(pause));
    run()
}

fn install_sqlite_pause(app: &Db900App, session: &str, vm_steps: i32) {
    app.inspect_test_connection(session, |connection, _| {
        connection
            .progress_handler(
                vm_steps,
                Some(|| {
                    pause_here();
                    false
                }),
            )
            .expect("install SQLite progress handler");
    });
}

fn wait_for_lane(app: &Db900App, session: &str, lane: OperationLane) -> OperationId {
    let deadline = Instant::now() + DEADLINE;
    loop {
        if let Some(operation) = app.active_test_operation(session, lane) {
            return operation;
        }
        assert!(
            Instant::now() < deadline,
            "{lane:?} operation never registered"
        );
        thread::yield_now();
    }
}

fn fixture() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("concurrency.sqlite");
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE items(id INTEGER PRIMARY KEY);
             WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<1024)
             INSERT INTO items SELECT i FROM n;",
        )
        .unwrap();
    (dir, path)
}

fn assert_mode(app: &Db900App, session: &str, expected: SessionMode) {
    app.inspect_test_connection(session, |connection, mode| {
        assert_eq!(mode, expected);
        assert_eq!(
            connection.is_readonly(MAIN_DB).unwrap(),
            expected == SessionMode::ReadOnly,
        );
    });
}

fn browse_items(page: u64) -> BrowsePageRequest {
    BrowsePageRequest {
        object_name: "items".into(),
        filter_column: None,
        filter_value: None,
        sort_column: Some("id".into()),
        sort_direction: Some("asc".into()),
        page,
    }
}

fn assert_item_ids(rows: &[Vec<DbValue>], expected: std::ops::RangeInclusive<u32>) {
    let ids: Vec<_> = rows
        .iter()
        .map(|row| match row.as_slice() {
            [DbValue::Integer { digits, .. }] => digits.parse::<u32>().unwrap(),
            _ => panic!("expected an item id, got {row:?}"),
        })
        .collect();
    assert_eq!(ids, expected.collect::<Vec<_>>());
}

fn output_entries(dir: &Path) -> Vec<String> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    files
}

fn assert_csv_export(result: ExportOutcome, expected: std::ops::RangeInclusive<u32>, file: &Path) {
    let ExportOutcome::Completed { summary } = result else {
        panic!("expected a completed export");
    };
    let rows = u64::try_from(expected.clone().count()).unwrap();
    let content: String = expected.map(|id| format!("{id}\r\n")).collect();
    assert_eq!(fs::read(file).unwrap(), content.as_bytes());
    assert_eq!(summary.rows_written, rows);
    assert_eq!(summary.bytes_written, content.len() as u64);
    assert!(!summary.truncated);
}

fn open_session(app: &Db900App, path: &Path) -> String {
    app.connect_sqlite(path.to_str().unwrap())
        .unwrap()
        .session_id
}

fn assert_synchronous_commands_busy(app: &Db900App, session: &str, expected: &str) {
    let calls = [
        app.with_synchronous_connection(session, || app.discover(session))
            .map(|_| ()),
        app.with_synchronous_connection(session, || app.describe_object(session, "items"))
            .map(|_| ()),
        app.with_synchronous_connection(session, || app.request_change_session(session))
            .map(|_| ()),
        app.with_synchronous_connection(session, || app.leave_change_session(session))
            .map(|_| ()),
    ];
    for result in calls {
        let error = result.unwrap_err().to_string();
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn cancel_ahead_of_dispatch_is_bounded_and_matches_only_that_session_and_request() {
    let (_dir, path) = fixture();
    let app = Db900App::with_hooks(
        Arc::new(|_| panic!("early cancellation must precede the save picker")),
        Arc::new(|_| true),
    );
    let session = open_session(&app, &path);
    let other = open_session(&app, &path);

    // Cancel can reach the core before Tauri polls the corresponding command.
    for id in 2..=9 {
        app.cancel_request(&session, id).unwrap();
    }
    app.cancel_request(&session, 2).unwrap();
    let full = app.cancel_request(&session, 10).unwrap_err();
    assert!(full
        .to_string()
        .contains("too many pending cancellation requests"));

    let first = app
        .prepare_browse_page(&session, browse_items(0), 1)
        .unwrap();
    assert_item_ids(&app.run_browse_page(first).unwrap().rows, 1..=100);
    let unrelated = app.prepare_browse_page(&other, browse_items(0), 2).unwrap();
    assert_item_ids(&app.run_browse_page(unrelated).unwrap().rows, 1..=100);

    let page = app
        .prepare_browse_page(&session, browse_items(1), 2)
        .err()
        .unwrap();
    let export = app
        .prepare_export_query(&session, LONG_QUERY.into(), ExportFormat::Csv, 3)
        .err()
        .unwrap();
    for error in [page, export] {
        assert_eq!(
            error.to_string(),
            "operation cancelled before SQLite execution"
        );
    }
    assert!(app
        .prepare_browse_page(&session, browse_items(1), 3)
        .is_err());
    app.cancel_request(&session, 10).unwrap(); // Consumed IDs freed capacity.
    let retry = app
        .prepare_browse_page(&session, browse_items(1), 11)
        .unwrap();
    assert_item_ids(&app.run_browse_page(retry).unwrap().rows, 101..=200);
}

#[test]
fn browse_checks_column_name_bytes_before_reserving_a_worker() {
    let (_dir, path) = fixture();
    let name = "é".repeat(128); // Exactly 256 UTF-8 bytes.
    Connection::open(&path)
        .unwrap()
        .execute_batch(&format!(
            r#"ALTER TABLE items RENAME COLUMN id TO "{name}""#
        ))
        .unwrap();
    let mut app = Db900App::new();
    app.set_test_concurrency_cap(1);
    let session = open_session(&app, &path);
    let valid = BrowsePageRequest {
        filter_column: Some(name.clone()),
        filter_value: Some("42".into()),
        sort_column: Some(name.clone()),
        ..browse_items(0)
    };
    let mut filter = valid.clone();
    filter.filter_column = Some(format!("{name}x"));
    let mut sort = valid.clone();
    sort.sort_column = Some(format!("{name}x"));
    for (id, request) in [(1, filter), (2, sort)] {
        let error = app
            .prepare_browse_page(&session, request, id)
            .err()
            .unwrap();
        assert_eq!(
            error.to_string(),
            "browse refused: column name exceeds the name ceiling"
        );
        assert_eq!(app.supervisor_operation_state(&session), None);
    }
    let retry = app.prepare_browse_page(&session, valid, 3).unwrap();
    assert_item_ids(&app.run_browse_page(retry).unwrap().rows, 42..=42);
}

#[test]
fn clearing_activity_during_queued_or_running_browse_keeps_the_page_and_forgets_its_sql() {
    let (dir, path) = fixture();
    let app = Db900App::with_meta_dir(&dir.path().join("metadata"));
    let session = open_session(&app, &path);
    install_sqlite_pause(&app, &session, 250);
    let initial = app
        .browse_page_for_request(&session, browse_items(0), 1)
        .unwrap();
    assert_item_ids(&initial.rows, 1..=100);
    let sql = app.list_history(10).unwrap()[0].sql.clone();

    for (id, running) in [(2, false), (4, true)] {
        let page = app
            .prepare_browse_page(&session, browse_items(1), id)
            .unwrap();
        let delivered = if running {
            let (pause, entered, release) = pause_gate();
            thread::scope(|scope| {
                let worker = scope.spawn(|| with_pause(pause, || app.run_browse_page(page)));
                entered
                    .recv_timeout(DEADLINE)
                    .expect("Browse entered SQLite");
                app.clear_history().unwrap();
                release.send(()).unwrap();
                worker.join().unwrap().unwrap()
            })
        } else {
            app.clear_history().unwrap();
            app.run_browse_page(page).unwrap()
        };
        assert_item_ids(&delivered.rows, 101..=200);
        assert_eq!(
            app.supervisor_operation_state(&session),
            Some(OperationState::Completed)
        );
        assert!(app.list_history(10).unwrap().is_empty());

        let retry = app
            .browse_page_for_request(&session, browse_items(1), id + 1)
            .unwrap();
        assert_item_ids(&retry.rows, 101..=200);
        let history = app.list_history(10).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].sql, sql);
        assert_eq!(history[0].outcome, "succeeded");
    }
}

#[test]
fn queued_browse_and_export_cancel_before_sqlite_or_the_picker_and_leave_sessions_reusable() {
    let (dir, path) = fixture();
    let mut app = Db900App::with_hooks_and_meta_dir(
        Arc::new(|_| panic!("cancelled export opened the save picker")),
        Arc::new(|_| true),
        &dir.path().join("metadata"),
    );
    app.set_test_concurrency_cap(2);
    let browsing = open_session(&app, &path);
    let exporting = open_session(&app, &path);
    let steps = Arc::new(AtomicUsize::new(0));
    for session in [&browsing, &exporting] {
        let counter = Arc::clone(&steps);
        app.inspect_test_connection(session, |connection, _| {
            connection
                .progress_handler(
                    1,
                    Some(move || {
                        counter.fetch_add(1, Ordering::Relaxed);
                        false
                    }),
                )
                .unwrap();
        });
    }

    let page = app
        .prepare_browse_page(&browsing, browse_items(1), 1)
        .unwrap();
    // A second job must fail on the same connection and return its slot.
    let busy = app
        .prepare_export_query(&browsing, LONG_QUERY.into(), ExportFormat::Csv, 2)
        .err()
        .unwrap();
    assert!(busy
        .to_string()
        .contains("another operation is already running"));
    let export = app
        .prepare_export_query(&exporting, LONG_QUERY.into(), ExportFormat::Csv, 1)
        .unwrap();
    for session in [&browsing, &exporting] {
        assert_synchronous_commands_busy(&app, session, REQUEST_BUSY);
        app.cancel_matching(session, Some(1)).unwrap();
        assert_eq!(
            app.supervisor_operation_state(session),
            Some(OperationState::Running)
        );
    }

    app.cancel_request(&browsing, 1).unwrap();
    assert_eq!(
        app.supervisor_operation_state(&browsing),
        Some(OperationState::CancelRequested)
    );
    assert_eq!(
        app.supervisor_operation_state(&exporting),
        Some(OperationState::Running)
    );
    app.cancel_request(&exporting, 1).unwrap();
    assert_eq!(
        app.supervisor_operation_state(&exporting),
        Some(OperationState::CancelRequested)
    );

    let stopped_page = app.run_browse_page(page).unwrap_err();
    let stopped_export = app.run_export_query(export).unwrap_err();
    for error in [stopped_page, stopped_export] {
        assert_eq!(
            error.to_string(),
            "operation cancelled before SQLite execution"
        );
    }
    assert_eq!(steps.load(Ordering::Relaxed), 0);
    assert!(app.list_history(10).unwrap().is_empty());
    for session in [&browsing, &exporting] {
        assert_eq!(
            app.supervisor_operation_state(session),
            Some(OperationState::Canceled)
        );
        let schema = app
            .with_synchronous_connection(session, || app.discover(session))
            .unwrap();
        assert_eq!(schema.objects[0].name, "items");
        let before = steps.load(Ordering::Relaxed);
        let retry = app
            .prepare_browse_page(session, browse_items(1), 3)
            .unwrap();
        assert_item_ids(&app.run_browse_page(retry).unwrap().rows, 101..=200);
        assert!(steps.load(Ordering::Relaxed) > before);
    }
}

#[test]
fn closing_a_session_keeps_its_shared_worker_slot_until_the_job_runs_or_drops() {
    let (_dir, path) = fixture();
    let mut app = Db900App::with_hooks(
        Arc::new(|_| panic!("closed or refused export opened the save picker")),
        Arc::new(|_| true),
    );
    app.set_test_concurrency_cap(1);
    let browsing = open_session(&app, &path);
    let exporting = open_session(&app, &path);
    let previewing = open_session(&app, &path);
    let page = app
        .prepare_browse_page(&browsing, browse_items(0), 1)
        .unwrap();
    let operation = wait_for_lane(&app, &browsing, OperationLane::Interactive);
    app.close_session(&browsing).unwrap();
    // Closing releases the supervisor lane. Only the shared worker budget
    // can still keep an unrelated session from dispatching another job.
    let busy = app
        .prepare_export_query(&exporting, LONG_QUERY.into(), ExportFormat::Csv, 1)
        .err()
        .unwrap();
    assert!(busy.to_string().contains("shared worker limit"));
    assert!(app.run_browse_page(page).is_err());
    assert_eq!(
        app.test_operation_state(operation),
        Some(OperationState::Unknown)
    );

    let export = app
        .prepare_export_query(&exporting, LONG_QUERY.into(), ExportFormat::Csv, 2)
        .unwrap();
    app.close_session(&exporting).unwrap();
    let busy = app
        .prepare_start_preview(&previewing, LONG_QUERY.into(), None)
        .err()
        .unwrap();
    assert!(busy.to_string().contains("preview worker limit"));
    assert!(app.run_export_query(export).is_err());

    let dropped = app
        .prepare_export_query(&previewing, LONG_QUERY.into(), ExportFormat::Csv, 1)
        .unwrap();
    drop(dropped);
    assert_eq!(
        app.supervisor_operation_state(&previewing),
        Some(OperationState::Unknown)
    );
    let dropped = app
        .prepare_browse_page(&previewing, browse_items(0), 2)
        .unwrap();
    drop(dropped);
    assert_eq!(
        app.supervisor_operation_state(&previewing),
        Some(OperationState::Unknown)
    );
    let preview = app
        .start_query(&previewing, "SELECT id FROM items ORDER BY id")
        .unwrap();
    assert_item_ids(&preview.rows, 1..=100);
}

#[test]
fn request_ids_are_session_scoped_and_never_reused_after_refusal() {
    let (_dir, path) = fixture();
    let app = Db900App::with_hooks(
        Arc::new(|_| panic!("stale or invalid export reached the picker")),
        Arc::new(|_| true),
    );
    let connect = || {
        app.connect_sqlite(path.to_str().unwrap())
            .unwrap()
            .session_id
    };
    let session = connect();
    let other = connect();
    for invalid in [0, 1 << 53, u64::MAX] {
        assert!(app.cancel_request(&session, invalid).is_err());
        assert!(app
            .browse_page_for_request(&session, browse_items(0), invalid)
            .is_err());
    }
    // A refused export still consumes its ID, including across command kinds.
    assert!(app
        .export_query_for_request(&session, INSERT, ExportFormat::Csv, 2)
        .is_err());
    for stale in [1, 2] {
        assert!(app
            .browse_page_for_request(&session, browse_items(0), stale)
            .is_err());
    }
    assert!(app
        .export_query_for_request(&session, "SELECT 1", ExportFormat::Csv, 2)
        .is_err());

    let other_page = app
        .browse_page_for_request(&other, browse_items(0), 3)
        .unwrap();
    assert_item_ids(&other_page.rows, 1..=100);
    install_sqlite_pause(&app, &session, 250);
    let page = app
        .prepare_browse_page(&session, browse_items(1), 3)
        .unwrap();
    let (pause, entered, release) = pause_gate();
    thread::scope(|scope| {
        let read = scope.spawn(|| with_pause(pause, || app.run_browse_page(page)));
        entered.recv_timeout(DEADLINE).expect("page entered SQLite");
        assert_synchronous_commands_busy(&app, &session, REQUEST_BUSY);
        let operation = wait_for_lane(&app, &session, OperationLane::Interactive);
        app.cancel_request(&other, 3).unwrap();
        assert_eq!(
            app.test_operation_state(operation),
            Some(OperationState::Running)
        );
        app.cancel_request(&session, 3).unwrap();
        release.send(()).unwrap();
        let error = read.join().unwrap().unwrap_err().to_string();
        assert!(error.ends_with("[sqlite.interrupt]"), "{error}");
        assert_eq!(
            app.test_operation_state(operation),
            Some(OperationState::Canceled)
        );
    });
    let retry = app
        .browse_page_for_request(&session, browse_items(1), 4)
        .unwrap();
    assert_item_ids(&retry.rows, 101..=200);
}

#[test]
fn delayed_browse_cancel_cannot_interrupt_a_new_page_or_query_preview() {
    let (_dir, path) = fixture();
    let app = Db900App::new();
    let session = app
        .connect_sqlite(path.to_str().unwrap())
        .unwrap()
        .session_id;
    let original = fs::read(&path).unwrap();
    let first = app
        .browse_page_for_request(&session, browse_items(0), 1)
        .unwrap();
    assert_item_ids(&first.rows, 1..=100);
    assert_eq!(
        app.supervisor_operation_state(&session),
        Some(OperationState::Completed)
    );

    install_sqlite_pause(&app, &session, 250);
    let (pause, entered, release) = pause_gate();
    thread::scope(|scope| {
        let next = scope.spawn(|| {
            with_pause(pause, || {
                app.browse_page_for_request(&session, browse_items(1), 2)
            })
        });
        entered
            .recv_timeout(DEADLINE)
            .expect("next page entered SQLite");
        let operation = wait_for_lane(&app, &session, OperationLane::Interactive);
        app.cancel_request(&session, 1).unwrap();
        app.cancel_matching(&session, Some(2)).unwrap();
        assert_eq!(
            app.test_operation_state(operation),
            Some(OperationState::Running)
        );
        release.send(()).unwrap();
        let page = next.join().unwrap().unwrap();
        assert_item_ids(&page.rows, 101..=200);
        assert_eq!(
            app.test_operation_state(operation),
            Some(OperationState::Completed)
        );
    });

    app.review_statement_with_preview(&session, LONG_QUERY, Some(2))
        .unwrap();
    let (pause, entered, release) = pause_gate();
    thread::scope(|scope| {
        let preview =
            scope.spawn(|| with_pause(pause, || app.start_preview(&session, LONG_QUERY, Some(2))));
        entered
            .recv_timeout(DEADLINE)
            .expect("preview entered SQLite");
        let operation = wait_for_lane(&app, &session, OperationLane::Interactive);
        app.cancel_request(&session, 2).unwrap();
        assert_eq!(
            app.test_operation_state(operation),
            Some(OperationState::Running)
        );
        app.cancel_matching(&session, Some(2)).unwrap();
        release.send(()).unwrap();
        let error = preview.join().unwrap().unwrap_err().to_string();
        assert!(error.ends_with("[sqlite.interrupt]"), "{error}");
        assert_eq!(
            app.test_operation_state(operation),
            Some(OperationState::Canceled)
        );
    });

    let last = app
        .browse_page_for_request(&session, browse_items(2), 3)
        .unwrap();
    assert_item_ids(&last.rows, 201..=300);
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn csv_export_only_stops_for_matching_cancel_and_preserves_output() {
    let (dir, path) = fixture();
    let output = dir.path().join("exports");
    fs::create_dir(&output).unwrap();
    let target = output.join("result.csv");
    let sibling = output.join("unrelated.csv");
    fs::write(&sibling, b"unrelated\r\n").unwrap();
    let chosen = target.clone();
    let app = Db900App::with_hooks(Arc::new(move |_| Some(chosen.clone())), Arc::new(|_| true));
    let session = app
        .connect_sqlite(path.to_str().unwrap())
        .unwrap()
        .session_id;
    let original = fs::read(&path).unwrap();
    let first = app
        .export_query_for_request(
            &session,
            "SELECT id FROM items WHERE id = 1",
            ExportFormat::Csv,
            1,
        )
        .unwrap();
    assert_csv_export(first, 1..=1, &target);
    assert_eq!(
        app.supervisor_operation_state(&session),
        Some(OperationState::Completed)
    );
    let before = output_entries(&output);
    assert_eq!(before, ["result.csv", "unrelated.csv"]);
    let page = app
        .browse_page_for_request(&session, browse_items(0), 2)
        .unwrap();
    assert_item_ids(&page.rows, 1..=100);

    let sql = "SELECT id FROM items WHERE id > 1 ORDER BY id";
    install_sqlite_pause(&app, &session, 250);
    for (request_id, matching) in [(3, true), (4, false)] {
        let export = app
            .prepare_export_query(&session, sql.into(), ExportFormat::Csv, request_id)
            .unwrap();
        let (pause, entered, release) = pause_gate();
        thread::scope(|scope| {
            let next = scope.spawn(|| with_pause(pause, || app.run_export_query(export)));
            entered
                .recv_timeout(DEADLINE)
                .expect("new export entered SQLite");
            assert_synchronous_commands_busy(&app, &session, REQUEST_BUSY);
            let operation = wait_for_lane(&app, &session, OperationLane::Interactive);
            let during = output_entries(&output);
            assert_eq!(during.len(), before.len() + 1);
            assert!(before.iter().all(|name| during.contains(name)));
            assert_eq!(fs::read(&target).unwrap(), b"1\r\n");
            assert_eq!(fs::read(&sibling).unwrap(), b"unrelated\r\n");

            if matching {
                app.cancel_request(&session, request_id).unwrap();
                assert_eq!(
                    app.test_operation_state(operation),
                    Some(OperationState::CancelRequested)
                );
            } else {
                app.cancel_request(&session, 1).unwrap(); // Earlier export.
                app.cancel_request(&session, 2).unwrap(); // Earlier Browse.
                app.cancel_request(&session, 3).unwrap(); // Earlier matching cancellation.
                assert_eq!(
                    app.test_operation_state(operation),
                    Some(OperationState::Running)
                );
            }
            release.send(()).unwrap();

            let result = next.join().unwrap();
            if matching {
                let error = result.unwrap_err().to_string();
                assert!(error.ends_with("[sqlite.interrupt]"), "{error}");
                assert_eq!(
                    app.test_operation_state(operation),
                    Some(OperationState::Canceled)
                );
                assert_eq!(fs::read(&target).unwrap(), b"1\r\n");
            } else {
                assert_csv_export(result.unwrap(), 2..=1024, &target);
                assert_eq!(
                    app.test_operation_state(operation),
                    Some(OperationState::Completed)
                );
            }
        });
        assert_eq!(output_entries(&output), before);
        assert_eq!(fs::read(&sibling).unwrap(), b"unrelated\r\n");
        assert_eq!(fs::read(&path).unwrap(), original);
    }
}

#[test]
fn matching_cancel_during_save_prevents_output_even_if_a_path_is_chosen() {
    let (dir, path) = fixture();
    let output = dir.path().join("exports");
    fs::create_dir(&output).unwrap();
    let target = output.join("result.csv");
    let sibling = output.join("unrelated.csv");
    fs::write(&target, b"prior\r\n").unwrap();
    fs::write(&sibling, b"unrelated\r\n").unwrap();
    let chosen = target.clone();
    let prompts = Arc::new(AtomicUsize::new(0));
    let calls = Arc::clone(&prompts);
    let app = Db900App::with_hooks(
        Arc::new(move |_| {
            pause_here();
            let call = calls.fetch_add(1, Ordering::Relaxed);
            (call != 1).then(|| chosen.clone())
        }),
        Arc::new(|_| true),
    );
    let session = app
        .connect_sqlite(path.to_str().unwrap())
        .unwrap()
        .session_id;
    let original_db = fs::read(&path).unwrap();
    let original_output = output_entries(&output);
    assert_eq!(original_output, ["result.csv", "unrelated.csv"]);
    let sql = "SELECT id FROM items WHERE id BETWEEN 2 AND 3 ORDER BY id";
    let assert_preserved = || {
        assert_eq!(output_entries(&output), original_output);
        assert_eq!(fs::read(&target).unwrap(), b"prior\r\n");
        assert_eq!(fs::read(&sibling).unwrap(), b"unrelated\r\n");
        assert_eq!(fs::read(&path).unwrap(), original_db);
    };

    let (pause, entered, release) = pause_gate();
    thread::scope(|scope| {
        let export = scope.spawn(|| {
            with_pause(pause, || {
                app.export_query_for_request(&session, sql, ExportFormat::Csv, 1)
            })
        });
        entered.recv_timeout(DEADLINE).expect("save picker opened");
        let operation = wait_for_lane(&app, &session, OperationLane::Interactive);
        assert_preserved();
        app.cancel_request(&session, 1).unwrap();
        assert_eq!(
            app.test_operation_state(operation),
            Some(OperationState::CancelRequested)
        );
        assert_preserved();
        release.send(()).unwrap();
        let error = export.join().unwrap().unwrap_err().to_string();
        assert!(error.contains("cancelled"), "{error}");
        assert_eq!(
            app.test_operation_state(operation),
            Some(OperationState::Canceled)
        );
    });
    assert_preserved();

    let dismissed = app
        .export_query_for_request(&session, sql, ExportFormat::Csv, 2)
        .unwrap();
    assert!(matches!(dismissed, ExportOutcome::Cancelled));
    assert_eq!(
        app.supervisor_operation_state(&session),
        Some(OperationState::Canceled)
    );
    assert_preserved();

    let completed = app
        .export_query_for_request(&session, sql, ExportFormat::Csv, 3)
        .unwrap();
    assert_csv_export(completed, 2..=3, &target);
    assert_eq!(prompts.load(Ordering::Relaxed), 3);
    assert_eq!(output_entries(&output), original_output);
    assert_eq!(fs::read(&sibling).unwrap(), b"unrelated\r\n");
    assert_eq!(fs::read(&path).unwrap(), original_db);
}

fn assert_fixture_ids(connection: &Connection, last: i64) {
    // The integer primary key is unique, so these bounds and count prove the exact set.
    let ids: (i64, i64, i64) = connection
        .query_row("SELECT min(id), max(id), count(*) FROM items", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap();
    assert_eq!(ids, (1, last, last));
}

fn review_write(app: &Db900App, session: &str, sql: &str) -> String {
    app.review_statement(session, sql)
        .unwrap()
        .review_id
        .unwrap()
}

fn assert_review_spent(app: &Db900App, session: &str, sql: &str, review: &str, id: u64) {
    let error = app
        .prepare_mutation(session, sql.into(), sql, None, review, id)
        .err()
        .expect("an old review authorized another write");
    assert!(
        error.to_string().contains("review this statement again"),
        "{error}"
    );
}

#[test]
fn cancel_before_dispatch_in_queue_or_in_confirmation_spends_the_review_without_writing() {
    let (dir, path) = fixture();
    let prompts = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&prompts);
    let mut app = Db900App::with_hooks_and_meta_dir(
        Arc::new(|_| None),
        Arc::new(move |dialog| {
            if matches!(dialog, app::Confirmation::Mutation { .. }) {
                observed.fetch_add(1, Ordering::Relaxed);
                pause_here();
            }
            true
        }),
        &dir.path().join("metadata"),
    );
    // The competing request must reach the session lane, even on one CPU.
    app.set_test_concurrency_cap(2);
    let session = open_session(&app, &path);
    app.request_change_session(&session).unwrap();
    let before = fs::read(&path).unwrap();
    let prepare =
        |review: &str, id| app.prepare_mutation(&session, INSERT.into(), INSERT, None, review, id);
    let stopped = "operation cancelled before SQLite execution";

    let early = review_write(&app, &session, INSERT);
    app.cancel_request(&session, 1).unwrap();
    assert_eq!(prepare(&early, 1).err().unwrap().to_string(), stopped);
    assert_review_spent(&app, &session, INSERT, &early, 2);

    let pending = review_write(&app, &session, INSERT);
    let queued = prepare(&pending, 3).unwrap();
    assert_synchronous_commands_busy(&app, &session, WRITE_BUSY);
    // A competing request must not steal ownership of Cancel.
    let busy = app
        .prepare_browse_page(&session, browse_items(0), 4)
        .err()
        .unwrap();
    assert!(busy
        .to_string()
        .contains("another operation is already running"));
    app.cancel_request(&session, 4).unwrap();
    app.cancel_matching(&session, Some(3)).unwrap();
    assert_eq!(
        app.supervisor_operation_state(&session),
        Some(OperationState::Running)
    );
    app.cancel_request(&session, 3).unwrap();
    assert_eq!(app.run_mutation(queued).unwrap_err().to_string(), stopped);
    assert_eq!(
        app.supervisor_operation_state(&session),
        Some(OperationState::Canceled)
    );
    assert_review_spent(&app, &session, INSERT, &pending, 5);
    assert_eq!(prompts.load(Ordering::Relaxed), 0);

    let current = review_write(&app, &session, INSERT);
    let job = prepare(&current, 6).unwrap();
    let (pause, entered, release) = pause_gate();
    thread::scope(|scope| {
        let worker = scope.spawn(|| with_pause(pause, || app.run_mutation(job)));
        entered.recv_timeout(DEADLINE).expect("native confirmation");
        app.cancel_request(&session, 6).unwrap();
        release.send(()).unwrap();
        assert_eq!(worker.join().unwrap().unwrap_err().to_string(), stopped);
    });
    assert_eq!(
        app.supervisor_operation_state(&session),
        Some(OperationState::Canceled)
    );
    assert_review_spent(&app, &session, INSERT, &current, 7);
    assert_eq!(prompts.load(Ordering::Relaxed), 1);
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(app.list_history(10).unwrap().is_empty());

    let fresh = review_write(&app, &session, INSERT);
    let retry = prepare(&fresh, 8).unwrap();
    app.cancel_request(&session, 6).unwrap();
    // Clearing Activity after dispatch must also apply to a queued write.
    app.clear_history().unwrap();
    assert_eq!(app.run_mutation(retry).unwrap().rows_affected, 1);
    assert_eq!(prompts.load(Ordering::Relaxed), 2);
    assert_fixture_ids(&Connection::open(&path).unwrap(), 1025);
    assert!(app.list_history(10).unwrap().is_empty());
}

#[test]
fn queued_writes_share_the_worker_limit_and_cannot_run_after_close() {
    let (_dir, path) = fixture();
    let mut app = Db900App::with_hooks(
        Arc::new(|_| None),
        Arc::new(|dialog| {
            assert!(matches!(dialog, app::Confirmation::Elevation { .. }));
            true
        }),
    );
    app.set_test_concurrency_cap(1);
    let session = open_session(&app, &path);
    let other = open_session(&app, &path);
    app.request_change_session(&session).unwrap();
    let before = fs::read(&path).unwrap();
    let prepare =
        |review: &str, id| app.prepare_mutation(&session, INSERT.into(), INSERT, None, review, id);

    let page = app.prepare_browse_page(&other, browse_items(0), 1).unwrap();
    let refused = review_write(&app, &session, INSERT);
    let error = prepare(&refused, 1).err().unwrap();
    assert!(error.to_string().contains("worker limit"), "{error}");
    drop(page);
    assert_review_spent(&app, &session, INSERT, &refused, 2);

    let dropped = review_write(&app, &session, INSERT);
    drop(prepare(&dropped, 3).unwrap());
    assert_eq!(
        app.supervisor_operation_state(&session),
        Some(OperationState::Unknown)
    );
    assert_review_spent(&app, &session, INSERT, &dropped, 4);

    let blocked = review_write(&app, &session, INSERT);
    app.with_synchronous_connection(&session, || {
        let error = prepare(&blocked, 5).err().unwrap();
        assert!(
            error.to_string().contains("schema or session mode command"),
            "{error}"
        );
        Ok(())
    })
    .unwrap();
    assert_review_spent(&app, &session, INSERT, &blocked, 6);

    let queued = prepare(&review_write(&app, &session, INSERT), 7).unwrap();
    app.close_session(&session).unwrap();
    // Closing retires the supervisor lane, but the worker still occupies a slot.
    let busy = app
        .prepare_browse_page(&other, browse_items(0), 2)
        .err()
        .unwrap();
    assert!(busy.to_string().contains("shared worker limit"));
    assert!(app.run_mutation(queued).is_err());
    assert_eq!(fs::read(&path).unwrap(), before);
    let page = app.prepare_browse_page(&other, browse_items(0), 3).unwrap();
    assert_item_ids(&app.run_browse_page(page).unwrap().rows, 1..=100);
}

#[test]
fn cancel_during_sqlite_write_preserves_interrupt_busy_and_committed_outcomes() {
    enum Stage {
        FirstInsert,
        LockConflict,
        Committed,
    }
    const SQL: &str = "INSERT INTO items SELECT id + 1024 FROM items";
    for stage in [Stage::FirstInsert, Stage::LockConflict, Stage::Committed] {
        let (dir, path) = fixture();
        let peer = Connection::open(&path).unwrap();
        let mode: String = peer
            .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
        let app = Db900App::with_hooks_and_meta_dir(
            Arc::new(|_| None),
            Arc::new(|_| true),
            &dir.path().join("metadata"),
        );
        let session = open_session(&app, &path);
        app.request_change_session(&session).unwrap();
        let review = review_write(&app, &session, SQL);
        let job = app
            .prepare_mutation(&session, SQL.into(), SQL, None, &review, 2)
            .unwrap();
        // Synchronize at real SQLite boundaries, without timing the worker.
        app.inspect_test_connection(&session, |conn, _| match stage {
            Stage::FirstInsert => conn
                .update_hook(Some(|_, _: &str, table: &str, id| {
                    if table == "items" && id == 1025 {
                        pause_here();
                    }
                }))
                .unwrap(),
            Stage::LockConflict => {
                peer.execute_batch("BEGIN IMMEDIATE").unwrap();
                conn.busy_handler(Some(|_| {
                    pause_here();
                    false
                }))
                .unwrap();
            }
            Stage::Committed => conn
                .wal_hook(Some(|_: &mut rusqlite::hooks::Wal, _| {
                    pause_here();
                    Ok(())
                }))
                .unwrap(),
        });
        let (pause, entered, release) = pause_gate();
        let result = thread::scope(|scope| {
            let worker = scope.spawn(|| with_pause(pause, || app.run_mutation(job)));
            entered.recv_timeout(DEADLINE).expect("SQLite write hook");
            if matches!(stage, Stage::Committed) {
                assert_fixture_ids(&peer, 2048);
            }
            let op = wait_for_lane(&app, &session, OperationLane::Interactive);
            assert_synchronous_commands_busy(&app, &session, WRITE_BUSY);
            app.cancel_request(&session, 1).unwrap();
            assert_eq!(app.test_operation_state(op), Some(OperationState::Running));
            app.cancel_request(&session, 2).unwrap();
            assert_eq!(
                app.test_operation_state(op),
                Some(OperationState::CancelRequested)
            );
            release.send(()).unwrap();
            worker.join().unwrap()
        });
        let (state, outcome, expected) = match stage {
            Stage::FirstInsert => {
                let error = result.unwrap_err().to_string();
                assert!(error.ends_with("[sqlite.interrupt]"), "{error}");
                (OperationState::Canceled, "cancelled", 1024)
            }
            Stage::LockConflict => {
                peer.execute_batch("ROLLBACK").unwrap();
                let error = result.unwrap_err().to_string();
                assert!(error.ends_with("[sqlite.locked]"), "{error}");
                (OperationState::Unknown, "failed", 1024)
            }
            Stage::Committed => {
                assert_eq!(result.unwrap().rows_affected, 1024);
                (OperationState::Completed, "succeeded", 2048)
            }
        };
        assert_eq!(app.supervisor_operation_state(&session), Some(state));
        let history = app.list_history(10).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].sql, SQL);
        assert_eq!(history[0].kind, "data_write");
        assert_eq!(history[0].outcome, outcome);
        assert_review_spent(&app, &session, SQL, &review, 3);
        assert_fixture_ids(&peer, expected);
        if !matches!(stage, Stage::Committed) {
            let fresh = review_write(&app, &session, SQL);
            let retry = app
                .execute_mutation_for_request(&session, SQL, SQL, None, &fresh, 4)
                .unwrap();
            assert_eq!(retry.rows_affected, 1024);
            assert_fixture_ids(&peer, 2048);
            let history = app.list_history(10).unwrap();
            assert_eq!(history.len(), 2);
            assert_eq!(history[0].outcome, "succeeded");
            assert_eq!(history[1].outcome, outcome);
        }
    }
}

#[test]
fn reviewed_write_only_stops_for_matching_cancel_and_preserves_disk_and_history() {
    let (dir, path) = fixture();
    let app = Db900App::with_hooks_and_meta_dir(
        Arc::new(|_| None),
        Arc::new(|_| true),
        &dir.path().join("metadata"),
    );
    let session = open_session(&app, &path);
    app.request_change_session(&session).unwrap();
    let prior_review = review_write(&app, &session, INSERT);
    let prior = app
        .execute_mutation_for_request(&session, INSERT, INSERT, None, &prior_review, 1)
        .unwrap();
    assert_eq!(prior.rows_affected, 1);
    assert_eq!(
        app.supervisor_operation_state(&session),
        Some(OperationState::Completed)
    );
    let before = fs::read(&path).unwrap();

    app.inspect_test_connection(&session, |connection, _| {
        connection
            .authorizer(Some(|context: AuthContext<'_>| {
                if matches!(
                    context.action,
                    AuthAction::Insert {
                        table_name: "items"
                    }
                ) {
                    pause_here();
                }
                Authorization::Allow
            }))
            .unwrap();
    });
    let sql = "INSERT INTO items VALUES (1026)";
    let review = review_write(&app, &session, sql);
    let (pause, entered, release) = pause_gate();
    thread::scope(|scope| {
        let next = scope.spawn(|| {
            with_pause(pause, || {
                app.execute_mutation_for_request(&session, sql, sql, None, &review, 2)
            })
        });
        entered
            .recv_timeout(DEADLINE)
            .expect("SQLite began preparing the new write");
        let operation = wait_for_lane(&app, &session, OperationLane::Interactive);
        app.cancel_request(&session, 2).unwrap();
        assert_eq!(
            app.test_operation_state(operation),
            Some(OperationState::CancelRequested)
        );
        release.send(()).unwrap();
        let error = next.join().unwrap().unwrap_err().to_string();
        assert!(error.ends_with("[sqlite.cancelled_before_step]"), "{error}");
        assert_eq!(
            app.test_operation_state(operation),
            Some(OperationState::Canceled)
        );
    });

    assert_eq!(fs::read(&path).unwrap(), before);
    let history = app.list_history(10).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].sql, INSERT);
    assert_eq!(history[0].outcome, "succeeded");
    assert_review_spent(&app, &session, sql, &review, 3);
    let fresh = review_write(&app, &session, sql);
    let (pause, entered, release) = pause_gate();
    thread::scope(|scope| {
        let next = scope.spawn(|| {
            with_pause(pause, || {
                app.execute_mutation_for_request(&session, sql, sql, None, &fresh, 4)
            })
        });
        entered
            .recv_timeout(DEADLINE)
            .expect("SQLite began preparing the new write");
        let operation = wait_for_lane(&app, &session, OperationLane::Interactive);
        app.cancel_request(&session, 1).unwrap();
        app.cancel_request(&session, 2).unwrap();
        assert_eq!(
            app.test_operation_state(operation),
            Some(OperationState::Running)
        );
        release.send(()).unwrap();
        assert_eq!(next.join().unwrap().unwrap().rows_affected, 1);
        assert_eq!(
            app.test_operation_state(operation),
            Some(OperationState::Completed)
        );
    });
    let stored = Connection::open(&path).unwrap();
    let ids: String = stored
        .query_row(
            "SELECT group_concat(id) FROM (SELECT id FROM items WHERE id >= 1025 ORDER BY id)",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(ids, "1025,1026");
    let history = app.list_history(10).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].sql, sql);
    assert_eq!(history[0].outcome, "succeeded");
    assert_eq!(history[1].sql, INSERT);
}

#[test]
fn running_query_and_export_keep_cancel_ownership_across_metadata_and_mode_swaps() {
    let (dir, path) = fixture();
    let output = dir.path().join("exports");
    std::fs::create_dir(&output).unwrap();
    let target = output.join("cancelled.csv");
    let save_path = target.clone();
    let mut app = Db900App::with_hooks(
        Arc::new(move |_| Some(save_path.clone())),
        Arc::new(|_| true),
    );
    app.set_test_concurrency_cap(2);
    let session = app
        .connect_sqlite(path.to_str().unwrap())
        .unwrap()
        .session_id;
    let other = app
        .connect_sqlite(path.to_str().unwrap())
        .unwrap()
        .session_id;
    assert!(!app.request_change_session(&session).unwrap().read_only);

    for export in [false, true] {
        if export {
            assert!(app.leave_change_session(&session).unwrap().read_only);
        }
        let expected = if export {
            SessionMode::ReadOnly
        } else {
            SessionMode::WriteEnabled
        };
        assert_mode(&app, &session, expected);
        install_sqlite_pause(&app, &session, 1000);
        let (pause, entered, release) = pause_gate();
        thread::scope(|scope| {
            let read = scope.spawn(|| {
                with_pause(pause, || {
                    if export {
                        app.export_query(&session, LONG_QUERY, ExportFormat::Csv)
                            .map(|_| ())
                    } else {
                        app.start_query(&session, LONG_QUERY).map(|_| ())
                    }
                })
            });
            entered
                .recv_timeout(DEADLINE)
                .expect("statement entered SQLite");
            let interactive = wait_for_lane(&app, &session, OperationLane::Interactive);
            let metadata = scope.spawn(|| {
                if export {
                    assert_eq!(app.discover(&session).unwrap().objects[0].name, "items");
                } else {
                    assert_eq!(
                        app.describe_object(&session, "items").unwrap().columns[0].name,
                        "id"
                    );
                }
            });
            let schema = wait_for_lane(&app, &session, OperationLane::Metadata);

            app.cancel_operation(&other).unwrap();
            assert_eq!(
                app.test_operation_state(interactive),
                Some(OperationState::Running)
            );
            let (done_tx, done_rx) = channel();
            let (cancel_app, cancel_session) = (&app, &session);
            scope.spawn(move || {
                cancel_app.cancel_operation(cancel_session).unwrap();
                cancel_app.cancel_operation(cancel_session).unwrap();
                done_tx.send(()).unwrap();
            });
            done_rx
                .recv_timeout(DEADLINE)
                .expect("cancel must not wait for SQLite");
            assert_eq!(
                app.test_operation_state(interactive),
                Some(OperationState::CancelRequested)
            );
            assert_eq!(
                app.test_operation_state(schema),
                Some(OperationState::Running)
            );

            release.send(()).unwrap();
            assert!(read
                .join()
                .unwrap()
                .unwrap_err()
                .to_string()
                .contains("[sqlite.interrupt]"));
            metadata.join().unwrap();
            assert_eq!(
                app.test_operation_state(interactive),
                Some(OperationState::Canceled)
            );
            assert_eq!(
                app.test_operation_state(schema),
                Some(OperationState::Completed)
            );
        });
        assert_mode(&app, &session, expected);
        let first = app
            .start_query(&session, "SELECT id FROM items ORDER BY id")
            .unwrap();
        let second = app
            .next_batch(&session, first.next_token.as_deref().unwrap())
            .unwrap();
        assert_eq!(second.rows.len(), 100);
    }

    assert!(!target.exists());
    assert!(std::fs::read_dir(output).unwrap().next().is_none());
}

#[test]
fn synchronous_schema_and_mode_calls_refuse_queued_and_running_previews() {
    let (_dir, path) = fixture();
    let prompts = Arc::new(AtomicUsize::new(0));
    let native_prompts = Arc::clone(&prompts);
    let mut app = Db900App::with_hooks(
        Arc::new(|_| None),
        Arc::new(move |_| {
            native_prompts.fetch_add(1, Ordering::Relaxed);
            true
        }),
    );
    app.set_test_concurrency_cap(2);
    let session = app
        .connect_sqlite(path.to_str().unwrap())
        .unwrap()
        .session_id;
    let other = app
        .connect_sqlite(path.to_str().unwrap())
        .unwrap()
        .session_id;
    install_sqlite_pause(&app, &session, 1000);

    let assert_busy = || {
        assert_synchronous_commands_busy(&app, &session, "A query preview is in progress");
        assert_eq!(prompts.load(Ordering::Relaxed), 0);
        assert!(app
            .with_synchronous_connection(&other, || app.discover(&other))
            .is_ok());
    };

    let preview = app
        .prepare_start_preview(&session, LONG_QUERY.into(), None)
        .unwrap();
    assert_busy();
    let (pause, entered, release) = pause_gate();
    thread::scope(|scope| {
        let worker = scope.spawn(|| with_pause(pause, || app.run_preview(preview)));
        entered
            .recv_timeout(DEADLINE)
            .expect("preview entered SQLite");
        assert_busy();
        app.cancel_operation(&session).unwrap();
        release.send(()).unwrap();
        let error = worker.join().unwrap().unwrap_err().to_string();
        assert!(error.contains("[sqlite.interrupt]"), "{error}");
    });

    assert!(app
        .with_synchronous_connection(&session, || app.describe_object(&session, "items"))
        .is_ok());
    let elevated = app
        .with_synchronous_connection(&session, || app.request_change_session(&session))
        .unwrap();
    assert!(!elevated.read_only);
    assert_eq!(prompts.load(Ordering::Relaxed), 1);
    let demoted = app
        .with_synchronous_connection(&session, || app.leave_change_session(&session))
        .unwrap();
    assert!(demoted.read_only);
}

#[test]
fn synchronous_schema_reservation_ends_a_refused_continuation_once() {
    let (dir, path) = fixture();
    let app = Db900App::with_meta_dir(&dir.path().join("workspace"));
    let session = app
        .connect_sqlite(path.to_str().unwrap())
        .unwrap()
        .session_id;
    let sql = "SELECT id FROM items WHERE id <= 102 ORDER BY id";
    let first = app.start_query(&session, sql).unwrap();
    assert_eq!(first.rows.len(), 100);
    let token = first.next_token.unwrap();
    assert!(app.list_history(10).unwrap().is_empty());
    let (pause, entered, release) = pause_gate();
    thread::scope(|scope| {
        let schema = scope.spawn(|| {
            with_pause(pause, || {
                app.with_synchronous_connection(&session, || {
                    pause_here();
                    app.discover(&session)
                })
            })
        });
        entered
            .recv_timeout(DEADLINE)
            .expect("schema reserved the connection");
        for refusal in [
            app.prepare_browse_page(&session, browse_items(0), 1).err(),
            app.prepare_export_query(&session, LONG_QUERY.into(), ExportFormat::Csv, 2)
                .err(),
            app.prepare_next_batch(&session, &token).err(),
        ] {
            let error = refusal
                .expect("a worker bypassed the schema reservation")
                .to_string();
            assert!(
                error.contains("A schema or session mode command is in progress"),
                "{error}"
            );
        }
        release.send(()).unwrap();
        assert_eq!(schema.join().unwrap().unwrap().objects[0].name, "items");
    });
    let history = app.list_history(10).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].sql, sql);
    assert_eq!(history[0].outcome, "failed");
    assert!(app.next_batch(&session, &token).is_err());
    assert_eq!(app.list_history(10).unwrap().len(), 1);

    let fresh = app.start_query(&session, sql).unwrap().next_token.unwrap();
    assert_eq!(app.next_batch(&session, &fresh).unwrap().rows.len(), 2);
    let history = app.list_history(10).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].sql, sql);
    assert_eq!(history[0].outcome, "succeeded");
    assert_eq!(history[1].outcome, "failed");
}

#[test]
fn cancel_waiting_query_does_not_interrupt_metadata_using_sqlite() {
    let (_dir, path) = fixture();
    let connection = Connection::open(&path).unwrap();
    for index in 0..200 {
        connection
            .execute_batch(&format!("CREATE TABLE t{index}(id);"))
            .unwrap();
    }
    drop(connection);
    let mut app = Db900App::new();
    app.set_test_concurrency_cap(2);
    let session = app
        .connect_sqlite(path.to_str().unwrap())
        .unwrap()
        .session_id;
    install_sqlite_pause(&app, &session, 500);
    let (pause, entered, release) = pause_gate();

    thread::scope(|scope| {
        let metadata = scope.spawn(|| with_pause(pause, || app.discover(&session)));
        entered
            .recv_timeout(DEADLINE)
            .expect("metadata entered SQLite");
        let schema = wait_for_lane(&app, &session, OperationLane::Metadata);

        app.cancel_operation(&session).unwrap(); // No interactive target yet.
        let query = scope.spawn(|| app.execute_query(&session, "SELECT id FROM items"));
        let interactive = wait_for_lane(&app, &session, OperationLane::Interactive);
        app.cancel_operation(&session).unwrap();
        assert_eq!(
            app.test_operation_state(interactive),
            Some(OperationState::CancelRequested)
        );
        assert_eq!(
            app.test_operation_state(schema),
            Some(OperationState::Running)
        );

        release.send(()).unwrap();
        assert_eq!(metadata.join().unwrap().unwrap().objects.len(), 201);
        assert!(query
            .join()
            .unwrap()
            .unwrap_err()
            .to_string()
            .contains("cancelled before SQLite"));
        assert_eq!(
            app.test_operation_state(interactive),
            Some(OperationState::Canceled)
        );
        assert_eq!(
            app.test_operation_state(schema),
            Some(OperationState::Completed)
        );
    });
    assert_eq!(
        app.execute_query(&session, "SELECT 1").unwrap().rows.len(),
        1
    );
}

#[test]
fn close_interrupts_sqlite_and_prevents_queued_work_from_starting() {
    let (_dir, path) = fixture();
    let mut app = Db900App::with_hooks(Arc::new(|_| None), Arc::new(|_| true));
    app.set_test_concurrency_cap(2);
    let session = app
        .connect_sqlite(path.to_str().unwrap())
        .unwrap()
        .session_id;
    app.request_change_session(&session).unwrap();
    install_sqlite_pause(&app, &session, 1000);
    let (pause, entered, release) = pause_gate();

    thread::scope(|scope| {
        let query = scope.spawn(|| with_pause(pause, || app.execute_query(&session, LONG_QUERY)));
        entered.recv_timeout(DEADLINE).unwrap();
        let interactive = wait_for_lane(&app, &session, OperationLane::Interactive);
        let metadata = scope.spawn(|| app.discover(&session));
        let schema = wait_for_lane(&app, &session, OperationLane::Metadata);
        let (done_tx, done_rx) = channel();
        let (close_app, close_session) = (&app, &session);
        scope.spawn(move || {
            done_tx
                .send(close_app.close_session(close_session))
                .unwrap()
        });
        done_rx
            .recv_timeout(DEADLINE)
            .expect("close must not wait for SQLite")
            .unwrap();
        assert_eq!(
            app.supervisor_session_state(&session),
            Some(SessionState::Disconnected)
        );
        assert_eq!(
            app.test_operation_state(interactive),
            Some(OperationState::Unknown)
        );
        assert_eq!(
            app.test_operation_state(schema),
            Some(OperationState::Unknown)
        );

        let fresh = app.connect_sqlite(path.to_str().unwrap()).unwrap();
        assert_ne!(fresh.session_id, session);
        assert!(fresh.read_only);
        assert_mode(&app, &fresh.session_id, SessionMode::ReadOnly);
        release.send(()).unwrap();
        assert!(query
            .join()
            .unwrap()
            .unwrap_err()
            .to_string()
            .contains("[sqlite.interrupt]"));
        assert!(metadata.join().unwrap().is_err());
        assert_eq!(
            app.execute_query(&fresh.session_id, "SELECT 1")
                .unwrap()
                .rows
                .len(),
            1
        );
    });
}

#[test]
fn demotion_supersedes_a_pending_elevation_confirmation() {
    let (_dir, path) = fixture();
    let app = Db900App::with_hooks(
        Arc::new(|_| None),
        Arc::new(|_| {
            pause_here();
            true
        }),
    );
    let session = app
        .connect_sqlite(path.to_str().unwrap())
        .unwrap()
        .session_id;
    let (pause, entered, release) = pause_gate();

    thread::scope(|scope| {
        let elevation = scope.spawn(|| with_pause(pause, || app.request_change_session(&session)));
        entered.recv_timeout(DEADLINE).unwrap();
        assert!(app.leave_change_session(&session).unwrap().read_only);
        assert_mode(&app, &session, SessionMode::ReadOnly);
        release.send(()).unwrap();
        let error = elevation.join().unwrap().unwrap_err().to_string();
        assert!(error.contains("mode changed during confirmation"));
        assert_mode(&app, &session, SessionMode::ReadOnly);
    });
}

#[test]
fn mutation_confirmation_cannot_cross_demotion_and_re_elevation() {
    let (_dir, path) = fixture();
    let app = Db900App::with_hooks(
        Arc::new(|_| None),
        Arc::new(|_| {
            pause_here();
            true
        }),
    );
    let session = app
        .connect_sqlite(path.to_str().unwrap())
        .unwrap()
        .session_id;
    assert!(!app.request_change_session(&session).unwrap().read_only);
    let review = app
        .review_statement(&session, INSERT)
        .unwrap()
        .review_id
        .unwrap();
    let (pause, entered, release) = pause_gate();

    thread::scope(|scope| {
        let mutation = scope.spawn(|| {
            with_pause(pause, || {
                app.execute_mutation(&session, INSERT, INSERT, None, &review)
            })
        });
        entered.recv_timeout(DEADLINE).unwrap();
        assert!(app.leave_change_session(&session).unwrap().read_only);
        assert_mode(&app, &session, SessionMode::ReadOnly);
        assert!(!app.request_change_session(&session).unwrap().read_only);
        assert_mode(&app, &session, SessionMode::WriteEnabled);
        release.send(()).unwrap();
        let error = mutation.join().unwrap().unwrap_err().to_string();
        assert!(error.contains("mode changed during confirmation"));
    });

    let connection = Connection::open(&path).unwrap();
    let inserted = || {
        connection
            .query_row("SELECT count(*) FROM items WHERE id=1025", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap()
    };
    assert_eq!(inserted(), 0);
    assert!(app
        .execute_mutation(&session, INSERT, INSERT, None, &review)
        .is_err());
    let fresh = app
        .review_statement(&session, INSERT)
        .unwrap()
        .review_id
        .unwrap();
    assert_eq!(
        app.execute_mutation(&session, INSERT, INSERT, None, &fresh)
            .unwrap()
            .rows_affected,
        1
    );
    assert_eq!(inserted(), 1);
}

#[test]
fn mutation_cancelled_during_prepare_never_steps_or_records_activity() {
    let (dir, path) = fixture();
    let app = Db900App::with_hooks_and_meta_dir(
        Arc::new(|_| None),
        Arc::new(|_| true),
        &dir.path().join("metadata"),
    );
    let session = app
        .connect_sqlite(path.to_str().unwrap())
        .unwrap()
        .session_id;
    app.request_change_session(&session).unwrap();
    app.inspect_test_connection(&session, |connection, _| {
        connection
            .authorizer(Some(|context: AuthContext<'_>| {
                if matches!(
                    context.action,
                    AuthAction::Insert {
                        table_name: "items"
                    }
                ) {
                    pause_here();
                }
                Authorization::Allow
            }))
            .expect("install SQLite authorizer");
    });
    let review = app
        .review_statement(&session, INSERT)
        .unwrap()
        .review_id
        .unwrap();
    let (pause, entered, release) = pause_gate();
    thread::scope(|scope| {
        let mutation = scope.spawn(|| {
            with_pause(pause, || {
                app.execute_mutation(&session, INSERT, INSERT, None, &review)
            })
        });
        entered
            .recv_timeout(DEADLINE)
            .expect("SQLite began preparing the mutation");
        let operation = wait_for_lane(&app, &session, OperationLane::Interactive);
        app.cancel_operation(&session).unwrap();
        assert_eq!(
            app.test_operation_state(operation),
            Some(OperationState::CancelRequested)
        );
        release.send(()).unwrap();
        let error = mutation.join().unwrap().unwrap_err().to_string();
        assert!(error.ends_with("[sqlite.cancelled_before_step]"), "{error}");
        assert_eq!(
            app.test_operation_state(operation),
            Some(OperationState::Canceled)
        );
    });
    let connection = Connection::open(&path).unwrap();
    let inserted: i64 = connection
        .query_row("SELECT count(*) FROM items WHERE id=1025", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(inserted, 0);
    assert!(app.list_history(10).unwrap().is_empty());
}

#[test]
fn sqlite_operation_controls_match_the_bundled_engine() {
    const SQL: &str = "SELECT id FROM items WHERE id % 1024 = 0";
    let controls: serde_json::Value =
        serde_json::from_str(include_str!("data/sqlite-operation-controls.json")).unwrap();
    assert_eq!(
        controls,
        serde_json::json!({
            "sqlite_version": rusqlite::version(),
            "manual_cancel": "best_effort",
            "busy_timeout_ms": 500,
            "statement_timeout_ms": null,
        })
    );
    let busy_ms = controls["busy_timeout_ms"].as_u64().unwrap();
    let (_dir, path) = fixture();
    for mode in [SessionMode::ReadOnly, SessionMode::WriteEnabled] {
        let app = Db900App::with_hooks(Arc::new(|_| None), Arc::new(|_| true));
        let session = open_session(&app, &path);
        if mode == SessionMode::WriteEnabled {
            app.request_change_session(&session).unwrap();
        }
        assert_mode(&app, &session, mode);
        app.inspect_test_connection(&session, |conn, _| {
            let actual: u32 = conn
                .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
                .unwrap();
            assert_eq!(u64::from(actual), busy_ms);
        });

        // Pause inside the VM scan, with no competing connection. Cancel one
        // preview, then let the same SQL run past the lock wait on its own.
        install_sqlite_pause(&app, &session, 1000);
        for (id, cancel) in [(1, true), (2, false)] {
            app.review_statement_with_preview(&session, SQL, Some(id))
                .unwrap();
            let (pause, entered, release) = pause_gate();
            let result = thread::scope(|scope| {
                let worker = scope
                    .spawn(|| with_pause(pause, || app.start_preview(&session, SQL, Some(id))));
                entered.recv_timeout(DEADLINE).expect("SQLite scan started");
                if cancel {
                    app.cancel_matching(&session, Some(id)).unwrap();
                } else {
                    thread::sleep(Duration::from_millis(busy_ms + 50));
                }
                release.send(()).unwrap();
                worker.join().unwrap()
            });
            if cancel {
                let error = result.unwrap_err().to_string();
                assert!(error.ends_with("[sqlite.interrupt]"), "{error}");
            } else {
                let page = result.unwrap();
                assert_item_ids(&page.rows, 1024..=1024);
                assert!(page.next_token.is_none());
            }
        }
        let reused = app
            .start_query(&session, "SELECT id FROM items WHERE id=1")
            .unwrap();
        assert_item_ids(&reused.rows, 1..=1);
    }
}

#[test]
fn rollback_lock_preserves_preview_outcomes_and_requires_an_explicit_retry() {
    const SQL: &str = "SELECT id FROM items WHERE id >= 923 ORDER BY id";
    const LOCKED: &str = "sqlite execute failed: The database is busy. \
        Wait for other operations to finish. [sqlite.locked]";
    const CANCELLED: &str = "sqlite execute failed: The operation was cancelled before the \
        statement ran. [sqlite.cancelled_before_step]";

    // A cold connection needs a read lock to prepare the statement. A later
    // pull already knows the schema and waits for the read lock during step.
    enum Wait {
        CancelPrepare,
        CancelPull,
        Timeout,
    }
    for wait in [Wait::CancelPrepare, Wait::CancelPull, Wait::Timeout] {
        let (dir, path) = fixture();
        let writer = Connection::open(&path).unwrap();
        let journal: String = writer
            .query_row("PRAGMA journal_mode=DELETE", [], |row| row.get(0))
            .unwrap();
        assert_eq!(journal, "delete");
        let app = Db900App::with_meta_dir(&dir.path().join("workspace"));
        let session = open_session(&app, &path);
        app.save_draft(SQL).unwrap();
        app.review_statement_with_preview(&session, SQL, Some(2))
            .unwrap();
        let token = matches!(wait, Wait::CancelPull).then(|| {
            let first = app.start_preview(&session, SQL, Some(2)).unwrap();
            assert_item_ids(&first.rows, 923..=1022);
            first.next_token.unwrap()
        });
        assert!(app.list_history(10).unwrap().is_empty());
        writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
        writer.execute_batch(INSERT).unwrap();

        let pull = || match &token {
            Some(token) => app.next_batch(&session, token),
            None => app.start_preview(&session, SQL, Some(2)),
        };
        let error = if matches!(wait, Wait::Timeout) {
            // Leave the production busy handler intact for the timeout case.
            app.inspect_test_connection(&session, |conn, _| {
                let ms: i64 = conn
                    .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
                    .unwrap();
                assert_eq!(ms, 500);
            });
            let started = Instant::now();
            let error = pull().unwrap_err();
            assert!(started.elapsed() < DEADLINE);
            error
        } else {
            // Synchronize Cancel with SQLite's first actual lock conflict.
            // Returning false lets SQLite report SQLITE_BUSY with the lock held.
            app.inspect_test_connection(&session, |conn, _| {
                conn.busy_handler(Some(|_| {
                    pause_here();
                    false
                }))
                .unwrap();
            });
            let (pause, entered, release) = pause_gate();
            thread::scope(|scope| {
                let worker = scope.spawn(|| with_pause(pause, pull));
                entered.recv_timeout(DEADLINE).expect("SQLite lock wait");
                let op = wait_for_lane(&app, &session, OperationLane::Interactive);
                app.cancel_matching(&session, Some(1)).unwrap();
                assert_eq!(app.test_operation_state(op), Some(OperationState::Running));
                app.cancel_matching(&session, Some(2)).unwrap();
                assert_eq!(
                    app.test_operation_state(op),
                    Some(OperationState::CancelRequested)
                );
                release.send(()).unwrap();
                worker.join().unwrap().unwrap_err()
            })
        };
        let (message, state, outcome) = match wait {
            Wait::Timeout => (LOCKED, OperationState::Failed, "failed"),
            Wait::CancelPrepare => (CANCELLED, OperationState::Canceled, "cancelled"),
            // SQLite reported a lock failure while stepping. A Cancel request
            // alone cannot establish that the engine interrupted the read.
            Wait::CancelPull => (LOCKED, OperationState::Unknown, "failed"),
        };
        assert_eq!(error.to_string(), message);
        assert_eq!(app.supervisor_operation_state(&session), Some(state));
        let history = app.list_history(10).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].sql, SQL);
        assert_eq!(history[0].kind, "read");
        assert_eq!(history[0].outcome, outcome);

        writer.execute_batch("ROLLBACK").unwrap();
        assert_mode(&app, &session, SessionMode::ReadOnly);
        assert_eq!(app.load_draft().unwrap().as_deref(), Some(SQL));
        if let Some(token) = token {
            assert!(app.next_batch(&session, &token).is_err());
        }
        assert!(app.start_preview(&session, SQL, Some(2)).is_err());
        assert_eq!(app.list_history(10).unwrap(), history);
        app.review_statement_with_preview(&session, SQL, Some(3))
            .unwrap();
        let first = app.start_preview(&session, SQL, Some(3)).unwrap();
        assert_item_ids(&first.rows, 923..=1022);
        let last = app
            .next_batch(&session, &first.next_token.unwrap())
            .unwrap();
        assert_item_ids(&last.rows, 1023..=1024);
        assert!(last.next_token.is_none());
        assert_eq!(
            app.supervisor_operation_state(&session),
            Some(OperationState::Completed)
        );
        let retried = app.list_history(10).unwrap();
        assert_eq!(retried.len(), 2);
        assert_eq!(&retried[1..], history);
        assert_eq!(retried[0].sql, SQL);
        assert_eq!(retried[0].kind, "read");
        assert_eq!(retried[0].outcome, "succeeded");
    }
}
