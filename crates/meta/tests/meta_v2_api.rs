//! Integration tests for the v2 production schema and the typed, non-secret,
//! bounded APIs (SPRINT-026 / M1 packet 9 part 2, BUILD-SPEC §4.4 + §3.1).
//!
//! Everything runs against a SYNTHETIC store directory created at test time
//! under the OS temp directory (unique per test; removed on drop). All
//! content is synthetic — no PII, no secrets, no local paths beyond the temp
//! directory itself, and no error string may ever contain it or the refused
//! content.
//!
//! Proof matrix (sprint item 4, meta column):
//! - fresh open applies the full v1+v2 production ladder; reopen idempotent;
//! - a REAL v1 file upgrades to v2 through `MetaStore::open` (the production
//!   path), exercising backup-before-migration: the v1 snapshot exists, is a
//!   valid SQLite database at version 1, and predates the v2 tables;
//! - history cap: 101 appends -> exactly 100 rows, the oldest evicted, order
//!   newest-first (the insert + eviction share one transaction in the
//!   implementation; the observable invariant is that the count never
//!   exceeds the cap and the newest rows survive);
//! - limit clamping (0 -> 1, huge -> cap) and clear;
//! - preference roundtrip/upsert plus key/value/count bounds refusals
//!   WITHOUT content echo;
//! - draft single-slot roundtrip and the 64 KiB size cap without echo;
//! - oversized history sql/kind/outcome refusals without echo;
//! - the API surface is non-secret by construction (shape pin).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use db900db_meta::{HistoryEntry, MetaError, MetaStore, Migration, StartupKind};
use rusqlite::Connection;

static SEQ: AtomicU64 = AtomicU64::new(0);

/// RAII guard removing the synthetic store directory tree on drop.
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "db900db_meta_v2_synth_{label}_{}_{}",
            std::process::id(),
            n
        ));
        fs::create_dir_all(&path).expect("create synthetic store directory");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn db_path(dir: &Path) -> PathBuf {
    dir.join("900db-meta.db")
}

/// The v1 leg must be EXACTLY the production v1 so a store built with it is
/// byte-compatible with what a SPRINT-025 binary would have left on disk.
fn prod_v1() -> Migration {
    Migration {
        version: 1,
        name: "bookkeeping",
        up: "CREATE TABLE meta_migrations (\
             version INTEGER PRIMARY KEY,\
             applied_at INTEGER NOT NULL\
             );",
    }
}

fn table_exists(conn: &Connection, name: &str) -> bool {
    let count: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |row| row.get(0),
        )
        .expect("query sqlite_master");
    count > 0
}

fn history_count(store: &MetaStore) -> usize {
    store.list_history(100).expect("list history").len()
}

#[test]
fn fresh_open_applies_v1_and_v2_and_reopen_is_idempotent() {
    let dir = TempDir::new("fresh_v2");
    let outcome = MetaStore::open(dir.path()).expect("fresh open");
    assert_eq!(outcome.startup, StartupKind::Fresh);
    assert_eq!(outcome.store.applied_versions().unwrap(), vec![1, 2]);
    let conn = Connection::open(db_path(dir.path())).expect("raw open");
    for table in ["preferences", "drafts", "history"] {
        assert!(table_exists(&conn, table), "{table} must exist after v2");
    }
    drop(conn);
    drop(outcome);
    let reopened = MetaStore::open(dir.path()).expect("reopen");
    assert_eq!(reopened.startup, StartupKind::Opened);
    assert_eq!(reopened.store.applied_versions().unwrap(), vec![1, 2]);
    assert!(
        !dir.path().join("backups").exists(),
        "fresh open writes no backup"
    );
}

