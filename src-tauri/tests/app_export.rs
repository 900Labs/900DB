//! SPRINT-011 (export IPC + file dialog) integration proof for the export
//! path, hardened in SPRINT-024 (H2 native-bound save path, M5 native read
//! gate, M1 redacted rusqlite errors, L2 cancel-flag wiring).
//!
//! Exercises the REAL application core (`app::Db900App::export_query`) — which
//! streams rusqlite rows one at a time through the REAL M0-08 export pipeline
//! (`db900db_export`: spreadsheet-safe CSV + typed NDJSON + atomic
//! temp→finalize writer) — against a SYNTHETIC temp database holding a table
//! with several column types plus a CSV-injection payload. The OS save dialog
//! is replaced by the TEST-ONLY injected [`app::SaveDialogHook`]
//! (`Db900App::with_hooks`); the shipped binary opens the real blocking rfd
//! dialog INSIDE the command and the renderer never transmits a path. Proves:
//!
//! 1. **export_csv** — a SELECT * produces a finalized CSV file: the target
//!    exists alone in the output directory, there is NO header row, and
//!    the textual formula-injection cell is spreadsheet-safe (prefixed `'`).
//! 2. **export_ndjson** — the NDJSON file, parsed line-by-line back through the
//!    M0-04 serde model of `DbValue`, is byte-for-byte equal to the rows a live
//!    `execute_query` returns on the same SELECT (lossless round-trip).
//! 3. **export_write_rejected** — an INSERT export is refused by the NATIVE
//!    read gate (M5) on ANY session mode, leaving the output directory empty.
//! 4. **export_count** — `rows_written` equals the live row count.
//! 5. **H2 cancel outcome** — a cancelled save dialog returns the distinct
//!    `ExportOutcome::Cancelled` (NOT an error) and writes NOTHING; the export
//!    surface has no path parameter at all (the hook alone supplies a path).
//! 6. **M5 elevated gate** — an ELEVATED (read-write) session cannot export a
//!    mutation (`INSERT`, CTE-prefixed `DELETE`, multi-statement).
//! 7. **M1 redaction** — engine failures on the export path surface the
//!    adapter's redacted message + stable `[label]`, never a raw rusqlite
//!    `Display`.
//!
//! The module under test is pulled in directly via `#[path]` (the desktop crate
//! is a `[[bin]]`, so `app` is not otherwise importable from `tests/`). No real
//! credentials, no network, no `tokio`, no `#[tauri::command]`. The temp DB is
//! created with a writable `rusqlite` connection (dev-only dep) and is fully
//! synthetic; export targets are written under the OS temp dir.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use db900db_connectors::{DbValue, DEFAULT_LIMITS};
use db900db_core::{OperationLane, OperationState};
use db900db_meta::store::DB_FILE_NAME;
use rusqlite::Connection;

// The `app` core lives in the binary crate; include it directly so this
// integration test compiles the SAME source the desktop binary ships.
#[allow(dead_code)]
#[path = "../src/app.rs"]
mod app;

use app::{Db900App, ExportFormat, ExportOutcome};

/// Keep the database separate from an isolated output directory. Checking
/// every directory entry catches leftovers regardless of how they are named.
struct Fixture {
    _root: tempfile::TempDir,
    database: String,
    output: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let database = root
            .path()
            .join("input.sqlite")
            .to_str()
            .unwrap()
            .to_owned();
        let output = root.path().join("exports");
        fs::create_dir(&output).unwrap();
        let conn = Connection::open(&database).expect("open fixture");
        conn.execute_batch(
            "CREATE TABLE export_sample (\
                 id INTEGER PRIMARY KEY,\
                 label TEXT NOT NULL,\
                 score REAL,\
                 note TEXT\
             );\
             INSERT INTO export_sample (id, label, score, note) VALUES \
                 (1, 'alpha', 1.5, NULL), \
                 (2, '=cmd|calc!A1', 2.25, 'two'), \
                 (3, '-dash', -3.0, 'three');",
        )
        .expect("create synthetic table + rows");
        Self {
            _root: root,
            database,
            output,
        }
    }
}

fn assert_files(directory: &Path, expected: &[&Path]) {
    let mut found: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    found.sort();
    let mut expected = expected.to_vec();
    expected.sort();
    assert_eq!(found, expected);
}

/// An app whose injected save-dialog hook hands out the given target path
/// (the test stand-in for the native OS save dialog the shipped binary
/// opens). The confirm hook auto-approves (used by the elevated-session M5
/// proof).
fn app_saving_to(target: &Path) -> Db900App {
    let target = target.to_path_buf();
    Db900App::with_hooks(
        Arc::new(move |_| Some(PathBuf::clone(&target))),
        Arc::new(|_| true),
    )
}

fn app_counting_saves(target: &Path) -> (Db900App, Arc<AtomicU64>) {
    let calls = Arc::new(AtomicU64::new(0));
    let target = target.to_path_buf();
    let hook: app::SaveDialogHook = {
        let calls = Arc::clone(&calls);
        Arc::new(move |_| {
            calls.fetch_add(1, Ordering::Relaxed);
            Some(target.clone())
        })
    };
    (Db900App::with_hooks(hook, Arc::new(|_| true)), calls)
}

/// An app whose injected save-dialog hook records the suggested default file
/// name and then cancels (`None`) — the user-cancel stand-in. Returns the app
/// and the captured suggested names.
fn app_cancelling_save() -> (Db900App, Arc<Mutex<Vec<String>>>) {
    let suggested: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let hook: app::SaveDialogHook = {
        let suggested = Arc::clone(&suggested);
        Arc::new(move |name| {
            suggested
                .lock()
                .expect("suggested mutex poisoned")
                .push(name.to_string());
            None
        })
    };
    (Db900App::with_hooks(hook, Arc::new(|_| true)), suggested)
}

