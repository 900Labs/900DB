//! SPRINT-010 (DB-0010 SQLite IPC backend) integration proof.
//!
//! Exercises the REAL application core (`app::Db900App`) — which composes the
//! REAL M0-05 supervisor with the REAL M0-07 SQLite read-only adapter — against
//! a SYNTHETIC temp database. Proves three properties:
//!
//! 1. **Round-trip session creation**: a real read-only connection is opened on
//!    a temp DB that contains a table, a supervisor session is driven through
//!    `Connecting -> Connected`, and the returned [`SessionInfo`] is read-only
//!    (NORTH-STAR invariant: read-only is the default).
//! 2. **Read-only enforcement**: the REAL adapter opens the connection
//!    genuinely read-only — a write/DDL statement is refused at the SQLite level
//!    (`SQLITE_READONLY`).
//! 3. **URI query rejection (defense-in-depth)**: a `file:...?mode=` path is
//!    rejected by the app core before it reaches the engine.
//!
//! The module under test is pulled in directly via `#[path]` (the desktop crate
//! is a `[[bin]]`, so `app` is not otherwise importable from `tests/`). No real
//! credentials, no network, no `tokio`, no `#[tauri::command]`. The temp DB is
//! created with a writable `rusqlite` connection (dev-only dep) and is fully
//! synthetic.

use std::sync::OnceLock;

use rusqlite::Connection;

// The `app` core lives in the binary crate; include it directly so this
// integration test compiles the SAME source the desktop binary ships. Its
// `connection` field is stored but not yet read (consumed by a later packet),
// so allow its forward-looking dead code here too.
#[allow(dead_code)]
#[path = "../src/app.rs"]
mod app;

use app::{Db900App, SessionInfo};

/// A synthetic SQLite temp database with one table and one row.
///
/// The file path is cached for the process lifetime (held in a `OnceLock`) so
/// the read-only connection opened against it stays valid for the whole test
/// run. Created + populated with a writable connection; the app core and the
/// adapter later open it READ-ONLY.
fn synthetic_db_path() -> String {
    static PATH: OnceLock<String> = OnceLock::new();
    PATH.get_or_init(|| {
        let file = std::env::temp_dir().join(format!(
            "900db-sprint010-synthetic-{}.sqlite",
            std::process::id()
        ));
        let path = file.to_string_lossy().into_owned();
        let conn = Connection::open(&path).expect("open writable temp db");
        conn.execute_batch(
            "CREATE TABLE synthetic_widgets (id INTEGER PRIMARY KEY, label TEXT NOT NULL); \
             INSERT INTO synthetic_widgets (id, label) VALUES (1, 'synthetic-alpha');",
        )
        .expect("create synthetic table + row");
        // Checkpoint any WAL so the on-disk file is current before the read-only
        // open (the read-only open cannot checkpoint).
        let _ = conn.pragma_update(None, "wal_checkpoint", "TRUNCATE");
        drop(conn);
        path
    })
    .clone()
}

#[test]
fn connect_sqlite_creates_a_read_only_session() {
    let app = Db900App::new();
    let path = synthetic_db_path();

    let info: SessionInfo = app
        .connect_sqlite(&path)
        .expect("read-only connect succeeds on a real temp db");

    // The session id is an opaque, non-empty string handle.
    assert!(!info.session_id.is_empty(), "session id must be non-empty");
    // Engine identity tag matches the SQLite connector tag.
    assert_eq!(info.engine, "sqlite");
    // NORTH-STAR invariant: read-only is the default.
    assert!(
        info.read_only,
        "a freshly connected session must be read-only"
    );

    // Connecting twice yields distinct opaque session ids (CSPRNG ids).
    let info2 = app
        .connect_sqlite(&path)
        .expect("second read-only connect succeeds");
    assert_ne!(
        info.session_id, info2.session_id,
        "distinct connects must mint distinct session ids"
    );
}