#[test]
fn real_v1_file_upgrades_to_v2_with_valid_pre_migration_backup() {
    // Build a REAL v1 store exactly as a SPRINT-025 binary would have (the
    // production v1 migration alone), then reopen with the production
    // ladder: v2 must apply after a backup-before-migration snapshot.
    let dir = TempDir::new("v1_upgrade");
    let v1_store = MetaStore::open_with_migrations(dir.path(), &[prod_v1()]).expect("build v1");
    assert_eq!(v1_store.startup, StartupKind::Fresh);
    assert_eq!(v1_store.store.applied_versions().unwrap(), vec![1]);
    drop(v1_store);

    let outcome = MetaStore::open(dir.path()).expect("production open upgrades v1 -> v2");
    assert_eq!(outcome.startup, StartupKind::Opened);
    assert_eq!(outcome.store.applied_versions().unwrap(), vec![1, 2]);

    // The pre-migration backup: exists, valid SQLite, still at v1, and
    // WITHOUT any of the v2 tables (it is a true pre-migration snapshot).
    let backup = dir.path().join("backups").join("900db-meta-v1.db");
    assert!(
        backup.exists(),
        "backup-before-migration snapshot must exist"
    );
    let backup_conn = Connection::open(&backup).expect("backup is a valid SQLite database");
    assert!(table_exists(&backup_conn, "meta_migrations"));
    for table in ["preferences", "drafts", "history"] {
        assert!(
            !table_exists(&backup_conn, table),
            "backup must predate the v2 table {table}"
        );
    }
    let backup_max: i64 = backup_conn
        .query_row("SELECT max(version) FROM meta_migrations", [], |row| {
            row.get(0)
        })
        .expect("backup bookkeeping");
    assert_eq!(backup_max, 1);

    // The live database now serves the typed APIs end to end.
    let mut store = outcome.store;
    store
        .set_preference("ui.theme", "system")
        .expect("preference");
    store.save_draft("SELECT 1").expect("draft");
    store
        .append_history("SELECT 1", "read", "succeeded")
        .expect("history append");
    drop(store);

    // Reopen is idempotent (no re-apply, no second backup).
    let reopened = MetaStore::open(dir.path()).expect("reopen");
    assert_eq!(reopened.store.applied_versions().unwrap(), vec![1, 2]);
    assert_eq!(
        reopened.store.load_draft().expect("draft survives"),
        Some("SELECT 1".to_string())
    );
}

#[test]
fn history_cap_101_appends_evict_the_oldest_in_order() {
    let dir = TempDir::new("cap");
    let mut store = MetaStore::open(dir.path()).expect("open").store;
    // The table is capped at exactly HISTORY_CAP after 100 appends...
    for n in 1..=100 {
        store
            .append_history(&format!("SELECT {n}"), "read", "succeeded")
            .expect("append");
    }
    let raw = Connection::open(db_path(dir.path())).expect("raw open");
    let rows: i64 = raw
        .query_row("SELECT count(*) FROM history", [], |row| row.get(0))
        .expect("raw history count");
    assert_eq!(
        rows, 100,
        "the table itself is capped, not just the listing"
    );
    drop(raw);
    // ...and appending #101 EVICTS the oldest IN THE SAME transaction: the
    // table still holds exactly 100 rows and the OLDEST (#1) is gone.
    for n in 101..=101 {
        store
            .append_history(&format!("SELECT {n}"), "read", "succeeded")
            .expect("append");
    }
    let raw = Connection::open(db_path(dir.path())).expect("raw open");
    let rows: i64 = raw
        .query_row("SELECT count(*) FROM history", [], |row| row.get(0))
        .expect("raw history count after eviction");
    assert_eq!(rows, 100, "the count never exceeds the cap");
    drop(raw);
    let entries = store.list_history(100).expect("list");
    assert_eq!(entries.len(), 100, "the cap is enforced on every append");
    // Newest first: entry 0 is append #101, entry 99 is append #2 — the
    // OLDEST (#1) is gone.
    assert_eq!(entries[0].sql, "SELECT 101");
    assert_eq!(entries[99].sql, "SELECT 2");
    assert!(
        entries.iter().all(|e| e.sql != "SELECT 1"),
        "the oldest entry beyond the cap must be evicted"
    );
}