fn sqlite_companion(database: &Path, suffix: &str) -> PathBuf {
    let mut name = database.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

fn assert_export_protected(app: &Db900App, session: &str, format: ExportFormat) {
    let error = app.export_query(session, "SELECT 42", format).unwrap_err();
    assert_eq!(
        error.to_string(),
        "Choose a different export destination. The selected path is protected because it \
         belongs to an open SQLite database or the local workspace. [export_protected_destination]"
    );
}

#[test]
fn exports_preserve_every_open_database_and_the_workspace() {
    for format in [ExportFormat::Csv, ExportFormat::Ndjson] {
        let fixture = Fixture::new();
        let other = Fixture::new();
        let database = Path::new(&fixture.database);
        let other_database = Path::new(&other.database);
        let workspace = fixture._root.path().join("workspace");
        let workspace_database = workspace.join(DB_FILE_NAME);
        let chosen = Arc::new(Mutex::new(PathBuf::new()));
        let choose = Arc::clone(&chosen);
        let app = Db900App::with_hooks_and_meta_dir(
            Arc::new(move |_| Some(choose.lock().unwrap().clone())),
            Arc::new(|_| true),
            &workspace,
        );
        let session = app.connect_sqlite(&fixture.database).unwrap().session_id;
        let other_session = app.connect_sqlite(&other.database).unwrap().session_id;
        app.save_draft("SELECT id FROM export_sample").unwrap();
        app.execute_query(&session, "SELECT label FROM export_sample")
            .unwrap();
        let history = app.list_history(10).unwrap();
        assert_eq!(history.len(), 1);
        let databases = [database, other_database, &workspace_database];
        let contents = databases.map(|path| fs::read(path).unwrap());

        for path in databases {
            *chosen.lock().unwrap() = path.to_owned();
            assert_export_protected(&app, &session, format);
            for suffix in ["-wal", "-shm", "-journal", "-WaL"] {
                let companion = sqlite_companion(path, suffix);
                assert!(!companion.exists());
                *chosen.lock().unwrap() = companion.clone();
                assert_export_protected(&app, &session, format);
                assert!(!companion.exists());
            }
        }
        // An ordinary file, including another name ending in -wal, can be
        // replaced. The refusal is scoped to the live SQLite file families.
        let output = fixture.output.join("unrelated-wal");
        fs::write(&output, b"old export").unwrap();
        *chosen.lock().unwrap() = output.clone();
        let ExportOutcome::Completed { summary } =
            app.export_query(&session, "SELECT 42", format).unwrap()
        else {
            panic!("ordinary replacement did not complete");
        };
        let exported = fs::read(&output).unwrap();
        assert_eq!(summary.rows_written, 1);
        assert_eq!(summary.bytes_written, exported.len() as u64);
        match format {
            ExportFormat::Csv => assert_eq!(exported, b"42\r\n"),
            ExportFormat::Ndjson => assert_eq!(
                serde_json::from_slice::<Vec<DbValue>>(&exported).unwrap(),
                vec![DbValue::Integer {
                    digits: "42".into(),
                    bits: 64,
                    signed: true
                }]
            ),
        }

        app.close_session(&session).unwrap();
        app.close_session(&other_session).unwrap();
        drop(app);
        for (path, original) in databases.into_iter().zip(contents) {
            assert_eq!(fs::read(path).unwrap(), original);
        }
        assert_files(
            fixture._root.path(),
            &[database, &fixture.output, &workspace],
        );
        assert_files(other._root.path(), &[other_database, &other.output]);
        assert_files(&workspace, &[&workspace_database]);
        assert_files(&fixture.output, &[&output]);

        let reopened = Db900App::with_meta_dir(&workspace);
        assert_eq!(
            reopened.load_draft().unwrap().as_deref(),
            Some("SELECT id FROM export_sample")
        );
        assert_eq!(reopened.list_history(10).unwrap(), history);
        for database in [database, other_database] {
            let session = reopened.connect_sqlite(database.to_str().unwrap()).unwrap();
            let query = reopened
                .execute_query(&session.session_id, "SELECT count(*) FROM export_sample")
                .unwrap();
            assert!(matches!(
                query.rows[0].as_slice(),
                [DbValue::Integer { digits, .. }] if digits == "3"
            ));
        }
    }
}

#[test]
fn export_protects_workspace_storage_when_metadata_open_is_refused() {
    let fixture = Fixture::new();
    let workspace = fixture._root.path().join("workspace");
    let workspace_database = workspace.join(DB_FILE_NAME);
    drop(db900db_meta::MetaStore::open(&workspace).unwrap());
    {
        let conn = Connection::open(&workspace_database).unwrap();
        conn.execute(
            "INSERT INTO meta_migrations (version, applied_at)
             SELECT max(version) + 1, 0 FROM meta_migrations",
            [],
        )
        .unwrap();
    }
    let original = fs::read(&workspace_database).unwrap();
    for format in [ExportFormat::Csv, ExportFormat::Ndjson] {
        let target = workspace_database.clone();
        let app = Db900App::with_hooks_and_meta_dir(
            Arc::new(move |_| Some(target.clone())),
            Arc::new(|_| true),
            &workspace,
        );
        assert!(app.load_draft().is_err());
        let session = app.connect_sqlite(&fixture.database).unwrap().session_id;
        assert_export_protected(&app, &session, format);
        assert_eq!(fs::read(&workspace_database).unwrap(), original);
        assert_files(&workspace, &[&workspace_database]);
    }
}

#[test]
fn exports_protect_real_wal_and_shared_memory_files_and_their_hardlinks() {
    let fixture = Fixture::new();
    let database = Path::new(&fixture.database);
    let writer = Connection::open(database).unwrap();
    writer
        .execute_batch(
            "PRAGMA journal_mode = WAL; INSERT INTO export_sample VALUES (4, 'delta', 0, NULL);",
        )
        .unwrap();
    let wal = sqlite_companion(database, "-wal");
    let shm = sqlite_companion(database, "-shm");
    let wal_alias = fixture.output.join("alternate-wal-name");
    let main_alias = fixture.output.join("alternate-database-name");
    fs::hard_link(&wal, &wal_alias).unwrap();
    fs::hard_link(database, &main_alias).unwrap();
    let paths = [
        database,
        wal.as_path(),
        shm.as_path(),
        &wal_alias,
        &main_alias,
    ];
    for format in [ExportFormat::Csv, ExportFormat::Ndjson] {
        for target in paths {
            let app = app_saving_to(target);
            let session = app.connect_sqlite(&fixture.database).unwrap().session_id;
            let original = paths.map(|path| fs::read(path).unwrap());
            assert_export_protected(&app, &session, format);
            for (path, contents) in paths.into_iter().zip(original) {
                assert_eq!(fs::read(path).unwrap(), contents);
            }
            assert_files(
                fixture._root.path(),
                &[database, &wal, &shm, &fixture.output],
            );
            assert_files(&fixture.output, &[&wal_alias, &main_alias]);
        }
    }
    assert_eq!(
        writer
            .query_row("SELECT count(*) FROM export_sample", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        4
    );
}

#[test]
fn export_preserves_a_live_rollback_journal() {
    let fixture = Fixture::new();
    let database = Path::new(&fixture.database);
    let writer = Connection::open(database).unwrap();
    writer
        .execute_batch(
            "PRAGMA journal_mode = DELETE; BEGIN IMMEDIATE;
             UPDATE export_sample SET label = 'uncommitted'",
        )
        .unwrap();
    let journal = sqlite_companion(database, "-journal");
    let app = app_saving_to(&journal);
    let session = app.connect_sqlite(&fixture.database).unwrap().session_id;
    let original = fs::read(&journal).unwrap();
    assert!(!original.is_empty());
    assert_export_protected(&app, &session, ExportFormat::Ndjson);
    assert_eq!(fs::read(&journal).unwrap(), original);
    assert_files(fixture._root.path(), &[database, &journal, &fixture.output]);
    writer.execute_batch("ROLLBACK").unwrap();
    assert_files(fixture._root.path(), &[database, &fixture.output]);
}

#[cfg(unix)]
#[test]
fn exports_protect_symlinked_paths_and_companions_at_both_names() {
    use std::os::unix::fs::symlink;

    let fixture = Fixture::new();
    let database = Path::new(&fixture.database);
    let original = fs::read(database).unwrap();
    let directory_alias = fixture.output.join("directory-alias");
    symlink(fixture._root.path(), &directory_alias).unwrap();
    let selected_database = fixture.output.join("selected.sqlite");
    symlink(database, &selected_database).unwrap();
    let paths = [
        directory_alias.join(database.file_name().unwrap()),
        selected_database.clone(),
        sqlite_companion(
            &directory_alias.join(database.file_name().unwrap()),
            "-journal",
        ),
        sqlite_companion(&selected_database, "-shm"),
    ];
    for format in [ExportFormat::Csv, ExportFormat::Ndjson] {
        for target in &paths {
            let app = app_saving_to(target);
            let session = app
                .connect_sqlite(selected_database.to_str().unwrap())
                .unwrap()
                .session_id;
            assert_export_protected(&app, &session, format);
            assert_eq!(fs::read(database).unwrap(), original);
            assert_files(fixture._root.path(), &[database, &fixture.output]);
            assert_files(&fixture.output, &[&directory_alias, &selected_database]);
        }
    }
}

fn pause_export_test_connection(
    app: &Db900App,
    session: &str,
    steps: i32,
) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
    const TIMEOUT: Duration = Duration::from_secs(10);
    let (entered_tx, entered_rx) = mpsc::channel();
    let (resume_tx, resume_rx) = mpsc::channel();
    app.inspect_test_connection(session, |conn, _| {
        let mut pause = Some((entered_tx, resume_rx));
        conn.progress_handler(
            steps,
            Some(move || {
                if let Some((entered, resume)) = pause.take() {
                    let _ = entered.send(());
                    return resume.recv_timeout(TIMEOUT).is_err();
                }
                false
            }),
        )
        .unwrap();
    });
    (entered_rx, resume_tx)
}

#[test]
fn export_rechecks_a_database_opened_while_rows_are_streaming() {
    const TIMEOUT: Duration = Duration::from_secs(10);
    for format in [ExportFormat::Csv, ExportFormat::Ndjson] {
        let fixture = Fixture::new();
        let other = Fixture::new();
        let target = Path::new(&other.database);
        let original = fs::read(target).unwrap();
        let app = app_saving_to(target);
        let session = app.connect_sqlite(&fixture.database).unwrap().session_id;
        let (entered_rx, resume_tx) = pause_export_test_connection(&app, &session, 500);

        std::thread::scope(|scope| {
            let export = scope.spawn(|| {
                app.export_query(
                    &session,
                    "SELECT a.id, hex(zeroblob(512)) FROM export_sample a, export_sample b,
                     export_sample c, export_sample d, export_sample e, export_sample f",
                    format,
                )
            });
            entered_rx
                .recv_timeout(TIMEOUT)
                .expect("export reached SQLite");
            assert_eq!(fs::read_dir(other._root.path()).unwrap().count(), 3);
            let other_session = app.connect_sqlite(&other.database).unwrap().session_id;
            resume_tx.send(()).unwrap();
            let error = export.join().unwrap().unwrap_err().to_string();
            assert!(error.ends_with("[export_protected_destination]"), "{error}");
            assert_eq!(
                app.supervisor_operation_state(&session),
                Some(OperationState::Failed)
            );
            app.close_session(&other_session).unwrap();
        });
        assert_eq!(fs::read(target).unwrap(), original);
        assert_files(other._root.path(), &[target, &other.output]);
    }
}

#[test]
fn export_protects_a_closing_database_while_a_worker_still_owns_its_connection() {
    let fixture = Fixture::new();
    let other = Fixture::new();
    let target = Path::new(&other.database);
    let original = fs::read(target).unwrap();
    let mut app = app_saving_to(target);
    app.set_test_concurrency_cap(2);
    let session = app.connect_sqlite(&fixture.database).unwrap().session_id;
    let other_session = app.connect_sqlite(&other.database).unwrap().session_id;
    let (entered, resume) = pause_export_test_connection(&app, &other_session, 1);
    std::thread::scope(|scope| {
        let read =
            scope.spawn(|| app.execute_query(&other_session, "SELECT id FROM export_sample"));
        entered
            .recv_timeout(Duration::from_secs(10))
            .expect("SQLite reached the read");
        app.close_session(&other_session).unwrap();
        assert_export_protected(&app, &session, ExportFormat::Csv);
        resume.send(()).unwrap();
        assert!(read.join().unwrap().is_err());
    });

    assert_eq!(fs::read(target).unwrap(), original);
    assert_files(other._root.path(), &[target, &other.output]);
}

#[test]
fn export_csv_produces_a_formula_safe_finalized_file() {
    let fixture = Fixture::new();
    let target = fixture.output.join("result.csv");
    let app = app_saving_to(&target);
    let info = app
        .connect_sqlite(&fixture.database)
        .expect("read-only connect succeeds");

    let outcome = app
        .export_query(
            &info.session_id,
            "SELECT id, label, score, note FROM export_sample ORDER BY id",
            ExportFormat::Csv,
        )
        .expect("a SELECT must export to CSV");
    let summary = match outcome {
        ExportOutcome::Completed { summary } => summary,
        other => panic!("expected a completed export, got {other:?}"),
    };

    assert_files(&fixture.output, &[&target]);
    assert_eq!(summary.bytes_written, fs::metadata(&target).unwrap().len());
    let content = std::fs::read_to_string(&target).expect("read finalized CSV");

    // CSV is a presentation format with NO header row (positional data only).
    // Exactly three records, each CRLF-terminated.
    assert_eq!(
        content.matches("\r\n").count(),
        3,
        "expected exactly 3 CSV records, got: {content:?}"
    );

    // Row 1: id=1 (INTEGER), label='alpha' (TEXT), score=1.5 (REAL),
    // note=NULL rendered as an empty trailing field.
    assert!(
        content.contains("1,alpha,1.5,\r\n"),
        "row 1 (with a NULL rendered empty) not found: {content:?}"
    );

    // Row 2: the textual formula-injection payload `=cmd|calc!A1` MUST be
    // spreadsheet-safe: safe mode prefixes a single `'` BEFORE the `=`. The
    // apostrophe landing right after the field separator (`,'=cmd`) is the
    // discriminating proof of neutralization.
    assert!(
        content.contains("2,'=cmd|calc!A1,2.25,two\r\n"),
        "row 2 formula cell was not neutralized to a leading apostrophe: {content:?}"
    );

    // Row 3: a leading-dash text (`-dash`) is also a formula trigger for
    // text-bearing cells and must be neutralized the same way.
    assert!(
        content.contains("3,'-dash,"),
        "row 3 leading-dash text was not neutralized: {content:?}"
    );

    // The summary reflects the safe-default CSV encoder.
    assert_eq!(summary.format, ExportFormat::Csv);
    assert_eq!(summary.rows_written, 3);
    assert!(!summary.truncated, "an uncapped export is not truncated");
}

#[test]
fn export_ndjson_round_trips_mapped_values() {
    let fixture = Fixture::new();
    let target = fixture.output.join("result.ndjson");
    let sql =
        "SELECT id, label, score, note, char(10, 11, 12) || label FROM export_sample ORDER BY id";

    let app = app_saving_to(&target);
    let info = app
        .connect_sqlite(&fixture.database)
        .expect("read-only connect succeeds");
    let live = app
        .execute_query(&info.session_id, sql)
        .expect("a SELECT must return typed rows");
    let outcome = app
        .export_query(&info.session_id, sql, ExportFormat::Ndjson)
        .expect("a SELECT must export to NDJSON");
    let summary = match outcome {
        ExportOutcome::Completed { summary } => summary,
        other => panic!("expected a completed export, got {other:?}"),
    };

    assert_files(&fixture.output, &[&target]);
    assert_eq!(summary.bytes_written, fs::metadata(&target).unwrap().len());
    let content = std::fs::read_to_string(&target).expect("read finalized NDJSON");

    // One positional JSON array per row; parse each non-empty line back through
    // the M0-04 serde model of `DbValue`. Because integers and floats are
    // carried as decimal strings and NaN/±Inf are explicit tags, the decoded
    // rows match the mapped values exposed by Query.
    let parsed: Vec<Vec<DbValue>> = content
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_str(line).expect("NDJSON line decodes to Vec<DbValue>"))
        .collect();

    assert_eq!(
        parsed.len(),
        live.rows.len(),
        "NDJSON line count must match the live row count"
    );
    assert_eq!(
        parsed, live.rows,
        "NDJSON must round-trip losslessly to the live typed rows"
    );

    assert_eq!(summary.format, ExportFormat::Ndjson);
    assert_eq!(summary.rows_written, 3);
    assert!(!summary.truncated);
}

