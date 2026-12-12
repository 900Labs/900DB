//! Native file compatibility with a database written by SQLite 3.35.5.

use std::fs;
use std::sync::{Arc, Mutex};

use db900db_connectors::{BinaryContent, BinaryValue, DbValue, FloatRepr};

#[allow(dead_code)]
#[path = "../src/app.rs"]
mod app;

#[path = "support/review.rs"]
mod review;

use app::{BrowsePageRequest, Confirmation, Db900App};

const SELECT_ROWS: &str = "SELECT id, label, weight, payload FROM legacy_items ORDER BY id";
const UPDATE_ROW: &str = "UPDATE legacy_items SET label = 'updated' WHERE id = 1";

fn integer(digits: &str) -> DbValue {
    DbValue::Integer {
        digits: digits.into(),
        bits: 64,
        signed: true,
    }
}

fn legacy_database() -> Vec<u8> {
    include_str!("data/sqlite-3.35.5.hex")
        .lines()
        .flat_map(|line| {
            (0..line.len()).step_by(2).map(|offset| {
                u8::from_str_radix(&line[offset..offset + 2], 16).expect("fixture hex byte")
            })
        })
        .collect()
}

#[test]
fn sqlite_3_35_5_file_supports_native_browse_query_and_reviewed_update() {
    let bytes = legacy_database();
    assert_eq!(bytes.len(), 1024);
    assert_eq!(&bytes[..16], b"SQLite format 3\0");
    // The change counter validates the writer version stored at offset 96.
    assert_eq!(&bytes[24..28], &bytes[92..96]);
    assert_eq!(&bytes[96..100], &3_035_005_u32.to_be_bytes());

    let source_dir = tempfile::tempdir().expect("legacy source directory");
    let work_dir = tempfile::tempdir().expect("disposable work directory");
    let meta_dir = tempfile::tempdir().expect("local app data directory");
    let source = source_dir.path().join("legacy.sqlite");
    let copy = work_dir.path().join("legacy.sqlite");
    fs::write(&source, &bytes).expect("materialize legacy source bytes");
    fs::copy(&source, &copy).expect("create disposable database copy");
    let copy_path = copy.to_str().expect("UTF-8 path to disposable database");

    let confirmations = Arc::new(Mutex::new(Vec::new()));
    let shown = Arc::clone(&confirmations);
    let app = Db900App::with_hooks_and_meta_dir(
        Arc::new(|_| None),
        Arc::new(move |dialog| {
            shown.lock().expect("record dialog").push(dialog.clone());
            true
        }),
        meta_dir.path(),
    );
    app.save_draft("SELECT 7").expect("save unrelated draft");
    app.set_preference("ui.theme", "system")
        .expect("save unrelated preference");

    let source_session = app
        .connect_sqlite(source.to_str().expect("UTF-8 source path"))
        .expect("open original legacy file");
    assert_eq!(source_session.engine, "sqlite");
    assert!(source_session.read_only);
    let session_id = &source_session.session_id;
    let objects = app.discover(session_id).expect("discover legacy schema");
    assert!(!objects.truncated);
    assert_eq!(objects.objects.len(), 1);
    assert_eq!(objects.objects[0].name, "legacy_items");
    assert_eq!(objects.objects[0].kind, "table");
    let page = app
        .browse_page(
            session_id,
            BrowsePageRequest {
                object_name: "legacy_items".into(),
                filter_column: None,
                filter_value: None,
                sort_column: Some("id".into()),
                sort_direction: Some("asc".into()),
                page: 0,
            },
        )
        .expect("browse legacy rows");
    let columns = ["id", "label", "weight", "payload"];
    let mut expected = vec![
        vec![
            integer("1"),
            DbValue::Text("Ångström".into()),
            DbValue::Float(FloatRepr::Finite("1.25".into())),
            DbValue::Binary(BinaryValue {
                byte_length: 3,
                content: BinaryContent::InlineBase64("AP8Q".into()),
            }),
        ],
        vec![
            integer("9007199254740993"),
            DbValue::Text("second".into()),
            DbValue::Null,
            DbValue::Binary(BinaryValue {
                byte_length: 0,
                content: BinaryContent::InlineBase64(String::new()),
            }),
        ],
    ];
    assert_eq!(page.columns, columns);
    assert_eq!(page.rows, expected);
    assert!(!page.truncated);
    let query = app
        .start_query(session_id, SELECT_ROWS)
        .expect("query legacy rows");
    assert_eq!(query.columns, columns);
    assert_eq!(query.rows, expected);
    assert!(!query.truncated);
    assert!(query.next_token.is_none());
    app.close_session(session_id)
        .expect("close original legacy file");
    let read_history = app
        .list_history(10)
        .expect("record Browse and Query history");
    assert_eq!(read_history.len(), 2);
    assert_eq!(read_history[0].sql, SELECT_ROWS);

    let edit_session = app.connect_sqlite(copy_path).expect("open disposable copy");
    assert!(edit_session.read_only);
    let session_id = &edit_session.session_id;
    let error = app
        .review_and_execute(session_id, UPDATE_ROW, UPDATE_ROW, None)
        .expect_err("read-only legacy session refuses the reviewed write");
    assert!(error.to_string().contains("the session is read-only"));
    assert!(confirmations.lock().expect("check dialogs").is_empty());
    assert_eq!(fs::read(&copy).expect("read before elevation"), bytes);

    let elevated = app
        .request_change_session(session_id)
        .expect("approve elevation");
    assert!(!elevated.read_only);
    let outcome = app
        .review_and_execute(session_id, UPDATE_ROW, UPDATE_ROW, None)
        .expect("approve and apply update to disposable copy");
    assert_eq!(outcome.rows_affected, 1);
    assert_eq!(
        confirmations.lock().expect("inspect dialogs").as_slice(),
        [
            Confirmation::Elevation {
                file_label: "legacy.sqlite".into(),
            },
            Confirmation::Mutation {
                database_path: copy_path.into(),
                sql: UPDATE_ROW.into(),
                verb: "UPDATE".into(),
                destructive: false,
            },
        ]
    );
    app.close_session(session_id)
        .expect("close edited database");
    drop(app);

    let app = Db900App::with_meta_dir(meta_dir.path());
    assert_eq!(
        app.load_draft().expect("reload draft").as_deref(),
        Some("SELECT 7")
    );
    assert_eq!(
        app.get_all_preferences().expect("reload preferences"),
        [(String::from("ui.theme"), String::from("system"))]
    );
    let history = app.list_history(10).expect("reload executed history");
    assert_eq!(history.len(), 1 + read_history.len());
    assert_eq!(history[0].sql, UPDATE_ROW);
    assert_eq!(history[0].kind, "data_write");
    assert_eq!(history[0].outcome, "succeeded");
    assert_eq!(&history[1..], read_history);

    let reopened = app
        .connect_sqlite(copy_path)
        .expect("reopen edited database");
    assert!(reopened.read_only);
    let query = app
        .start_query(&reopened.session_id, SELECT_ROWS)
        .expect("query persisted rows after reopen");
    expected[0][1] = DbValue::Text("updated".into());
    assert_eq!(query.rows, expected);
    assert!(!query.truncated);
    app.close_session(&reopened.session_id)
        .expect("close reopened database");

    let conn =
        rusqlite::Connection::open_with_flags(&copy, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("inspect edited file on disk");
    let integrity: String = conn
        .pragma_query_value(None, "integrity_check", |row| row.get(0))
        .expect("check edited database integrity");
    assert_eq!(integrity, "ok");
    let user_version: i64 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .expect("inspect unrelated database header field");
    assert_eq!(user_version, 7);
    assert_eq!(fs::read(&source).expect("read original on disk"), bytes);
    assert_eq!(
        fs::read_dir(source_dir.path())
            .expect("read source directory")
            .count(),
        1
    );
}
