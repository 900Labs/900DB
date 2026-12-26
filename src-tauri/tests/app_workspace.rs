//! Workspace persistence across desktop core restarts with real SQLite files.

use db900db_connectors::DbValue;
use db900db_core::OperationState;
use db900db_meta::store::{DB_FILE_NAME, DRAFT_TEXT_MAX, HISTORY_CAP};
use rusqlite::{Connection, OpenFlags};
use tempfile::TempDir;

#[allow(dead_code)]
#[path = "../src/app.rs"]
mod app;

use app::{Db900App, HistoryRecord};

#[test]
fn workspace_manifest_matches_the_bundled_engine_and_limits() {
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("data/sqlite-workspace.json")).unwrap();
    assert_eq!(HISTORY_CAP, 100);
    assert_eq!(DRAFT_TEXT_MAX, 65_536);
    assert_eq!(
        manifest,
        serde_json::json!({
            "sqlite_version": rusqlite::version(),
            "history_entries": HISTORY_CAP,
            "history_order": "newest_first",
            "clear_preserves_draft": true,
            "draft_slots": 1,
            "draft_max_bytes": DRAFT_TEXT_MAX,
            "restore_executes": false,
        })
    );
}

struct Workspace(TempDir);

impl Workspace {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for name in ["first", "second"] {
            let db = Connection::open(dir.path().join(name)).unwrap();
            db.execute("CREATE TABLE sample(label TEXT)", []).unwrap();
            db.execute("INSERT INTO sample VALUES (?1)", [name])
                .unwrap();
        }
        Self(dir)
    }

    fn open(&self) -> Db900App {
        Db900App::with_meta_dir(&self.0.path().join("workspace"))
    }

    fn connect(&self, app: &Db900App, name: &str) -> String {
        let path = self.0.path().join(name);
        let info = app.connect_sqlite(path.to_str().unwrap()).unwrap();
        assert!(info.read_only);
        assert_eq!(app.supervisor_operation_state(&info.session_id), None);
        info.session_id
    }

    fn metadata(&self) -> Connection {
        Connection::open_with_flags(
            self.0.path().join("workspace").join(DB_FILE_NAME),
            OpenFlags::SQLITE_OPEN_READ_WRITE,
        )
        .unwrap()
    }

    // Read every stored row independently. A capped UI response alone
    // could conceal extra history entries or stale drafts on disk.
    fn check(&self, app: &Db900App, expected: &[String], draft: &str) {
        let peer = self.metadata();
        let mut history = peer
            .prepare("SELECT sql, kind, outcome, executed_at FROM history ORDER BY id DESC")
            .unwrap();
        let rows = history
            .query_map([], |row| {
                Ok(HistoryRecord {
                    sql: row.get(0)?,
                    kind: row.get(1)?,
                    outcome: row.get(2)?,
                    executed_at: row.get(3)?,
                })
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(rows.len(), expected.len());
        for (row, sql) in rows.iter().zip(expected) {
            assert_eq!(&row.sql, sql);
            assert_eq!(row.kind, "read");
            assert_eq!(row.outcome, "succeeded");
        }
        assert_eq!(app.list_history(usize::MAX).unwrap(), rows);
        let slots = peer
            .prepare("SELECT id, text FROM drafts")
            .unwrap()
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(slots, [(1, draft.to_owned())]);
        assert_eq!(app.load_draft().unwrap().as_deref(), Some(draft));
    }
}

fn read(app: &Db900App, session: &str, name: &str, number: usize) -> String {
    let sql = format!("SELECT label || '-{number}' FROM sample");
    let result = app.start_query(session, &sql).unwrap();
    assert_eq!(
        result.rows,
        [vec![DbValue::Text(format!("{name}-{number}"))]]
    );
    assert!(result.next_token.is_none());
    assert_eq!(
        app.supervisor_operation_state(session),
        Some(OperationState::Completed)
    );
    sql
}

#[test]
fn newest_hundred_survive_switch_restart_and_failed_eviction() {
    let workspace = Workspace::new();
    let app = workspace.open();
    let first = workspace.connect(&app, "first");
    let draft = "SELECT label FROM sample";
    app.save_draft(draft).unwrap();
    let mut expected: Vec<_> = (1..=100).map(|n| read(&app, &first, "first", n)).collect();
    expected.reverse();
    workspace.check(&app, &expected, draft);
    drop(app);

    let app = workspace.open();
    let second = workspace.connect(&app, "second");
    workspace.check(&app, &expected, draft);
    assert_eq!(app.supervisor_operation_state(&second), None);

    // Refuse the eviction after the insert. The read still completes,
    // but neither half of the append transaction may become visible.
    workspace
        .metadata()
        .execute_batch(
            "CREATE TRIGGER block_delete BEFORE DELETE ON history
             BEGIN SELECT RAISE(ABORT, 'fixture rejection'); END;",
        )
        .unwrap();
    read(&app, &second, "second", 900);
    workspace.check(&app, &expected, draft);
    let error = app.clear_history().unwrap_err().to_string();
    assert!(error.contains("clear-history"));
    assert!(!error.contains("fixture rejection"));
    workspace.check(&app, &expected, draft);
    workspace
        .metadata()
        .execute_batch("DROP TRIGGER block_delete")
        .unwrap();
    drop(app);

    let app = workspace.open();
    workspace.check(&app, &expected, draft);
    let second = workspace.connect(&app, "second");
    expected.pop();
    expected.insert(0, read(&app, &second, "second", 101));
    workspace.check(&app, &expected, draft);
    drop(app);

    let app = workspace.open();
    workspace.check(&app, &expected, draft);
    app.clear_history().unwrap();
    workspace.check(&app, &[], draft);
    drop(app);

    let app = workspace.open();
    workspace.check(&app, &[], draft);
    let first = workspace.connect(&app, "first");
    let next = read(&app, &first, "first", 102);
    workspace.check(&app, &[next], draft);
}

#[test]
fn draft_limit_counts_utf8_bytes_and_blank_replaces_the_only_slot() {
    let workspace = Workspace::new();
    let app = workspace.open();
    assert_eq!(app.load_draft().unwrap(), None);
    let payload = "é".repeat((DRAFT_TEXT_MAX - "SELECT 'x'".len()) / 2);
    let exact = format!("SELECT '{payload}x'");
    assert_eq!(exact.len(), DRAFT_TEXT_MAX);
    app.save_draft(&exact).unwrap();
    // Change the prefix so even an accidental truncated write is visible.
    let oversized = exact.replacen('é', "界", 1);
    assert_eq!(oversized.len(), DRAFT_TEXT_MAX + 1);
    let error = app.save_draft(&oversized).unwrap_err().to_string();
    assert!(error.contains("draft text exceeds"));
    assert!(!error.contains("SELECT") && !error.contains('界'));
    workspace.check(&app, &[], &exact);
    drop(app);

    let app = workspace.open();
    let session = workspace.connect(&app, "first");
    workspace.check(&app, &[], &exact);
    assert_eq!(app.supervisor_operation_state(&session), None);
    app.save_draft("").unwrap();
    workspace.check(&app, &[], "");
    drop(app);
    workspace.check(&workspace.open(), &[], "");
}

#[test]
fn failed_draft_replacement_or_discard_keeps_the_last_saved_text() {
    let workspace = Workspace::new();
    let app = workspace.open();
    let saved = "UPDATE sample SET label = 'never run'";
    app.save_draft(saved).unwrap();
    workspace
        .metadata()
        .execute_batch(
            "CREATE TRIGGER block_save BEFORE INSERT ON drafts
             BEGIN SELECT RAISE(ABORT, 'fixture rejection'); END;",
        )
        .unwrap();
    for edit in ["SELECT 'unsaved'", ""] {
        let error = app.save_draft(edit).unwrap_err().to_string();
        assert!(error.contains("save-draft"));
        assert!(!error.contains("fixture rejection"));
        assert!(!error.contains("unsaved"));
        workspace.check(&app, &[], saved);
    }
    workspace
        .metadata()
        .execute_batch("DROP TRIGGER block_save")
        .unwrap();
    drop(app);

    let app = workspace.open();
    let session = workspace.connect(&app, "first");
    workspace.check(&app, &[], saved);
    assert_eq!(app.supervisor_operation_state(&session), None);
    let sql = read(&app, &session, "first", 1);
    app.save_draft(&sql).unwrap();
    drop(app);
    workspace.check(&workspace.open(), std::slice::from_ref(&sql), &sql);
}