#[test]
fn export_query_rejects_a_write_statement() {
    // The export entry natively classifies the SQL (M5): only a
    // single-statement read-only query may be exported — on ANY session mode.
    // "Unknown fails into the stricter mutation barrier" (DEC-0003).
    let fixture = Fixture::new();
    let target = fixture.output.join("result.csv");
    let app = app_saving_to(&target);
    let info = app
        .connect_sqlite(&fixture.database)
        .expect("read-only connect succeeds");

    let err = app
        .export_query(
            &info.session_id,
            "INSERT INTO export_sample (id, label, score, note) VALUES (9, 'x', 0, NULL)",
            ExportFormat::Csv,
        )
        .expect_err("an INSERT export must be rejected by the native read gate");
    let msg = format!("{err}");
    assert!(
        msg.contains("read-only"),
        "expected a read-only refusal for an INSERT export, got: {msg}"
    );
    assert!(
        msg.contains("mutation flow"),
        "the refusal must point at the reviewed mutation flow: {msg}"
    );

    // The refusal happens BEFORE the save dialog hook is even consulted (the
    // target is never handed out) and before any file is touched.
    assert_files(&fixture.output, &[]);

    // Discrimination: a genuine read export still works after the refusal.
    let ok_target = fixture.output.join("allowed.csv");
    let ok_app = app_saving_to(&ok_target);
    let ok_info = ok_app
        .connect_sqlite(&fixture.database)
        .expect("read-only connect succeeds");
    let ok = ok_app.export_query(&ok_info.session_id, "SELECT 1", ExportFormat::Csv);
    assert!(
        ok.is_ok(),
        "a read export must still succeed after a refusal"
    );
}