#[test]
fn history_limit_is_clamped_to_one_and_the_cap() {
    let dir = TempDir::new("clamp");
    let mut store = MetaStore::open(dir.path()).expect("open").store;
    for n in 1..=3 {
        store
            .append_history(&format!("SELECT {n}"), "read", "succeeded")
            .expect("append");
    }
    // The LOW leg is the discriminating proof: limit 0 must clamp up to 1
    // (an unclamped `LIMIT 0` would return zero rows).
    assert_eq!(store.list_history(0).expect("clamp low").len(), 1);
    assert_eq!(
        store.list_history(0).expect("clamp low")[0].sql,
        "SELECT 3",
        "limit 0 clamps to 1 (the newest)"
    );
    // The HIGH leg is only a sanity bound, NOT a discrimination: the table
    // itself never exceeds HISTORY_CAP (append_history evicts in the same
    // transaction), so a store with 3 rows returns 3 rows whether or not the
    // limit clamps. It proves a huge limit is accepted without error and can
    // never return more than the cap allows.
    assert_eq!(
        store.list_history(usize::MAX).expect("clamp high").len(),
        3,
        "a huge limit is accepted and returns at most the stored rows"
    );
}

#[test]
fn history_clear_empties_and_appends_work_afterwards() {
    let dir = TempDir::new("clear");
    let mut store = MetaStore::open(dir.path()).expect("open").store;
    store
        .append_history("SELECT 1", "read", "succeeded")
        .expect("append");
    store
        .append_history("INSERT INTO t VALUES (1)", "data_write", "failed")
        .expect("append");
    store.clear_history().expect("clear");
    assert_eq!(history_count(&store), 0);
    store
        .append_history("SELECT 2", "read", "succeeded")
        .expect("append after clear");
    let entries = store.list_history(10).expect("list");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].sql, "SELECT 2");
}

#[test]
fn preference_roundtrip_upsert_and_order() {
    let dir = TempDir::new("pref");
    let mut store = MetaStore::open(dir.path()).expect("open").store;
    assert_eq!(store.get_all_preferences().expect("empty"), Vec::new());
    store.set_preference("ui.theme", "system").expect("set 1");
    store.set_preference("ui.language", "en").expect("set 2");
    assert_eq!(
        store.get_all_preferences().expect("list"),
        vec![
            ("ui.language".to_string(), "en".to_string()),
            ("ui.theme".to_string(), "system".to_string()),
        ],
        "ordered by key"
    );
    store.set_preference("ui.theme", "dark").expect("upsert");
    assert_eq!(
        store.get_all_preferences().expect("list after upsert"),
        vec![
            ("ui.language".to_string(), "en".to_string()),
            ("ui.theme".to_string(), "dark".to_string()),
        ],
        "an update replaces the value without growing the table"
    );
}

#[test]
fn preference_bounds_are_refused_without_content_echo() {
    let dir = TempDir::new("pref_bounds");
    let mut store = MetaStore::open(dir.path()).expect("open").store;
    let marker_value = "SYNTHETIC-oversized-value-content";

    // Key ceiling: 128 characters pass, 129 are refused.
    store
        .set_preference(&"k".repeat(128), "v")
        .expect("key at the ceiling is stored");
    let err = store
        .set_preference(&"k".repeat(129), "v")
        .expect_err("key beyond the ceiling is refused");
    assert_eq!(err, MetaError::PreferenceKeyTooLong);
    assert!(
        !err.to_string().contains("kkk"),
        "no key content echo: {}",
        err
    );

    // Value ceiling: 8 KiB passes, one byte more is refused.
    store
        .set_preference("big", &"v".repeat(8192))
        .expect("value at the ceiling is stored");
    let oversized = format!("{}{}", "v".repeat(8192), marker_value);
    let err = store
        .set_preference("big", &oversized)
        .expect_err("value beyond the ceiling is refused");
    assert_eq!(err, MetaError::PreferenceValueTooLong);
    assert!(
        !err.to_string().contains(marker_value),
        "no value content echo: {err}"
    );
    // The refusal stored nothing: the previous value survives.
    let prefs = store.get_all_preferences().expect("list");
    let big = prefs
        .iter()
        .find(|(k, _)| k == "big")
        .expect("previous entry survives the refusal");
    assert_eq!(big.1.len(), 8192);
}

