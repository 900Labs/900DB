//! Development-only SQLite Browse worker.
//!
//! `seed <path>` publishes a deterministic synthetic database and prints its
//! metadata. `serve <path>` accepts one JSON request per line on stdin and
//! flushes one JSON reply per line on stdout. Request arguments match the
//! renderer IPC payloads. Connect uses the CLI path in place of a native dialog.
//! Timed Browse calls include the app's normal history writes to a disposable
//! metadata database, opened once per server process.

use std::error::Error;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{self, Path};
use std::time::Instant;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

#[allow(dead_code)]
#[path = "../src/app.rs"]
mod app;

use app::{AppError, BrowsePageRequest, ConnectOutcome, Db900App};

const ROW_COUNT: i64 = 100_000;
const SCHEMA: &str = "CREATE TABLE bench_items (
    id INTEGER PRIMARY KEY,
    sku TEXT NOT NULL,
    warehouse TEXT NOT NULL,
    status TEXT NOT NULL,
    quantity INTEGER NOT NULL,
    unit_price_cents INTEGER NOT NULL,
    updated_at TEXT NOT NULL,
    note TEXT
)";
const WAREHOUSES: [&str; 4] = ["Malmö", "Stockholm", "Umeå", "Göteborg"];
const STATUSES: [&str; 3] = ["in_stock", "reserved", "reorder"];

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [mode, path] = args.as_slice() else {
        return Err("usage: browse_bench {seed|serve} <path>".into());
    };
    // Keep literal relative names such as :memory: from being interpreted
    // as SQLite's special database names.
    let path = path::absolute(path)?;
    match mode.to_str() {
        Some("seed") => seed(&path),
        Some("serve") => serve(&path),
        _ => Err("usage: browse_bench {seed|serve} <path>".into()),
    }
}

fn seed(path: &Path) -> Result<(), Box<dyn Error>> {
    match fs::symlink_metadata(path) {
        Ok(_) => return Err("fixture path already exists".into()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }

    // Reserve a private sibling file and publish only after the transaction
    // commits and the connection closes. Concurrent seeds cannot overwrite
    // the destination even if both pass the existence check above.
    let parent = path.parent().ok_or("fixture path must name a file")?;
    let temp = tempfile::Builder::new()
        .prefix(".900db-browse-")
        .tempfile_in(parent)?;
    let mut conn = Connection::open(temp.path())?;
    let transaction = conn.transaction()?;
    transaction.execute_batch(SCHEMA)?;
    {
        let mut insert = transaction.prepare(
            "INSERT INTO bench_items
                (id, sku, warehouse, status, quantity, unit_price_cents, updated_at, note)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )?;
        for id in 1..=ROW_COUNT {
            let sku = format!("ITEM-{id:06}");
            let warehouse = WAREHOUSES[(id as usize) % WAREHOUSES.len()];
            let status = STATUSES[(id as usize) % STATUSES.len()];
            let quantity = id * 17 % 500;
            let unit_price_cents = 199 + id * 31 % 24_000;
            let month = (id / 28) % 12 + 1;
            let day = id % 28 + 1;
            let minute = id % 60;
            let updated_at = format!("2026-{month:02}-{day:02}T09:{minute:02}:00Z");
            let note = (id % 5 == 0).then(|| format!("Synthetic lot {:04}", id % 4000));
            insert.execute(params![
                id,
                sku,
                warehouse,
                status,
                quantity,
                unit_price_cents,
                updated_at,
                note
            ])?;
        }
    }
    transaction.commit()?;
    let columns: Vec<String> = conn
        .prepare("SELECT * FROM bench_items LIMIT 0")?
        .column_names()
        .map(str::to_owned)
        .collect();
    conn.close().map_err(|(_, err)| err)?;

    let database_bytes = temp.as_file().metadata()?.len();
    temp.persist_noclobber(path).map_err(|err| err.error)?;
    write_json(
        &mut io::stdout().lock(),
        &serde_json::json!({
            "table": "bench_items",
            "columns": columns,
            "schema": SCHEMA,
            "row_count": ROW_COUNT,
            "min_id": 1,
            "max_id": ROW_COUNT,
            "sqlite_version": rusqlite::version(),
            "database_bytes": database_bytes,
        }),
    )?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(
    tag = "cmd",
    content = "args",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum Request {
    ConnectSqlite {},
    Discover(SessionArg),
    DescribeObject(ObjectArgs),
    BrowsePage(BrowseArgs),
    #[serde(alias = "close_session")]
    Disconnect(SessionArg),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SessionArg {
    session_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ObjectArgs {
    session_id: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BrowseArgs {
    session_id: String,
    request_id: u64,
    request: BrowsePageRequest,
}

#[derive(Serialize)]
struct Success<T> {
    value: T,
    native_ms: f64,
}

#[derive(Serialize)]
struct Failure<'a> {
    error: &'a str,
}

fn serve(path: &Path) -> Result<(), Box<dyn Error>> {
    if !fs::metadata(path)?.is_file() {
        return Err("fixture path is not a regular file".into());
    }
    let path = path.to_str().ok_or("fixture path must be UTF-8")?;
    let metadata_dir = tempfile::Builder::new()
        .prefix("900db-browse-meta-")
        .tempdir()?;
    let app = Db900App::with_meta_dir(metadata_dir.path());
    app.get_all_preferences()?;
    let mut output = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let request = serde_json::from_str::<Request>(&line?);
        match request {
            Ok(Request::ConnectSqlite {}) => call(&mut output, || {
                app.connect_sqlite(path)
                    .map(|session| ConnectOutcome::Connected { session })
            }),
            Ok(Request::Discover(args)) => call(&mut output, || app.discover(&args.session_id)),
            Ok(Request::DescribeObject(args)) => call(&mut output, || {
                app.describe_object(&args.session_id, &args.name)
            }),
            Ok(Request::BrowsePage(args)) => call(&mut output, || {
                app.browse_page_for_request(&args.session_id, args.request, args.request_id)
            }),
            Ok(Request::Disconnect(args)) => {
                call(&mut output, || app.close_session(&args.session_id))
            }
            Err(_) => write_json(
                &mut output,
                &Failure {
                    error: "invalid benchmark command or arguments",
                },
            ),
        }?;
    }
    Ok(())
}

fn call<T: Serialize>(
    output: &mut impl Write,
    invoke: impl FnOnce() -> Result<T, AppError>,
) -> io::Result<()> {
    let start = Instant::now();
    let result = invoke();
    let native_ms = start.elapsed().as_secs_f64() * 1_000.0;
    match result {
        Ok(value) => write_json(output, &Success { value, native_ms }),
        Err(err) => write_json(
            output,
            &Failure {
                error: &err.to_string(),
            },
        ),
    }
}

fn write_json(output: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    serde_json::to_writer(&mut *output, value)?;
    output.write_all(b"\n")?;
    output.flush()
}