#[test]
fn explain_only_admits_read_plans_across_query_preview_and_export() {
    let directory = tempfile::tempdir().expect("reserve a fixture directory");
    let db = directory.path().join("plan-fixture.sqlite");
    let seed = Connection::open(&db).expect("open fixture");
    seed.execute_batch(
        "CREATE TABLE export_sample (id INTEGER PRIMARY KEY, label TEXT NOT NULL);
         INSERT INTO export_sample VALUES (1, 'alpha'), (2, 'beta');",
    )
    .expect("seed exact fixture rows");
    drop(seed);

    for read_only in [true, false] {
        let output = tempfile::tempdir_in(directory.path()).unwrap();
        let target = output.path().join("query-plan.ndjson");
        let (app, save_dialog_calls) = app_counting_saves(&target);
        let info = app.connect_sqlite(&db.to_string_lossy()).expect("connect");
        let info = if read_only {
            info
        } else {
            app.request_change_session(&info.session_id)
                .expect("elevate")
        };
        assert_eq!(info.read_only, read_only);
        let sid = &info.session_id;

        for sql in [
            "EXPLAIN PRAGMA database_list",
            "EXPLAIN QUERY PLAN PRAGMA database_list",
        ] {
            let query = app
                .execute_query(sid, sql)
                .expect_err("query must refuse an EXPLAIN of a PRAGMA");
            let preview = app
                .start_query(sid, sql)
                .expect_err("preview must refuse an EXPLAIN of a PRAGMA");
            for err in [query, preview] {
                assert!(
                    err.to_string()
                        .starts_with("query refused: only single read-only statements"),
                    "{err}"
                );
            }
            let err = app
                .export_query(sid, sql, ExportFormat::Ndjson)
                .expect_err("export must refuse an EXPLAIN of a PRAGMA");
            assert!(
                err.to_string()
                    .starts_with("export refused: only a single read-only"),
                "{err}"
            );
        }
        assert_eq!(save_dialog_calls.load(Ordering::Relaxed), 0);
        assert_files(output.path(), &[]);

        let result = app
            .execute_query(sid, "SELECT id, label FROM export_sample ORDER BY id")
            .expect("read fixture after refusals");
        assert_eq!(result.columns, ["id", "label"]);
        let expected = [("1", "alpha"), ("2", "beta")].map(|(id, label)| {
            vec![
                DbValue::Integer {
                    digits: id.to_string(),
                    bits: 64,
                    signed: true,
                },
                DbValue::Text(label.to_string()),
            ]
        });
        assert_eq!(result.rows, expected);

        for (sql, expected_column) in [
            ("EXPLAIN SELECT id FROM export_sample", "opcode"),
            ("EXPLAIN QUERY PLAN SELECT id FROM export_sample", "detail"),
        ] {
            let one_shot = app.execute_query(sid, sql).expect("execute a read plan");
            let preview = app.start_query(sid, sql).expect("preview a read plan");
            assert!(one_shot.columns.iter().any(|name| name == expected_column));
            assert!(!one_shot.rows.is_empty());
            assert_eq!(preview.columns, one_shot.columns);
            assert_eq!(preview.rows, one_shot.rows);
        }

        let sql = "EXPLAIN QUERY PLAN SELECT id FROM export_sample";
        let outcome = app
            .export_query(sid, sql, ExportFormat::Ndjson)
            .expect("export a read plan");
        let ExportOutcome::Completed { summary } = outcome else {
            panic!("expected a completed plan export");
        };
        assert!(summary.rows_written > 0);
        assert_eq!(save_dialog_calls.load(Ordering::Relaxed), 1);
        assert_files(output.path(), &[&target]);
        let exported = std::fs::read_to_string(&target).expect("read the finalized plan");
        assert_eq!(exported.lines().count() as u64, summary.rows_written);
    }
}