#[test]
fn preferences_table_is_bounded_by_row_cap() {
    let dir = TempDir::new("pref_cap");
    let mut store = MetaStore::open(dir.path()).expect("open").store;
    for n in 0..100 {
        store
            .set_preference(&format!("key-{n:03}"), "v")
            .expect("fill to the cap");
    }
    let err = store
        .set_preference("key-new", "v")
        .expect_err("a NEW key beyond the cap is refused");
    assert_eq!(err, MetaError::PreferencesFull);
    // Updating an EXISTING key still works at the cap.
    store
        .set_preference("key-000", "updated")
        .expect("existing key updates at the cap");
    assert_eq!(store.get_all_preferences().expect("list").len(), 100);
}

/// SPRINT-026b INFO-3: the count probe and the upsert share ONE transaction,
/// so the row cap cannot be slipped past even under rapid back-to-back
/// writes. `rusqlite::Connection` is `!Sync` and the store sits behind a
/// single app mutex, so a SEQUENTIAL pressure run is the strongest proof
/// available here: the concurrency window is structurally closed today and
/// the transaction is defense-in-depth for future callers — this test pins
/// the user-visible cap contract (refusals store nothing; updates never
/// grow the table; the raw row count stays at the cap after every step),
/// which any regression of the wrapped implementation must preserve.
#[test]
fn sequential_set_preference_pressure_pins_the_row_cap() {
    let dir = TempDir::new("pref_pressure");
    let mut store = MetaStore::open(dir.path()).expect("open").store;
    for n in 0..100 {
        store
            .set_preference(&format!("key-{n:03}"), "v0")
            .expect("fill to the cap");
    }
    let conn = Connection::open(db_path(dir.path())).expect("raw open");
    let raw_count = || -> i64 {
        conn.query_row("SELECT count(*) FROM preferences", [], |row| row.get(0))
            .expect("raw preference count")
    };
    assert_eq!(raw_count(), 100);

    // Pressure: alternate refused NEW keys with successful UPDATES of
    // existing keys, checking the raw table count after every operation.
    for round in 0..50 {
        let err = store
            .set_preference(&format!("key-extra-{round:02}"), "v")
            .expect_err("a new key at the cap must be refused");
        assert_eq!(err, MetaError::PreferencesFull);
        assert_eq!(raw_count(), 100, "a refusal stores nothing");
        store
            .set_preference(&format!("key-{round:03}"), &format!("u{round}"))
            .expect("existing key updates at the cap");
        assert_eq!(
            raw_count(),
            100,
            "an update never grows the table past the cap"
        );
    }
    // The final state is consistent: exactly the cap rows, updated values in
    // place, none of the refused keys present.
    let prefs = store.get_all_preferences().expect("list");
    assert_eq!(prefs.len(), 100);
    assert_eq!(
        prefs.iter().find(|(k, _)| k == "key-000").unwrap().1,
        "u0",
        "key-000 was updated to u0 in round 0"
    );
    assert!(
        prefs.iter().all(|(k, _)| !k.starts_with("key-extra")),
        "no refused key was stored"
    );
}

#[test]
fn draft_single_slot_roundtrip_and_size_cap() {
    let dir = TempDir::new("draft");
    let store = MetaStore::open(dir.path()).expect("open").store;
    assert_eq!(store.load_draft().expect("no draft yet"), None);
    store.save_draft("SELECT 1").expect("save");
    assert_eq!(
        store.load_draft().expect("load"),
        Some("SELECT 1".to_string())
    );
    // Single slot: a second save REPLACES, it does not add rows.
    store.save_draft("SELECT 2").expect("replace");
    assert_eq!(
        store.load_draft().expect("load replaced"),
        Some("SELECT 2".to_string())
    );
    let conn = Connection::open(db_path(dir.path())).expect("raw open");
    let rows: i64 = conn
        .query_row("SELECT count(*) FROM drafts", [], |row| row.get(0))
        .expect("count drafts");
    assert_eq!(rows, 1, "the CHECK(id = 1) slot holds exactly one row");

    // Size cap: 64 KiB passes, one byte more is refused without echo.
    store
        .save_draft(&"d".repeat(64 * 1024))
        .expect("draft at the ceiling is saved");
    let marker = "SYNTHETIC-oversized-draft-content";
    let err = store
        .save_draft(&format!("{}{}", "d".repeat(64 * 1024), marker))
        .expect_err("draft beyond the ceiling is refused");
    assert_eq!(err, MetaError::DraftTextTooLong);
    assert!(
        !err.to_string().contains(marker),
        "no draft content echo: {err}"
    );
    // The previous draft survives the refusal.
    assert_eq!(
        store
            .load_draft()
            .expect("load after refusal")
            .map(|t| t.len()),
        Some(64 * 1024)
    );
}

