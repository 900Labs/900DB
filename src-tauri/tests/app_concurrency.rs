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
    let (pause, entered, release) = pause_gate();
    thread::scope(|scope| {
        let read = scope.spawn(|| {
            with_pause(pause, || {
                app.browse_page_for_request(&session, browse_items(1), 3)
            })
        });
        entered.recv_timeout(DEADLINE).expect("page entered SQLite");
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
        let (pause, entered, release) = pause_gate();
        thread::scope(|scope| {
            let next = scope.spawn(|| {
                with_pause(pause, || {
                    app.export_query_for_request(&session, sql, ExportFormat::Csv, request_id)
                })
            });
            entered
                .recv_timeout(DEADLINE)
                .expect("new export entered SQLite");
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

#[test]
fn reviewed_write_only_stops_for_matching_cancel_and_preserves_disk_and_history() {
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
    let prior_review = app
        .review_statement(&session, INSERT)
        .unwrap()
        .review_id
        .unwrap();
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
    let review = app
        .review_statement(&session, sql)
        .unwrap()
        .review_id
        .unwrap();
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
    assert!(app
        .execute_mutation_for_request(&session, sql, sql, None, &review, 3)
        .is_err());
    let fresh = app
        .review_statement(&session, sql)
        .unwrap()
        .review_id
        .unwrap();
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
        let calls = [
            app.with_synchronous_connection(&session, || app.discover(&session))
                .map(|_| ()),
            app.with_synchronous_connection(&session, || app.describe_object(&session, "items"))
                .map(|_| ()),
            app.with_synchronous_connection(&session, || app.request_change_session(&session))
                .map(|_| ()),
            app.with_synchronous_connection(&session, || app.leave_change_session(&session))
                .map(|_| ()),
        ];
        for result in calls {
            assert!(result
                .unwrap_err()
                .to_string()
                .contains("A query preview is in progress"));
        }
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
        let error = app
            .prepare_next_batch(&session, &token)
            .err()
            .unwrap()
            .to_string();
        assert!(
            error.contains("A schema or session mode command is in progress"),
            "{error}"
        );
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
