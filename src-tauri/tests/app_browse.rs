//! Browse-page integration proof: 100-row pages, bound equality filter,
//! enum sort, unstable offset paging, quoted identifiers.

use db900db_connectors::DbValue;
use rusqlite::Connection;
use tempfile::TempDir;

#[allow(dead_code)]
#[path = "../src/app.rs"]
mod app;

use app::{BrowsePageRequest, Db900App};

fn req(name: &str) -> BrowsePageRequest {
    BrowsePageRequest {
        object_name: name.to_string(),
        filter_column: None,
        filter_value: None,
        sort_column: None,
        sort_direction: None,
        page: 0,
    }
}

fn seeded_db() -> (TempDir, String) {
    let dir = tempfile::Builder::new()
        .prefix("900db-browse-")
        .tempdir()
        .expect("create browse fixture directory");
    let file = dir.path().join("browse.sqlite");
    let path = file.to_str().expect("UTF-8 browse fixture path").to_owned();
    let conn = Connection::open(&file).expect("open writable browse fixture");
    conn.execute_batch(
        "CREATE TABLE synthetic_browse (id INTEGER PRIMARY KEY, label TEXT);\
         CREATE TABLE \"odd\"\"name\" (id INTEGER, label TEXT);",
    )
    .expect("schema");
    for i in 0..250 {
        let label = if i % 2 == 0 { "even" } else { "odd" };
        conn.execute(
            "INSERT INTO synthetic_browse (id, label) VALUES (?1, ?2)",
            rusqlite::params![i, label],
        )
        .expect("insert");
    }
    conn.execute(
        "INSERT INTO \"odd\"\"name\" (id, label) VALUES (1, 'x')",
        [],
    )
    .expect("odd name row");
    let _ = conn.pragma_update(None, "wal_checkpoint", "TRUNCATE");
    drop(conn);
    (dir, path)
}

fn int_digits(value: &DbValue) -> &str {
    match value {
        DbValue::Integer { digits, .. } => digits.as_str(),
        other => panic!("expected integer, got {other:?}"),
    }
}

#[test]
fn browse_fixtures_are_isolated_and_cleaned_up() {
    let (first_dir, _) = seeded_db();
    let (_second_dir, second_path) = seeded_db();
    let first_path = first_dir.path().to_owned();

    drop(first_dir);

    assert!(!first_path.exists());
    assert!(std::path::Path::new(&second_path).is_file());
}

#[test]
fn first_page_is_100_rows_and_labeled_unstable() {
    let (_dir, path) = seeded_db();
    let app = Db900App::new();
    let info = app.connect_sqlite(&path).expect("connect");
    let page = app
        .browse_page(
            &info.session_id,
            BrowsePageRequest {
                sort_column: Some("id".to_string()),
                sort_direction: Some("asc".to_string()),
                ..req("synthetic_browse")
            },
        )
        .expect("page 0");
    assert_eq!(page.page_size, 100);
    assert_eq!(page.rows.len(), 100);
    assert!(page.truncated);
    assert_eq!(page.paging, "unstable");
    assert!(!page.total_known);
    assert_eq!(int_digits(&page.rows[0][0]), "0");
    assert_eq!(int_digits(&page.rows[99][0]), "99");
}

#[test]
fn next_page_is_offset_window() {
    let (_dir, path) = seeded_db();
    let app = Db900App::new();
    let info = app.connect_sqlite(&path).expect("connect");
    let page = app
        .browse_page(
            &info.session_id,
            BrowsePageRequest {
                sort_column: Some("id".to_string()),
                sort_direction: Some("asc".to_string()),
                page: 1,
                ..req("synthetic_browse")
            },
        )
        .expect("page 1");
    assert_eq!(page.rows.len(), 100);
    assert_eq!(int_digits(&page.rows[0][0]), "100");
    assert_eq!(page.page, 1);
}

#[test]
fn last_page_is_not_truncated() {
    let (_dir, path) = seeded_db();
    let app = Db900App::new();
    let info = app.connect_sqlite(&path).expect("connect");
    let page = app
        .browse_page(
            &info.session_id,
            BrowsePageRequest {
                sort_column: Some("id".to_string()),
                sort_direction: Some("asc".to_string()),
                page: 2,
                ..req("synthetic_browse")
            },
        )
        .expect("page 2");
    assert_eq!(page.rows.len(), 50);
    assert!(!page.truncated);
}

#[test]
fn filter_is_bound_equality() {
    let (_dir, path) = seeded_db();
    let app = Db900App::new();
    let info = app.connect_sqlite(&path).expect("connect");
    let page = app
        .browse_page(
            &info.session_id,
            BrowsePageRequest {
                filter_column: Some("label".to_string()),
                filter_value: Some("even".to_string()),
                sort_column: Some("id".to_string()),
                sort_direction: Some("asc".to_string()),
                ..req("synthetic_browse")
            },
        )
        .expect("filtered");
    assert_eq!(page.rows.len(), 100);
    assert!(page.truncated);
    for row in &page.rows {
        match &row[1] {
            DbValue::Text(s) => assert_eq!(s, "even"),
            other => panic!("expected text, got {other:?}"),
        }
    }
}

#[test]
fn unknown_filter_column_is_refused() {
    let (_dir, path) = seeded_db();
    let app = Db900App::new();
    let info = app.connect_sqlite(&path).expect("connect");
    let err = app
        .browse_page(
            &info.session_id,
            BrowsePageRequest {
                filter_column: Some("not_a_column".to_string()),
                filter_value: Some("x".to_string()),
                ..req("synthetic_browse")
            },
        )
        .expect_err("unknown column");
    let msg = format!("{err}");
    assert!(msg.contains("sqlite.browse_unknown_filter"));
    assert!(!msg.contains("not_a_column"));
}

#[test]
fn invalid_sort_direction_is_refused() {
    let (_dir, path) = seeded_db();
    let app = Db900App::new();
    let info = app.connect_sqlite(&path).expect("connect");
    let err = app
        .browse_page(
            &info.session_id,
            BrowsePageRequest {
                sort_column: Some("id".to_string()),
                sort_direction: Some("sideways".to_string()),
                ..req("synthetic_browse")
            },
        )
        .expect_err("bad direction");
    assert!(format!("{err}").contains("asc or desc"));
}

#[test]
fn quoted_object_name_round_trips() {
    let (_dir, path) = seeded_db();
    let app = Db900App::new();
    let info = app.connect_sqlite(&path).expect("connect");
    let page = app
        .browse_page(&info.session_id, req("odd\"name"))
        .expect("quoted name");
    assert_eq!(page.rows.len(), 1);
    assert!(!page.truncated);
}