#[test]
fn adapter_opened_connection_is_genuinely_read_only() {
    // The REAL adapter opens SQLITE_OPEN_READ_ONLY (never CREATE / READWRITE).
    // Open the connection through the SAME adapter the app core uses and assert
    // the engine refuses a write — proving the read-only flag, not just the
    // supervisor mode label.
    use db900db_sqlite::{SqliteAdapter, SqliteProfile};

    let path = synthetic_db_path();
    let conn = SqliteAdapter::open(&SqliteProfile::new(&path)).expect("read-only open via adapter");

    // A read works (proves the table exists and the connection is usable).
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM synthetic_widgets", [], |r| r.get(0))
        .expect("select works on read-only connection");
    assert_eq!(n, 1, "synthetic table should contain the seeded row");

    // A write is refused at the engine level (read-only enforcement). SQLite's
    // message for this is the stable "attempt to write a readonly database".
    let err = conn
        .execute(
            "INSERT INTO synthetic_widgets (id, label) VALUES (2, 'x')",
            [],
        )
        .unwrap_err();
    let msg = err.to_string();
    assert!(
        matches!(err, rusqlite::Error::SqliteFailure(..)),
        "expected a SQLite-level failure, got: {err:?}"
    );
    assert!(
        msg.to_lowercase().contains("readonly"),
        "expected a read-only refusal at the SQLite level, got: {msg}"
    );
}

#[test]
fn connect_sqlite_rejects_uri_query_string() {
    // Defense-in-depth with the adapter: a `file:...?mode=` path must be
    // rejected by the app core before it reaches the engine. `:memory:` is the
    // only reserved pseudo-path and carries no query string.
    let app = Db900App::new();

    let err = app
        .connect_sqlite("file:test?mode=ro")
        .expect_err("URI query string must be rejected");
    let msg = format!("{err}");
    assert!(
        msg.contains("URI query string"),
        "expected URI-query rejection message, got: {msg}"
    );

    // Discrimination: a plain path with no `?` is NOT rejected for the
    // query-string reason. (A non-existent plain file still fails to open
    // READ-ONLY, but for a different reason — not the URI rule.)
    let err2 = app
        .connect_sqlite("/nonexistent-900db-synthetic.sqlite")
        .expect_err("non-existent plain file cannot be opened read-only");
    let msg2 = format!("{err2}");
    assert!(msg2.ends_with("[sqlite.connection]"));
    assert!(!msg2.contains("nonexistent-900db-synthetic"));
    assert!(
        !msg2.contains("URI query string"),
        "plain path must not be rejected by the URI rule: {msg2}"
    );

    let err3 = app
        .connect_sqlite("file:/synthetic.sqlite")
        .expect_err("file: URI without a query must still be rejected");
    assert!(
        format!("{err3}").contains("file:"),
        "expected file: scheme refusal, got: {err3}"
    );
}

#[test]
fn connect_from_dialog_cancel_is_not_an_error() {
    use std::sync::Arc;

    let app = Db900App::with_open_dialog(Arc::new(|_| None), Arc::new(|_| true), Arc::new(|| None));
    let outcome = app
        .connect_sqlite_from_dialog()
        .expect("dialog cancel is not an error");
    assert_eq!(outcome, app::ConnectOutcome::Cancelled);
}

#[test]
fn connect_from_dialog_opens_the_chosen_file() {
    use std::sync::Arc;

    let path = synthetic_db_path();
    let chosen = path.clone();
    let app = Db900App::with_open_dialog(
        Arc::new(|_| None),
        Arc::new(|_| true),
        Arc::new(move || Some(std::path::PathBuf::from(&chosen))),
    );
    match app
        .connect_sqlite_from_dialog()
        .expect("dialog connect succeeds")
    {
        app::ConnectOutcome::Connected { session } => {
            assert!(session.read_only);
            assert_eq!(session.engine, "sqlite");
        }
        other => panic!("expected connected, got {other:?}"),
    }
}