#[test]
fn export_summary_rows_written_matches_live_row_count() {
    let fixture = Fixture::new();
    let target = fixture.output.join("result.csv");
    let sql = "SELECT * FROM export_sample";

    let app = app_saving_to(&target);
    let info = app
        .connect_sqlite(&fixture.database)
        .expect("read-only connect succeeds");
    let live = app
        .execute_query(&info.session_id, sql)
        .expect("a SELECT must return typed rows");
    let outcome = app
        .export_query(&info.session_id, sql, ExportFormat::Csv)
        .expect("a SELECT must export to CSV");
    let summary = match outcome {
        ExportOutcome::Completed { summary } => summary,
        other => panic!("expected a completed export, got {other:?}"),
    };

    // rows_written is an exact count of the streamed rows: it equals both the
    // seeded row total and the live `execute_query` row count.
    assert_eq!(summary.rows_written, 3);
    assert_eq!(
        summary.rows_written as usize,
        live.rows.len(),
        "rows_written must equal the live row count"
    );
    assert_eq!(summary.format, ExportFormat::Csv);
    assert!(!summary.truncated);

    // Belt-and-suspenders: a SELECT COUNT(*) agrees.
    let count_rows = app
        .execute_query(&info.session_id, "SELECT COUNT(*) FROM export_sample")
        .expect("count must read");
    assert!(
        matches!(
            &count_rows.rows[0][0],
            DbValue::Integer { digits, .. } if digits == "3",
        ),
        "SELECT COUNT(*) must agree with rows_written: {:?}",
        count_rows.rows[0][0]
    );
}

#[test]
fn cancelled_save_dialog_is_a_distinct_non_error_outcome_and_writes_nothing() {
    // SPRINT-024 H2 negative fixture: with the native save dialog cancelled
    // (the hook returns None), export_query returns the distinct Cancelled
    // outcome — NOT an error — and nothing is written anywhere (the hook
    // never produced a path).
    let fixture = Fixture::new();
    let (app, suggested) = app_cancelling_save();
    let info = app
        .connect_sqlite(&fixture.database)
        .expect("read-only connect succeeds");

    for format in [ExportFormat::Csv, ExportFormat::Ndjson] {
        let outcome = app
            .export_query(&info.session_id, "SELECT * FROM export_sample", format)
            .expect("a user cancel must not surface as an error");
        assert_eq!(
            outcome,
            ExportOutcome::Cancelled,
            "a cancelled save dialog is the honest Cancelled outcome"
        );
    }

    // The command seeded each dialog with a sensible default file name
    // matching the format.
    assert_files(&fixture.output, &[]);
    let names = suggested.lock().expect("suggested mutex poisoned").clone();
    assert_eq!(names, vec!["export.csv", "export.ndjson"]);
}

#[test]
fn elevated_session_cannot_export_mutation_sql() {
    // SPRINT-024 M5 negative fixture: the export entry classifies natively,
    // so even an ELEVATED (read-write) session — whose connection COULD run
    // writes — is refused for mutation SQL on the export path. Multi-statement
    // input is refused too.
    let fixture = Fixture::new();
    let target = fixture.output.join("result.csv");
    let app = app_saving_to(&target);
    let info = app
        .connect_sqlite(&fixture.database)
        .expect("read-only connect succeeds");
    app.request_change_session(&info.session_id)
        .expect("auto-approved elevation succeeds");

    for sql in [
        "INSERT INTO export_sample (id, label, score, note) VALUES (9, 'x', 0, NULL)",
        "UPDATE export_sample SET label = 'x'",
        "DELETE FROM export_sample",
        "WITH c AS (SELECT 1) DELETE FROM export_sample",
        "SELECT 1; DROP TABLE export_sample",
    ] {
        let err = app
            .export_query(&info.session_id, sql, ExportFormat::Csv)
            .expect_err("mutation SQL must be refused for export even elevated");
        let msg = format!("{err}");
        assert!(
            msg.contains("export refused"),
            "expected the export read-gate refusal for {sql:?}, got: {msg}"
        );
    }
    assert!(
        !target.exists(),
        "no target file may exist after the refused exports"
    );

    // Discrimination: a genuine read export still works on the ELEVATED
    // session (the gate is about the SQL class, not the mode).
    let ok = app.export_query(&info.session_id, "SELECT 1", ExportFormat::Csv);
    assert!(ok.is_ok(), "a read export on an elevated session works");
}