#[test]
fn history_oversized_sql_and_labels_are_refused_without_echo() {
    let dir = TempDir::new("hist_bounds");
    let mut store = MetaStore::open(dir.path()).expect("open").store;
    let marker = "SYNTHETIC-oversized-statement-content";
    let err = store
        .append_history(
            &format!("{}{}", "s".repeat(64 * 1024), marker),
            "read",
            "succeeded",
        )
        .expect_err("oversized sql is refused");
    assert_eq!(err, MetaError::HistorySqlTooLong);
    assert!(
        !err.to_string().contains(marker),
        "no statement content echo: {err}"
    );
    let err = store
        .append_history("SELECT 1", &"k".repeat(33), "succeeded")
        .expect_err("oversized kind is refused");
    assert_eq!(err, MetaError::HistoryFieldTooLong);
    let err = store
        .append_history("SELECT 1", "read", &"o".repeat(65))
        .expect_err("oversized outcome is refused");
    assert_eq!(err, MetaError::HistoryFieldTooLong);
    assert_eq!(history_count(&store), 0, "no refusals were recorded");
    // The boundary itself still fits.
    store
        .append_history(&"s".repeat(64 * 1024), "schema_change", "succeeded")
        .expect("statement at the ceiling is recorded");
}

#[test]
fn api_surface_is_non_secret_by_construction() {
    // Shape pin: preferences are (key, value) string pairs; a history entry
    // carries EXACTLY sql/kind/outcome/executed_at. No API of this crate
    // carries a credential-, path-, or connection-shaped field, so nothing
    // secret can be stored or returned by construction. The destructuring
    // below fails to compile if the entry type loses or reshapes a field.
    let dir = TempDir::new("shape");
    let mut store = MetaStore::open(dir.path()).expect("open").store;
    store.set_preference("ui.theme", "system").expect("pref");
    let preferences: Vec<(String, String)> = store.get_all_preferences().expect("prefs");
    assert_eq!(
        preferences,
        vec![("ui.theme".to_string(), "system".to_string())]
    );
    store
        .append_history("SELECT 1", "read", "succeeded")
        .expect("append");
    let entries: Vec<HistoryEntry> = store.list_history(1).expect("history");
    assert_eq!(entries.len(), 1);
    let HistoryEntry {
        sql,
        kind,
        outcome,
        executed_at,
    } = &entries[0];
    assert_eq!(sql, "SELECT 1");
    assert_eq!(kind, "read");
    assert_eq!(outcome, "succeeded");
    assert!(*executed_at >= 0, "unix seconds");
    let draft: Option<String> = store.load_draft().expect("draft");
    assert_eq!(draft, None);
}

#[test]
fn refusal_displays_carry_no_temp_paths() {
    // End-to-end redaction for the new refusals: none of them can name the
    // caller-supplied directory (or any path at all).
    let dir = TempDir::new("redaction");
    let unique = dir.path().to_string_lossy().into_owned();
    let temp_root = std::env::temp_dir().to_string_lossy().into_owned();
    let mut store = MetaStore::open(dir.path()).expect("open").store;
    let errors = vec![
        store
            .set_preference(&"k".repeat(129), "v")
            .expect_err("key"),
        store
            .set_preference("k", &"v".repeat(8193))
            .expect_err("value"),
        store
            .save_draft(&"d".repeat(64 * 1024 + 1))
            .expect_err("draft"),
        store
            .append_history(&"s".repeat(64 * 1024 + 1), "read", "succeeded")
            .expect_err("sql"),
        store
            .append_history("SELECT 1", &"k".repeat(33), "succeeded")
            .expect_err("kind"),
    ];
    for error in &errors {
        let text = error.to_string();
        assert!(!text.is_empty());
        assert!(!text.contains(&unique), "absolute path leaked: {text:?}");
        assert!(!text.contains(&temp_root), "temp root leaked: {text:?}");
    }
}
