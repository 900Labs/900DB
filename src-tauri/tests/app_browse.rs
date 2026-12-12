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

fn wide_table() -> (TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wide.sqlite");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE wide(id INTEGER PRIMARY KEY, category TEXT, payload TEXT);
         WITH RECURSIVE seq(id) AS (VALUES(1) UNION ALL SELECT id+1 FROM seq WHERE id < 105)
         INSERT INTO wide SELECT id, CASE WHEN id%2=0 THEN 'even' ELSE 'odd' END,
            printf('%065536d',id) FROM seq;
         CREATE VIEW varied AS SELECT id, CASE WHEN id<10 OR id%2=0 THEN payload ELSE 'small' END AS payload FROM wide;
         CREATE VIEW tiny AS SELECT id FROM wide;",
    ).unwrap();
    (dir, path.to_str().unwrap().to_owned())
}

fn sorted(name: &str, page: u64) -> BrowsePageRequest {
    BrowsePageRequest {
        sort_column: Some("id".into()),
        sort_direction: Some("asc".into()),
        page,
        ..req(name)
    }
}

fn ids(page: &app::BrowsePage) -> Vec<u64> {
    page.rows
        .iter()
        .map(|row| int_digits(&row[0]).parse().unwrap())
        .collect()
}

#[test]
fn discovered_sqlite_prefixed_table_and_view_can_be_browsed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.sqlite");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE sqliteSales (id INTEGER PRIMARY KEY AUTOINCREMENT);
         INSERT INTO sqliteSales(id) VALUES (41), (42);
         CREATE VIEW SQLiteReport AS SELECT id FROM sqliteSales WHERE id > 41;",
    )
    .unwrap();
    drop(conn);

    let app = Db900App::new();
    let sid = &app
        .connect_sqlite(path.to_str().unwrap())
        .unwrap()
        .session_id;
    let catalog = app.discover(sid).unwrap();
    assert!(!catalog.truncated);
    assert_eq!(catalog.objects.len(), 2);
    for object in catalog.objects {
        let expected = match object.name.as_str() {
            "sqliteSales" => vec![41, 42],
            "SQLiteReport" => vec![42],
            other => panic!("unexpected object {other}"),
        };
        let page = app.browse_page(sid, sorted(&object.name, 0)).unwrap();
        assert_eq!(ids(&page), expected);
    }
}

#[test]
fn wide_pages_keep_every_id_forward_backward_and_after_switching_views() {
    let (_dir, path) = wide_table();
    let app = Db900App::new();
    let sid = &app.connect_sqlite(&path).unwrap().session_id;
    let read = |name, page| app.browse_page(sid, sorted(name, page)).unwrap();
    let first = read("wide", 0);
    assert_eq!(ids(&first), (1..=7).collect::<Vec<_>>());
    assert!(first.truncated);
    let mut seen = Vec::new();
    for index in 0..15 {
        let page = read("wide", index);
        assert_eq!(page.page, index);
        assert_eq!(page.page_size, 100);
        assert_eq!(page.truncated, index < 14);
        seen.extend(ids(&page));
    }
    assert_eq!(seen, (1..=105).collect::<Vec<_>>());
    for index in (0..15).rev() {
        let start = 1 + index * 7;
        assert_eq!(
            ids(&read("wide", index)),
            (start..start + 7).collect::<Vec<_>>()
        );
    }
    assert_eq!(ids(&read("tiny", 1)), (101..=105).collect::<Vec<_>>());
    // Jump to an uncached page in a differently sized view, then traverse it.
    let third = ids(&read("varied", 2));
    let mut varied = Vec::new();
    for index in 0..=105 {
        let page = read("varied", index);
        if index == 2 {
            assert_eq!(ids(&page), third);
        }
        varied.extend(ids(&page));
        if !page.truncated {
            break;
        }
        assert!(!page.rows.is_empty());
    }
    assert_eq!(varied, (1..=105).collect::<Vec<_>>());
    assert_eq!(read("wide", 0), first);
}

#[test]
fn wide_page_offsets_are_scoped_to_filter_values_and_sort_order() {
    let (_dir, path) = wide_table();
    let app = Db900App::new();
    let sid = &app.connect_sqlite(&path).unwrap().session_id;
    let read = |page, category: &str, direction: &str| {
        let mut request = sorted("wide", page);
        request.filter_column = Some("category".into());
        request.filter_value = Some(category.into());
        request.sort_direction = Some(direction.into());
        ids(&app.browse_page(sid, request).unwrap())
    };
    assert_eq!(read(1, "odd", "asc"), [15, 17, 19, 21, 23, 25, 27]);
    assert_eq!(read(1, "even", "desc"), [90, 88, 86, 84, 82, 80, 78]);
    assert_eq!(read(0, "odd", "desc"), [105, 103, 101, 99, 97, 95, 93]);
    assert_eq!(read(1, "odd", "desc"), [91, 89, 87, 85, 83, 81, 79]);
    assert_eq!(read(0, "odd", "desc"), [105, 103, 101, 99, 97, 95, 93]);
    assert_eq!(
        ids(&app.browse_page(sid, sorted("wide", 0)).unwrap()),
        [1, 2, 3, 4, 5, 6, 7]
    );
}

#[test]
fn a_row_larger_than_one_browse_page_cannot_be_skipped() {
    let (_dir, path) = wide_table();
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE VIEW oversized AS SELECT id, payload, payload, payload, payload,
             payload, payload, payload, payload FROM wide;",
        )
        .unwrap();
    let app = Db900App::new();
    let sid = &app.connect_sqlite(&path).unwrap().session_id;
    for index in [0, 1] {
        let error = app
            .browse_page(sid, sorted("oversized", index))
            .unwrap_err();
        assert!(error.to_string().contains("limit.batch_bytes"));
        assert!(!error.to_string().contains("oversized"));
    }
    assert_eq!(
        app.browse_page(sid, sorted("tiny", 0)).unwrap().rows.len(),
        100
    );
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