#[test]
fn export_engine_failures_surface_redacted_adapter_messages() {
    // SPRINT-024 M1: every rusqlite error on the export path flows through
    // the adapter's redacting normalizer, so the surfaced AppError carries
    // the stable `[label]` suffix shape and a redacted message — never a raw
    // `rusqlite::Error` Display. Two discriminating shapes are pinned:
    // a prepare-time SqliteFailure (label sqlite.query) and a rusqlite-side
    // binding error (label sqlite.rusqlite_error).
    let fixture = Fixture::new();
    let target = fixture.output.join("result.csv");
    let app = app_saving_to(&target);
    let info = app
        .connect_sqlite(&fixture.database)
        .expect("read-only connect succeeds");

    // (a) Prepare-time engine failure: SQLite reports the missing table.
    let err = app
        .export_query(
            &info.session_id,
            "SELECT * FROM missing_table_synthetic",
            ExportFormat::Csv,
        )
        .expect_err("export of a missing table fails at prepare");
    let msg = format!("{err}");
    assert!(
        msg.starts_with("sqlite prepare failed: "),
        "expected the prepare-failure shape, got: {msg}"
    );
    assert!(
        msg.contains("[sqlite.query]"),
        "expected the adapter's stable label suffix, got: {msg}"
    );
    assert!(!msg.contains("missing_table_synthetic"));

    // A parser failure can carry the full statement, including valid literals.
    let err = app
        .export_query(
            &info.session_id,
            "SELECT 'export_marker', FROM t",
            ExportFormat::Csv,
        )
        .expect_err("malformed export fails at prepare");
    let msg = err.to_string();
    assert!(!msg.contains("export_marker"));
    assert!(msg.ends_with("[sqlite.query]"));

    // (b) rusqlite-side failure: an unbound parameter fails at query time.
    let err = app
        .export_query(&info.session_id, "SELECT ?", ExportFormat::Csv)
        .expect_err("export with an unbound parameter fails at execute");
    let msg = format!("{err}");
    assert!(
        msg.starts_with("sqlite execute failed: "),
        "expected the execute-failure shape, got: {msg}"
    );
    assert!(
        msg.contains("[sqlite.rusqlite_error]"),
        "expected the rusqlite-error label suffix, got: {msg}"
    );

    assert_files(&fixture.output, &[]);
}

#[test]
fn export_requires_explicit_retry_after_output_directory_is_restored() {
    let sql = "SELECT label FROM export_sample WHERE id = 1";
    for (format, name) in [
        (ExportFormat::Csv, "out.csv"),
        (ExportFormat::Ndjson, "out.ndjson"),
    ] {
        let fixture = Fixture::new();
        let source = fs::read(&fixture.database).unwrap();
        let target = fixture.output.join(name);
        let sibling = fixture.output.join(format!("{name}.part"));
        fs::write(&target, b"previous export").unwrap();
        fs::write(&sibling, b"independent data").unwrap();
        let (app, saves) = app_counting_saves(&target);
        let sid = app.connect_sqlite(&fixture.database).unwrap().session_id;

        // A missing directory causes a real open error without filling a disk.
        let offline = fixture.output.with_file_name("offline");
        fs::rename(&fixture.output, &offline).unwrap();
        let error = app
            .export_query_for_request(&sid, sql, format, 1)
            .unwrap_err();
        assert_eq!(error.to_string(), "export open failed [export_io]");
        assert_eq!(
            app.supervisor_operation_state(&sid),
            Some(OperationState::Failed)
        );
        assert_eq!(saves.load(Ordering::Relaxed), 1);
        assert!(!fixture.output.try_exists().unwrap());

        // Restoring access and reading on the same connection must not replay the export.
        fs::rename(&offline, &fixture.output).unwrap();
        let read = app.execute_query(&sid, sql).unwrap();
        assert_eq!(read.rows, vec![vec![DbValue::Text("alpha".to_owned())]]);
        assert_eq!(saves.load(Ordering::Relaxed), 1);
        assert_eq!(fs::read(&target).unwrap(), b"previous export");
        assert_eq!(fs::read(&sibling).unwrap(), b"independent data");
        assert_files(&fixture.output, &[&target, &sibling]);

        let outcome = app.export_query_for_request(&sid, sql, format, 2).unwrap();
        let ExportOutcome::Completed { summary } = outcome else {
            panic!("a successful replacement must report completion");
        };
        assert_eq!(
            app.supervisor_operation_state(&sid),
            Some(OperationState::Completed)
        );
        assert_eq!(saves.load(Ordering::Relaxed), 2);
        let expected = match format {
            ExportFormat::Csv => "alpha\r\n",
            ExportFormat::Ndjson => "[{\"kind\":\"text\",\"value\":\"alpha\"}]\n",
        };
        assert_eq!(fs::read(&target).unwrap(), expected.as_bytes());
        assert_eq!(summary.rows_written, 1);
        assert_eq!(summary.bytes_written, expected.len() as u64);
        assert_eq!(summary.format, format);
        assert!(!summary.truncated);
        assert_eq!(fs::read(&sibling).unwrap(), b"independent data");
        assert_files(&fixture.output, &[&target, &sibling]);
        assert_eq!(fs::read(&fixture.database).unwrap(), source);
    }
}

fn export_claims() -> serde_json::Value {
    serde_json::from_str(include_str!("data/sqlite-export.json")).unwrap()
}

fn checked_export(
    app: &Db900App,
    sid: &str,
    sql: &str,
    format: ExportFormat,
    target: &Path,
    rows: u64,
) -> String {
    let ExportOutcome::Completed { summary } = app.export_query(sid, sql, format).unwrap() else {
        panic!("expected a completed export");
    };
    let content = fs::read_to_string(target).unwrap();
    assert_eq!(summary.format, format);
    assert_eq!(summary.rows_written, rows);
    assert_eq!(summary.bytes_written, content.len() as u64);
    assert!(!summary.truncated);
    assert_eq!(
        app.supervisor_operation_state(sid),
        Some(OperationState::Completed)
    );
    content
}

