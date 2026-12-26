//! File-backed SQLite metadata checks through the desktop entry points.

use db900db_connectors::DbValue;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::Connection;

#[allow(dead_code)]
#[path = "../src/app.rs"]
mod app;

use app::Db900App;

const OBJECTS: usize = 10_000;
const COLUMNS: usize = 1_024;
const NAME_BYTES: usize = 256;
const TYPE_BYTES: usize = 256;

#[test]
fn discovery_manifest_matches_the_bundled_engine_and_fixtures() {
    let discovery: serde_json::Value =
        serde_json::from_str(include_str!("data/sqlite-discovery.json")).unwrap();
    assert_eq!(
        discovery,
        serde_json::json!({
            "sqlite_version": rusqlite::version(),
            "schema": "main",
            "object_limit": OBJECTS,
            "column_limit": COLUMNS,
            "name_max_bytes": NAME_BYTES,
            "declared_type_max_bytes": TYPE_BYTES,
            "reserved_prefix": "sqlite_",
            "columns_on_demand": true
        })
    );
}

fn fixture() -> (tempfile::TempDir, Connection) {
    let dir = tempfile::tempdir().unwrap();
    let peer = Connection::open(dir.path().join("schema.sqlite")).unwrap();
    (dir, peer)
}

fn connect(peer: &Connection) -> (Db900App, String) {
    let app = Db900App::new();
    let info = app.connect_sqlite(peer.path().unwrap()).unwrap();
    assert!(info.read_only);
    (app, info.session_id)
}

#[test]
fn discovery_lists_only_main_tables_and_views_without_reading_rows_or_columns() {
    let (dir, peer) = fixture();
    let other = dir.path().join("other.sqlite");
    Connection::open(&other)
        .unwrap()
        .execute_batch("CREATE TABLE attached_only(id)")
        .unwrap();
    peer.execute_batch(
        r#"CREATE TABLE sqliteSales (id INTEGER PRIMARY KEY AUTOINCREMENT, total REAL);
           INSERT INTO sqliteSales(total) VALUES (10);
           CREATE INDEX by_total ON sqliteSales(total);
           CREATE TRIGGER after_sale AFTER INSERT ON sqliteSales BEGIN SELECT 1; END;
           CREATE VIEW "SQLite""Report" AS SELECT id, total AS "net""amount" FROM sqliteSales;
           CREATE VIEW broken AS SELECT * FROM absent_source;"#,
    )
    .unwrap();
    let (app, session) = connect(&peer);
    app.inspect_test_connection(&session, |conn, _| {
        // Simulate other namespaces and a shadowing name on the same connection.
        conn.execute_batch(
            "CREATE TEMP TABLE sqliteSales(shadow);
             CREATE TEMP TABLE temp_only(id);",
        )
        .unwrap();
        conn.execute("ATTACH ?1 AS other", [other.to_str().unwrap()])
            .unwrap();
        conn.authorizer(Some(|ctx: AuthContext<'_>| match ctx.action {
            AuthAction::Pragma { .. } => Authorization::Deny,
            AuthAction::Read { table_name, .. } if table_name != "sqlite_master" => {
                Authorization::Deny
            }
            AuthAction::Function { function_name }
                if function_name.eq_ignore_ascii_case("count") =>
            {
                Authorization::Deny
            }
            _ => Authorization::Allow,
        }))
        .unwrap();
    });
    let listed = app.discover(&session).unwrap();
    assert!(!listed.truncated);
    let names: Vec<_> = listed
        .objects
        .iter()
        .map(|o| (o.name.as_str(), o.kind.as_str()))
        .collect();
    assert_eq!(
        names,
        [
            ("SQLite\"Report", "view"),
            ("broken", "view"),
            ("sqliteSales", "table")
        ]
    );
    assert!(listed
        .objects
        .iter()
        .all(|o| o.columns.is_empty() && !o.column_metadata_truncated));

    app.inspect_test_connection(&session, |conn, _| {
        conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
            .unwrap();
    });
    for name in ["sqlite_sequence", "temp_only", "attached_only", "broken"] {
        let error = app.describe_object(&session, name).unwrap_err();
        assert!(!error.to_string().contains("absent_source"));
    }
    let table = app.describe_object(&session, "sqliteSales").unwrap();
    assert_eq!(table.kind, "table");
    assert_eq!(table.columns[1].name, "total");
    let view = app.describe_object(&session, "SQLite\"Report").unwrap();
    assert_eq!(view.kind, "view");
    assert_eq!(view.columns[1].name, "net\"amount");
    assert!(!view.column_metadata_truncated);
    peer.execute_batch(r#"DROP VIEW "SQLite""Report";"#)
        .unwrap();
    let stale = app.describe_object(&session, &view.name).unwrap_err();
    assert!(stale.to_string().contains("sqlite.object_unavailable"));
    assert!(!stale.to_string().contains(&view.name));
    assert_eq!(app.discover(&session).unwrap().objects.len(), 2);
}

