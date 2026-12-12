//! Deterministic concurrency checks against the desktop core and real SQLite.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use db900db_core::{OperationId, OperationLane, OperationState, SessionMode, SessionState};
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::{Connection, MAIN_DB};

#[allow(dead_code)]
#[path = "../src/app.rs"]
mod app;
use app::{Db900App, ExportFormat};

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