#[test]
fn exports_include_rows_beyond_both_preview_limits() {
    let claims = export_claims();
    assert_eq!(claims["sqlite_version"], rusqlite::version());
    assert_eq!(claims["preview_limited"], false);

    // One result exceeds the row cap, the other exceeds the cumulative byte
    // budget. The generated row numbers make omissions and duplicate rows visible.
    for (count, width, visible) in [(1001, 4, 1000), (129, 65535, 127)] {
        let sql = format!(
            "WITH RECURSIVE seq(n) AS (
                 SELECT id FROM export_sample WHERE id=1
                 UNION ALL SELECT n+1 FROM seq WHERE n<{count}
             ) SELECT printf('%0*d', {width}, n) FROM seq ORDER BY n"
        );
        for (format, name) in [
            (ExportFormat::Csv, "out.csv"),
            (ExportFormat::Ndjson, "out.ndjson"),
        ] {
            let fixture = Fixture::new();
            let target = fixture.output.join(name);
            let app = app_saving_to(&target);
            let sid = app.connect_sqlite(&fixture.database).unwrap().session_id;
            let mut batch = app.start_query(&sid, &sql).unwrap();
            let mut shown = batch.rows.len();
            while let Some(token) = batch.next_token {
                batch = app.next_batch(&sid, &token).unwrap();
                shown += batch.rows.len();
            }
            assert!(batch.truncated);
            assert_eq!(shown, visible);

            let content = checked_export(&app, &sid, &sql, format, &target, count);
            let mut lines = content.split_inclusive('\n');
            for n in 1..=count {
                let value = format!("{n:0width$}");
                let expected = match format {
                    ExportFormat::Csv => format!("{value}\r\n"),
                    ExportFormat::Ndjson => {
                        format!("[{{\"kind\":\"text\",\"value\":\"{value}\"}}]\n")
                    }
                };
                assert_eq!(lines.next(), Some(expected.as_str()));
            }
            assert!(lines.next().is_none());
            assert_files(&fixture.output, &[&target]);
        }
    }
}

#[test]
fn exports_preserve_column_order_and_distinguish_mapped_values_from_original_bytes() {
    let claims = export_claims();
    assert_eq!(claims["csv_header"], false);
    assert_eq!(claims["csv_formula_protection"], true);
    assert_eq!(claims["ndjson_rows"], "tagged_arrays");
    assert_eq!(claims["invalid_utf8_text"], "opaque");

    // Duplicate labels cannot be used as keys. The first two fields look the
    // same in CSV, and the BLOB's base64 starts with a formula trigger.
    let sql = "SELECT NULL AS value, '' AS value, 9223372036854775807,
                      1.25, '2026-01-02T03:04:05Z', '=2+2', x'FBFF', CAST(x'8081' AS TEXT)";
    let fixture = Fixture::new();
    let target = fixture.output.join("out.csv");
    let app = app_saving_to(&target);
    let sid = app.connect_sqlite(&fixture.database).unwrap().session_id;
    let csv = checked_export(&app, &sid, sql, ExportFormat::Csv, &target, 1);
    assert_eq!(
        csv,
        ",,9223372036854775807,1.25,2026-01-02T03:04:05Z,'=2+2,'+/8=,<2 bytes; invalid utf-8 text>\r\n"
    );

    let target = fixture.output.join("out.ndjson");
    let app = app_saving_to(&target);
    let sid = app.connect_sqlite(&fixture.database).unwrap().session_id;
    let ndjson = checked_export(&app, &sid, sql, ExportFormat::Ndjson, &target, 1);
    assert_eq!(ndjson.lines().count(), 1);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&ndjson).unwrap(),
        serde_json::json!([
            {"kind": "null"},
            {"kind": "text", "value": ""},
            {"kind": "integer", "value": {"digits": "9223372036854775807", "bits": 64, "signed": true}},
            {"kind": "float", "value": {"kind": "finite", "value": "1.25"}},
            {"kind": "text", "value": "2026-01-02T03:04:05Z"},
            {"kind": "text", "value": "=2+2"},
            {"kind": "binary", "value": {"byte_length": 2, "content": {"kind": "inline_base64", "value": "+/8="}}},
            {"kind": "opaque", "value": {
                "display": "<2 bytes; invalid utf-8 text>",
                "type_identity": {"engine": "sqlite", "native_type": "text"}
            }}
        ])
    );
}

#[test]
fn export_query_error_preserves_old_output_and_unrelated_sibling() {
    let claims = export_claims();
    assert_eq!(claims["max_text_bytes"], DEFAULT_LIMITS.cell_string_max);
    assert_eq!(claims["max_blob_bytes"], DEFAULT_LIMITS.cell_binary_max);

    for (format, name) in [
        (ExportFormat::Csv, "out.csv"),
        (ExportFormat::Ndjson, "out.ndjson"),
    ] {
        let fixture = Fixture::new();
        let source = fs::read(&fixture.database).unwrap();
        let target = fixture.output.join(name);
        let sibling = fixture.output.join(format!("{name}.part"));
        fs::write(&target, b"previous export").unwrap();
        fs::write(&sibling, b"independent data").unwrap();
        let app = app_saving_to(&target);
        let sid = app.connect_sqlite(&fixture.database).unwrap().session_id;

        // Fail after one good row. Each bad cell exceeds the limit by a
        // single byte. The text contains 32,768 two-byte characters plus "x".
        for (kind, expression) in [
            ("TEXT", "replace(hex(zeroblob(16384)), '0', 'é') || 'x'"),
            ("BLOB", "zeroblob(65537)"),
        ] {
            let sql = format!("SELECT 'first' UNION ALL SELECT {expression}");
            let err = app.export_query(&sid, &sql, format).unwrap_err();
            assert_eq!(
                err.to_string(),
                format!(
                    "sqlite cell limit: {kind} exceeds the byte limit. Select a smaller value."
                )
            );
            assert_eq!(
                app.supervisor_operation_state(&sid),
                Some(OperationState::Failed)
            );
            assert_eq!(fs::read(&target).unwrap(), b"previous export");
            assert_eq!(fs::read(&sibling).unwrap(), b"independent data");
            assert_files(&fixture.output, &[&target, &sibling]);
        }

        // Retry on the same connection at both exact limits. 65,536 zero
        // bytes encode as 21,845 full base64 groups and one padded group.
        let sql = "SELECT replace(hex(zeroblob(16384)), '0', 'é'), zeroblob(65536)";
        let content = checked_export(&app, &sid, sql, format, &target, 1);
        let text = "é".repeat(32768);
        let binary = "AAAA".repeat(21845) + "AA==";
        match format {
            ExportFormat::Csv => assert_eq!(content, format!("{text},{binary}\r\n")),
            ExportFormat::Ndjson => assert_eq!(
                serde_json::from_str::<serde_json::Value>(&content).unwrap(),
                serde_json::json!([
                    {"kind": "text", "value": text},
                    {"kind": "binary", "value": {
                        "byte_length": 65536,
                        "content": {"kind": "inline_base64", "value": binary}
                    }}
                ])
            ),
        }
        assert_eq!(fs::read(&sibling).unwrap(), b"independent data");
        assert_files(&fixture.output, &[&target, &sibling]);
        assert_eq!(fs::read(&fixture.database).unwrap(), source);
    }
}