#[test]
fn object_limit_applies_in_name_order_before_skipping_invalid_names() {
    let (_dir, mut peer) = fixture();
    let tx = peer.transaction().unwrap();
    for index in (0..OBJECTS).rev() {
        tx.execute(&format!("CREATE VIEW v{index:05} AS SELECT 1 AS id"), [])
            .unwrap();
    }
    tx.commit().unwrap();
    let (app, session) = connect(&peer);
    let check = |count, truncated| {
        let listed = app.discover(&session).unwrap();
        assert_eq!(listed.truncated, truncated);
        assert_eq!(listed.objects.len(), count);
        for (index, object) in listed.objects.iter().enumerate() {
            assert_eq!(object.name, format!("v{index:05}"));
            assert!(object.columns.is_empty());
        }
    };
    check(OBJECTS, false);
    peer.execute_batch("CREATE TABLE z_last(id)").unwrap();
    check(OBJECTS, true);
    // An omitted first slot must not be filled from the next candidate.
    peer.execute_batch(r#"DROP TABLE z_last; CREATE TABLE ""(id);"#)
        .unwrap();
    check(OBJECTS - 1, true);
    peer.execute_batch(r#"DROP TABLE "";"#).unwrap();
    check(OBJECTS, false);
}

#[test]
fn column_limit_counts_generated_columns_and_applies_before_name_checks() {
    let (_dir, peer) = fixture();
    let fields = (1..COLUMNS)
        .map(|i| format!("c{i}"))
        .collect::<Vec<_>>()
        .join(",");
    peer.execute_batch(&format!(
        "CREATE TABLE wide({fields}, computed AS (c1 + 1))"
    ))
    .unwrap();
    let (app, session) = connect(&peer);
    let check = |first, truncated| {
        let wide = app.describe_object(&session, "wide").unwrap();
        assert_eq!(wide.column_metadata_truncated, truncated);
        assert_eq!(wide.columns.len(), COLUMNS + 1 - first);
        for (i, column) in (first..COLUMNS).zip(&wide.columns) {
            assert_eq!(column.name, format!("c{i}"));
        }
        assert_eq!(wide.columns.last().unwrap().name, "computed");
    };
    check(1, false);
    peer.execute_batch("ALTER TABLE wide ADD COLUMN extra")
        .unwrap();
    check(1, true);
    peer.execute_batch(r#"ALTER TABLE wide RENAME COLUMN c1 TO "";"#)
        .unwrap();
    check(2, true);
}

#[test]
fn empty_and_oversize_names_report_omissions_even_when_none_remain() {
    let (_dir, peer) = fixture();
    let name = "é".repeat(NAME_BYTES / 2);
    let over = format!("{name}x");
    peer.execute_batch(&format!(
        r#"CREATE TABLE "{name}"("{name}" TEXT);
           INSERT INTO "{name}" VALUES ('retained');"#
    ))
    .unwrap();
    let (app, session) = connect(&peer);
    let listed = app.discover(&session).unwrap();
    assert!(!listed.truncated);
    assert_eq!(listed.objects[0].name, name);
    let exact = app.describe_object(&session, &name).unwrap();
    assert_eq!(exact.columns[0].name, name);
    assert!(!exact.column_metadata_truncated);

    peer.execute_batch(&format!(
        r#"ALTER TABLE "{name}" RENAME COLUMN "{name}" TO "{over}";"#
    ))
    .unwrap();
    let columns = app.describe_object(&session, &name).unwrap();
    assert!(columns.columns.is_empty());
    assert!(columns.column_metadata_truncated);
    assert_eq!(
        serde_json::to_value(&columns).unwrap()["column_metadata_truncated"],
        true
    );
    peer.execute_batch(&format!(r#"ALTER TABLE "{name}" RENAME TO "{over}";"#))
        .unwrap();
    let hidden = app.discover(&session).unwrap();
    assert!(hidden.objects.is_empty());
    assert!(hidden.truncated);
    assert!(app.describe_object(&session, &over).is_err());
    let query = app
        .execute_query(&session, &format!(r#"SELECT "{over}" FROM "{over}""#))
        .unwrap();
    assert_eq!(query.rows, [vec![DbValue::Text("retained".into())]]);

    peer.execute_batch(&format!(r#"DROP TABLE "{over}"; CREATE TABLE ""(id);"#))
        .unwrap();
    let empty = app.discover(&session).unwrap();
    assert!(empty.objects.is_empty());
    assert!(empty.truncated);
    assert!(app.describe_object(&session, "").is_err());
    peer.execute_batch(r#"DROP TABLE ""; CREATE TABLE restored("" TEXT);"#)
        .unwrap();
    let restored = app.discover(&session).unwrap();
    assert!(!restored.truncated);
    assert_eq!(restored.objects[0].name, "restored");
    let omitted = app.describe_object(&session, "restored").unwrap();
    assert!(omitted.columns.is_empty());
    assert!(omitted.column_metadata_truncated);
}

#[test]
fn oversize_declared_type_is_hidden_without_removing_its_column() {
    let (_dir, peer) = fixture();
    let exact = "界".repeat(TYPE_BYTES / 3) + "x";
    assert_eq!(exact.len(), TYPE_BYTES);
    peer.execute_batch(&format!(r#"CREATE TABLE types(a "{exact}", b);"#))
        .unwrap();
    let (app, session) = connect(&peer);
    let full = app.describe_object(&session, "types").unwrap();
    assert!(!full.column_metadata_truncated);
    assert_eq!(full.columns[0].type_affinity, exact);
    assert!(full.columns[1].type_affinity.is_empty());
    peer.execute_batch(&format!(r#"ALTER TABLE types ADD COLUMN c "{exact}y";"#))
        .unwrap();
    let partial = app.describe_object(&session, "types").unwrap();
    assert!(partial.column_metadata_truncated);
    assert_eq!(partial.columns[..2], full.columns);
    assert_eq!(partial.columns[2].name, "c");
    assert!(partial.columns[2].type_affinity.is_empty());
}