#[cfg(unix)]
#[test]
fn export_ignores_a_dangling_legacy_sibling_even_when_it_cannot_be_opened() {
    let fixture = Fixture::new();
    let target = fixture.output.join("out.csv");
    let sibling = fixture.output.join("out.csv.part");
    let missing = fixture.output.join("absent").join("unrelated");
    std::os::unix::fs::symlink(&missing, &sibling).unwrap();
    let app = app_saving_to(&target);
    let sid = app.connect_sqlite(&fixture.database).unwrap().session_id;
    let result = app.export_query(&sid, "SELECT 7", ExportFormat::Csv);
    assert_eq!(fs::read_link(&sibling).unwrap(), missing);
    assert!(!missing.exists());
    assert!(matches!(result, Ok(ExportOutcome::Completed { .. })));
    assert_eq!(fs::read(&target).unwrap(), b"7\r\n");
    assert_files(&fixture.output, &[&target, &sibling]);
}

#[test]
fn export_open_and_publish_errors_are_redacted_and_leave_no_new_files() {
    let fixture = Fixture::new();
    let directory = fixture.output.join("private_destination");
    fs::create_dir(&directory).unwrap();
    let kept = directory.join("kept");
    fs::write(&kept, b"keep me").unwrap();
    for (target, stage) in [
        (
            fixture.output.join("private_missing").join("export.csv"),
            "open",
        ),
        (directory.clone(), "finalize"),
    ] {
        let app = app_saving_to(&target);
        let sid = app.connect_sqlite(&fixture.database).unwrap().session_id;
        let err = app
            .export_query(&sid, "SELECT 123", ExportFormat::Csv)
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("export {stage} failed [export_io]")
        );
        assert_files(&fixture.output, &[&directory]);
        assert_files(&directory, &[&kept]);
        assert_eq!(fs::read(&kept).unwrap(), b"keep me");
    }
}

#[test]
fn cancel_operation_aborts_a_running_export_with_no_partial_output() {
    // Pause SQLite during a sub-batch export instead of relying on a sleep.
    // The existing target and unrelated sibling must survive the entire run.
    const TIMEOUT: Duration = Duration::from_secs(10);
    let fixture = Fixture::new();
    let target = fixture.output.join("out.csv");
    let sibling = fixture.output.join("out.csv.part");
    fs::write(&target, b"previous export").unwrap();
    fs::write(&sibling, b"independent data").unwrap();
    let app = app_saving_to(&target);
    let sid = app.connect_sqlite(&fixture.database).unwrap().session_id;
    let (entered_tx, entered_rx) = mpsc::channel();
    let (resume_tx, resume_rx) = mpsc::channel();
    app.inspect_test_connection(&sid, |connection, _| {
        let mut pause = Some((entered_tx, resume_rx));
        connection
            .progress_handler(
                500,
                Some(move || {
                    if let Some((entered, resume)) = pause.take() {
                        let _ = entered.send(());
                        return resume.recv_timeout(TIMEOUT).is_err();
                    }
                    false
                }),
            )
            .unwrap();
    });

    let sql = "SELECT a.id, hex(zeroblob(512)) FROM export_sample a, export_sample b,
               export_sample c, export_sample d, export_sample e, export_sample f";
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| app.export_query(&sid, sql, ExportFormat::Csv));
        entered_rx
            .recv_timeout(TIMEOUT)
            .expect("SQLite reached export rows");
        let operation = app
            .active_test_operation(&sid, OperationLane::Interactive)
            .unwrap();
        let target_untouched = fs::read(&target).is_ok_and(|data| data == b"previous export");
        let sibling_untouched = fs::read(&sibling).is_ok_and(|data| data == b"independent data");
        let temporary: Vec<_> = fs::read_dir(&fixture.output)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path != &target && path != &sibling)
            .map(|path| fs::metadata(path).unwrap().len())
            .collect();
        app.cancel_operation(&sid).unwrap();
        resume_tx.send(()).unwrap();
        assert!(
            target_untouched,
            "export opened the destination before publication"
        );
        assert!(
            sibling_untouched,
            "export used an unrelated sibling as scratch space"
        );
        assert!(matches!(temporary.as_slice(), [bytes] if *bytes > 0));
        let err = worker
            .join()
            .unwrap()
            .expect_err("no completion after cancellation");
        let msg = err.to_string();
        assert!(
            msg.contains("[sqlite.interrupt]") || msg == "export cancelled",
            "{msg}"
        );
        assert_eq!(
            app.test_operation_state(operation),
            Some(OperationState::Canceled)
        );
    });
    assert_eq!(fs::read(&target).unwrap(), b"previous export");
    assert_eq!(fs::read(&sibling).unwrap(), b"independent data");
    assert_files(&fixture.output, &[&target, &sibling]);
    assert!(app.execute_query(&sid, "SELECT 1").is_ok());
}

#[test]
fn export_csv_protects_hidden_formula_prefixes_and_preserves_record_boundaries() {
    let fixture = Fixture::new();
    let target = fixture.output.join("prefixes.csv");
    let app = app_saving_to(&target);
    let sid = app.connect_sqlite(&fixture.database).unwrap().session_id;
    // SQLite returns the actual control characters, including an embedded
    // newline in the first field. The comma and double quotes are data.
    let sql = r#"SELECT char(10) || '=1,"two"',
                        char(11) || '+7',
                        char(12) || '-2',
                        char(32, 65279, 10, 160, 11, 12) || '@example',
                        char(10) || 'ordinary', '-2', -2"#;
    let ExportOutcome::Completed { summary } =
        app.export_query(&sid, sql, ExportFormat::Csv).unwrap()
    else {
        panic!("expected a completed CSV export");
    };

    let expected = concat!(
        "\"'\n=1,\"\"two\"\"\",'\x0b+7,'\x0c-2,",
        "\"' \u{feff}\n\u{a0}\x0b\x0c@example\",\"\nordinary\",'-2,-2\r\n"
    );
    assert_files(&fixture.output, &[&target]);
    assert_eq!(fs::read(&target).unwrap(), expected.as_bytes());
    assert_eq!(summary.format, ExportFormat::Csv);
    assert_eq!(summary.rows_written, 1);
    assert_eq!(summary.bytes_written, expected.len() as u64);
    assert!(!summary.truncated);
}
