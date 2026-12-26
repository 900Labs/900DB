//! 900DB application core: testable SQLite session management.
//!
//! A thin, Tauri-free composition layer over the M0-05 supervisor and the
//! M0-07 SQLite adapter. It owns one [`Supervisor`] (session/operation
//! state) plus the live engine connections, and exposes a small,
//! synchronous, easily-testable surface (`connect_sqlite`, reads, and — as
//! of SPRINT-023b — the DEC-0003 gated mutation flow:
//! `request_change_session` / `leave_change_session` /
//! `review_statement` / `execute_mutation`, hardened in SPRINT-024).
//!
//! Boundary rules preserved (see AGENTS.md + DEC-0003):
//! - Read-only is the default: every connected session is read-only by
//!   construction (the connection is opened `SQLITE_OPEN_READ_ONLY` and the
//!   supervisor asserts read-only on `connect_succeeded`). A fresh connect
//!   is ALWAYS read-only; elevation never persists across a new connection.
//! - Writes are natively gated: `execute_mutation` enforces (in order)
//!   session existence, a byte-equal confirmation echo, single-statement
//!   DataWrite/SchemaChange classification, the typed primary-verb word for
//!   destructive statements, a single-use native review bound to the session
//!   and exact SQL, a NATIVE user factor (SPRINT-024 H4 — the
//!   [`ConfirmHook`] blocking dialog; the ONLY place statement text is ever
//!   displayed, never logged), and the supervisor's write-enablement,
//!   concurrency cap, and lane rules on the LIVE path (M3) — ALL natively
//!   (the renderer is convenience only and is never trusted). Every refusal
//!   is a distinct, actionable, redacted [`AppError`]; statement text is
//!   never echoed into errors.
//! - Elevation is session-scoped and swaps the connection in place:
//!   `request_change_session` prepares a read-write open WITHOUT create and
//!   publishes it with the supervisor mode; `leave_change_session` publishes
//!   a read-only connection with the demotion. File permissions govern the
//!   read-write open. Elevation requires native confirmation (H4).
//! - Export paths are native-bound (SPRINT-024 H2): the export target is
//!   chosen ONLY in the OS save dialog opened INSIDE [`Db900App`]
//!   ([`SaveDialogHook`]); the renderer never transmits a path, a user
//!   cancel is an honest [`ExportOutcome::Cancelled`], and the exported SQL
//!   is natively classified first (M5: single-statement read-only only).
//! - Closing is total (SPRINT-024 H3): [`Db900App::close_session`] drives
//!   the supervisor close transition, kills elevation, interrupts any
//!   running statement, and removes the connection from the session table;
//!   post-close lookups fail and a fresh connect is a fresh session.
//! - No secrets/URIs leak: the engine path is treated as untrusted input; a
//!   SQLite URI query string (`file:...?mode=`) is rejected before it reaches
//!   the engine (the adapter enforces the same rule defense-in-depth).
//! - Local state (SPRINT-026 / M1 packet 9 part 2): the app may own ONE
//!   `db900db-meta` store (opened by [`Db900App::with_meta_dir`] from a
//!   native-only directory such as `app_data_dir`; the resolved path never
//!   crosses IPC). The store is non-secret by construction. An open failure
//!   DEGRADES honestly: sessions and queries are unaffected and every
//!   persistence method returns the distinct "local state unavailable"
//!   refusal. Executed-statement history is recorded NATIVELY on the
//!   execute paths (kind from the REAL classifier; reviews and requests
//!   refused before execution admission record NOTHING) and is best-effort — an
//!   append failure never fails the user's operation. There is NO API that
//!   lets the renderer append history; restoring a draft never executes
//!   anything (that UI is part 2b).
//! - No async runtime, no tokio: interior mutability is plain `std::sync::Mutex`.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use db900db_connectors::{
    BatchResult, ContractError, DatabaseObject, DbValue, EngineAdapter, EngineId, Envelope,
    ErrorCategory, ExecuteRequest, Interrupt, Limits, ObjectKind, Row, DEFAULT_LIMITS,
};
use db900db_core::operation::{OperationKind, OperationLane, OperationState, TerminalState};
use db900db_core::session::SessionMode;
#[cfg(test)]
use db900db_core::session::SessionState;
use db900db_core::supervisor::Supervisor;
use db900db_core::{ConcurrencyBudget, Generation, OperationId, SessionId, SupervisorError};
use db900db_export::{CsvEncoder, ExportError, NdjsonEncoder, RowEncoder, StreamingWriter};
use db900db_meta::{store::DB_FILE_NAME, HistoryEntry, MetaError, MetaStore};
use db900db_sqlite::browse::{
    compile_browse, BrowseOffsets, BrowseSpec, SortDirection, BROWSE_PAGE_SIZE,
};
use db900db_sqlite::classify::{classify, StatementClass};
use db900db_sqlite::value::value_ref_to_dbvalue;
use db900db_sqlite::SqliteAdapter;
use db900db_sqlite::SqliteInterruptHandle;
use db900db_sqlite::SqliteProfile;

#[path = "app/export_target.rs"]
mod export_target;
use export_target::{ExportProtection, SqliteFileFamily};

/// The concrete read-only connection type, consumed from the adapter's
/// associated type (so the desktop shell does not name `rusqlite` directly —
/// `rusqlite` enters the runtime graph only transitively via the adapter).
type DbConnection = <SqliteAdapter as EngineAdapter>::Connection;

/// Keep the registered file family alive until after SQLite closes. Closing
/// a session can detach its connection while a worker still holds a reference.
struct SessionConnection {
    sqlite: DbConnection,
    _export_protection: Option<Arc<SqliteFileFamily>>,
}

impl SessionConnection {
    fn new(sqlite: DbConnection, path: &str, protection: &mut ExportProtection) -> Self {
        let files = protection.register(path, sqlite.path());
        Self {
            sqlite,
            _export_protection: files,
        }
    }
}

/// A bounded, actionable application error. Messages are descriptive and
/// redaction-safe: a [`ContractError`] is converted via its already-redacted
/// `redacted_message`, never the raw driver text.
#[derive(Debug)]
pub struct AppError {
    message: String,
    cancelled: bool,
}

impl AppError {
    fn new(message: String) -> Self {
        Self {
            message,
            cancelled: false,
        }
    }

    fn cancelled(message: &str) -> Self {
        Self {
            message: message.into(),
            cancelled: true,
        }
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AppError {}

impl From<db900db_connectors::ContractError> for AppError {
    fn from(err: db900db_connectors::ContractError) -> Self {
        sqlite_error("connect", err)
    }
}

impl From<db900db_core::SupervisorError> for AppError {
    fn from(err: db900db_core::SupervisorError) -> Self {
        AppError::new(format!("supervisor: {err}"))
    }
}

/// One bounded query result (columns from the engine, rows, honest truncation).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct QueryResult {
    /// Engine-reported column names, in result order. Untrusted text.
    pub columns: Vec<String>,
    /// Typed rows (positional cells). At most the adapter batch ceilings.
    pub rows: Vec<Vec<DbValue>>,
    /// `true` when the adapter hit the row or byte ceiling and more rows exist.
    pub truncated: bool,
    /// Only preview replies with a single-use token support another pull.
    pub next_token: Option<String>,
}

impl From<BatchResult> for QueryResult {
    fn from(batch: BatchResult) -> Self {
        Self {
            columns: batch.columns,
            rows: batch.envelope.rows.into_iter().map(|r| r.values).collect(),
            truncated: batch.truncated,
            next_token: None,
        }
    }
}

/// Inputs for one generated browse page (IPC + app core).
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct BrowsePageRequest {
    pub object_name: String,
    pub filter_column: Option<String>,
    pub filter_value: Option<String>,
    pub sort_column: Option<String>,
    pub sort_direction: Option<String>,
    pub page: u64,
}

/// One browse page of up to 100 rows. Offset paging is labeled `unstable`; the total
/// is never computed.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct BrowsePage {
    pub object_name: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<DbValue>>,
    pub page: u64,
    pub page_size: u32,
    /// `true` when another page may exist after this one.
    pub truncated: bool,
    /// Always `"unstable"` in this build (offset paging, no keyset).
    pub paging: String,
    /// Always `false` — browse never runs `COUNT(*)`.
    pub total_known: bool,
}

/// The honest outcome of opening a SQLite file: a user cancel of the native
/// open dialog is NOT an error (same contract as [`ExportOutcome`]).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ConnectOutcome {
    /// The user cancelled the native open dialog; no session was created.
    Cancelled,
    /// A read-only session was opened on the user-chosen file.
    Connected { session: SessionInfo },
}

/// A snapshot of a session returned across the API boundary.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SessionInfo {
    /// Opaque session identifier (rendered from the supervisor's opaque
    /// [`SessionId`]). Treated as an untrusted, opaque handle by callers.
    pub session_id: String,
    /// The engine identity tag (`"sqlite"` for a SQLite session).
    pub engine: String,
    /// Whether the session may write. Always `false` for a freshly connected
    /// SQLite session (read-only is the default, NORTH-STAR invariant).
    pub read_only: bool,
}

/// Names-only discover result. Columns load on expand.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct DiscoverResult {
    pub objects: Vec<ObjectInfo>,
    pub truncated: bool,
}

/// A discovered database object with its columns (an app-core snapshot of an
/// adapter [`DatabaseObject`] + its [`ObjectDescriptor`]). Field values are
/// engine-supplied and therefore treated as untrusted text.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ObjectInfo {
    /// Unqualified object name (e.g. `synthetic_widgets`).
    pub name: String,
    /// Object kind label: `"table"` or `"view"`.
    pub kind: String,
    /// Columns in declaration order.
    pub columns: Vec<ColumnInfo>,
}

/// One column of a discovered object.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ColumnInfo {
    /// Column name (engine-supplied, untrusted text).
    pub name: String,
    /// Declared type / affinity text as reported by the engine (e.g.
    /// `INTEGER`, `TEXT`, `BLOB`). Engine-supplied, untrusted.
    pub type_affinity: String,
}

/// The format for an export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ExportFormat {
    /// Spreadsheet-safe CSV (formula neutralization default).
    Csv,
    /// Typed NDJSON preserving the mapped SQLite values.
    Ndjson,
}

/// A summary of a completed export.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ExportSummary {
    pub rows_written: u64,
    pub bytes_written: u64,
    pub format: ExportFormat,
    pub truncated: bool,
}

/// A display-oriented classification snapshot of ONE statement for the
/// Confirmation dialog data for one statement. For writes, the native core
/// retains the exact reviewed SQL in its originating session.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct StatementReview {
    /// Opaque, single-use identifier for a reviewable write or schema change.
    pub review_id: Option<String>,
    /// Statement class tag (serde snake_case): `"read_only"`,
    /// `"data_write"`, `"schema_change"`, `"admin"`, or `"unknown"`.
    pub class: String,
    /// The keyword-table primary verb (canonical uppercase), or `None` for
    /// the `unknown` class (SPRINT-023a INFO whitelist fix: an unknown
    /// statement's leading word is arbitrary user text and must never
    /// surface as classifier evidence).
    pub primary_verb: Option<String>,
    /// True when any significant token follows the first statement (the
    /// input is rejected by every execution path, never split).
    pub multi_statement: bool,
    /// True when the SQLite classifier requires a typed primary verb,
    /// including inserts with a row-replacing conflict action.
    pub destructive: bool,
}

/// The outcome of one gated mutation execution (`execute_mutation`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct MutationOutcome {
    /// Rows the engine reports as changed by the statement.
    pub rows_affected: u64,
}

/// One executed-statement history row for the IPC boundary (SPRINT-026):
/// a serde-shaped copy of the meta crate's [`HistoryEntry`]. Carries ONLY
/// the user's own statement text, the native classifier kind tag, the
/// native outcome tag, and the execution time — no credential-, path-, or
/// connection-shaped field exists on the type (non-secret by construction).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct HistoryRecord {
    pub sql: String,
    pub kind: String,
    pub outcome: String,
    pub executed_at: i64,
}

impl From<HistoryEntry> for HistoryRecord {
    fn from(entry: HistoryEntry) -> Self {
        HistoryRecord {
            sql: entry.sql,
            kind: entry.kind,
            outcome: entry.outcome,
            executed_at: entry.executed_at,
        }
    }
}

/// What the NATIVE user factor is being asked to confirm (SPRINT-024 H4).
///
/// A [`ConfirmHook`] receives one of these and answers yes/no. The variant
/// payload is Rust-side state: it never crosses IPC, and there is no command
/// that can set or answer a hook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirmation {
    /// "Enable write mode for this session?" — an explicit yes/no warning
    /// shown BEFORE any elevation state changes. `file_label` is the file
    /// name (not a UNC/URI) so the human knows which database would become
    /// writable. It is dialog-only and never logged.
    Elevation { file_label: String },
    /// "Run this exact statement?" — the native mutation dialog. `sql` is
    /// the EXACT statement text, displayed for human verification in the
    /// dialog ONLY (the one place statement text is ever rendered; it is
    /// never logged, recorded, or echoed into an error). `verb` and
    /// `destructive` are classifier-owned evidence for the dialog wording.
    Mutation {
        /// Native dialog only, so files with identical names remain distinguishable.
        database_path: String,
        sql: String,
        verb: String,
        destructive: bool,
    },
}

/// The native blocking-confirmation hook (default: `rfd` message dialogs).
pub type ConfirmHook = Arc<dyn Fn(&Confirmation) -> bool + Send + Sync>;

/// The native blocking save-dialog hook (default: `rfd::FileDialog`). Takes
/// a suggested default file name and returns the user-chosen path, or `None`
/// when the user cancelled (SPRINT-024 H2: the export target is chosen here
/// — inside the native core — never by the renderer).
pub type SaveDialogHook = Arc<dyn Fn(&str) -> Option<PathBuf> + Send + Sync>;

/// The native blocking open-dialog hook (default: `rfd::FileDialog`).
/// Returns the user-chosen database path, or `None` when the user cancelled.
/// The renderer never transmits a path; connect is pick+open in one command.
pub type OpenDialogHook = Arc<dyn Fn() -> Option<PathBuf> + Send + Sync>;

/// The honest outcome of an export (SPRINT-024 H2): a user cancel of the
/// native save dialog is NOT an error.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ExportOutcome {
    /// The user cancelled the native save dialog; nothing was written.
    Cancelled,
    /// The export finalized at the user-chosen path.
    Completed { summary: ExportSummary },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CancellationTarget {
    Legacy,
    Preview(u64),
    Request(u64),
}

impl CancellationTarget {
    fn for_preview(preview_id: Option<u64>) -> Self {
        preview_id.map_or(Self::Legacy, Self::Preview)
    }
}

/// A supervised operation can be waiting for SQLite or native confirmation.
/// Only the owner of the SQLite connection has an interrupt handle.
#[derive(Clone)]
struct ActiveOperation {
    operation: OperationId,
    generation: Generation,
    lane: OperationLane,
    write_revision: Option<u64>,
    target: CancellationTarget,
    cancel: Arc<AtomicBool>,
}

impl ActiveOperation {
    fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }

    fn check_cancellation(&self) -> Result<(), AppError> {
        if self.is_cancelled() {
            return Err(AppError::cancelled(
                "operation cancelled before SQLite execution",
            ));
        }
        Ok(())
    }
}

/// A live engine connection owned by a session. The table lock is dropped
/// before these locks. If held together, acquire them in this order:
/// SQLite connection, session state, supervisor. Cancel and close only
/// need the last two. Native dialogs run without any of these locks.
struct SessionEntry {
    /// The supervisor's typed session id (the sessions-map key is its
    /// `Debug` string form).
    session: SessionId,
    /// The database path the session was opened with. Untrusted input, kept
    /// private to the native core; used only to re-open connections for
    /// elevation/demotion (never surfaced in errors).
    path: String,
    state: Mutex<SessionActivity>,
}

/// Excludes worker admission while a synchronous schema or mode command can
/// use SQLite. Holding this reservation never holds a mutex across the command.
struct SynchronousConnectionAccess(Arc<SessionEntry>);

impl Drop for SynchronousConnectionAccess {
    fn drop(&mut self) {
        if let Ok(mut state) = self.0.state.lock() {
            state.synchronous_connection_accesses -= 1;
        }
    }
}

impl SessionEntry {
    fn activity(&self) -> MutexGuard<'_, SessionActivity> {
        self.state.lock().expect("session state mutex poisoned")
    }
}

#[derive(Clone, Copy)]
enum WorkerKind {
    Preview,
    BrowseOrExport,
    Mutation(OperationKind),
}

// Tauri can dispatch synchronous Cancel before polling an async command.
// Store exact IDs only. A future Cancel must not advance the request watermark.
const EARLY_CANCEL_LIMIT: usize = 8;

struct SessionActivity {
    /// Close takes the connection out of the session. A worker that already
    /// holds a reference must recheck this slot before using SQLite.
    connection: Option<Arc<Mutex<SessionConnection>>>,
    interactive: Option<ActiveOperation>,
    metadata: Option<ActiveOperation>,
    synchronous_connection_accesses: usize,
    /// Set only while the interactive lane belongs to a blocking worker.
    worker: Option<WorkerKind>,
    /// One watermark shared by Browse, Export and mutations. Keep it even
    /// after a request fails so its ID cannot be assigned to different work.
    latest_request_id: u64,
    request_cancelled_before_admission: bool,
    early_cancels: Vec<u64>,
    /// Published and cleared while holding the SQLite connection lock.
    sqlite_owner: Option<(OperationId, SqliteInterruptHandle)>,
    mode_revision: u64,
    /// Pull-protocol cursor for `start_query` / `next_batch`. Owned natively
    /// (sql + skip counts); rusqlite rows are never held across IPC.
    preview: PreviewState,
    browse_offsets: BrowseOffsets,
    /// One bounded statement per session, replaced by the next review.
    pending_write: Option<PendingWriteReview>,
    /// The most recently started operation id (test observation of supervisor
    /// transitions only; never read by production paths).
    #[cfg(test)]
    last_op: Option<OperationId>,
}

impl SessionActivity {
    fn connection(&self) -> Result<&Arc<Mutex<SessionConnection>>, AppError> {
        self.connection
            .as_ref()
            .ok_or_else(|| AppError::new("unknown session".into()))
    }

    fn check_request(&self, target: CancellationTarget) -> Result<(), AppError> {
        if let CancellationTarget::Request(id) = target {
            if id != self.latest_request_id {
                return Err(AppError::new(
                    "operation request was superseded; try again".into(),
                ));
            }
            if self.request_cancelled_before_admission {
                return Err(AppError::cancelled(
                    "operation cancelled before SQLite execution",
                ));
            }
        }
        Ok(())
    }

    fn lane(&mut self, lane: OperationLane) -> &mut Option<ActiveOperation> {
        match lane {
            OperationLane::Interactive => &mut self.interactive,
            OperationLane::Metadata => &mut self.metadata,
        }
    }
}

struct PendingWriteReview {
    id: String,
    sql: String,
}

/// Keep at most one continuation per session. Its generation changes when
/// the token is consumed or the preview is discarded.
#[derive(Default)]
struct PreviewState {
    generation: u64,
    pending: Option<ActiveRead>,
    reviewed: Option<ReviewedPreview>,
    /// The latest pending token retired by Cancel; bounded to one per session.
    cancelled_token: Option<String>,
}

struct ReviewedPreview {
    id: u64,
    state: ReviewedPreviewState,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReviewedPreviewState {
    Ready,
    Cancelled,
    Retired,
}

impl PreviewState {
    fn reset(&mut self) -> u64 {
        self.pending = None;
        self.generation += 1;
        self.generation
    }

    fn token(&self, session_id: &str) -> String {
        format!("{session_id}:{}", self.generation)
    }

    fn check_reviewed_start(&self, preview_id: Option<u64>) -> Result<(), AppError> {
        // Legacy callers may start a read directly. Once a session begins
        // reviewing tagged runs, each tagged start must match its latest review.
        let (Some(id), Some(review)) = (preview_id, self.reviewed.as_ref()) else {
            return Ok(());
        };
        match (id == review.id, review.state) {
            (true, ReviewedPreviewState::Ready) => Ok(()),
            (true, ReviewedPreviewState::Cancelled) => Err(AppError::cancelled(
                "operation cancelled before SQLite execution",
            )),
            _ => Err(AppError::new(
                "query preview request is no longer current; run the query again".into(),
            )),
        }
    }

    fn matching_review(&mut self, preview_id: Option<u64>) -> Option<&mut ReviewedPreview> {
        self.reviewed
            .as_mut()
            .filter(|review| Some(review.id) == preview_id)
    }
}

struct ActiveRead {
    sql: String,
    delivered: usize,
    bytes: usize,
    column_signature: Option<u64>,
    preview_id: Option<u64>,
    history_epoch: u64,
}

/// Holds one dispatch slot until its worker returns or the queued job drops.
/// Closing a session can retire the supervisor operation before that happens.
struct WorkerSlot(Arc<Mutex<ConcurrencyBudget>>);

impl Drop for WorkerSlot {
    fn drop(&mut self) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .release();
    }
}

pub(crate) struct PreparedPreview {
    registration: WorkerRegistration,
    session_id: String,
    generation: u64,
    read: ActiveRead,
}

pub(crate) struct PreparedBrowse {
    registration: WorkerRegistration,
    spec: BrowseSpec,
    history_epoch: u64,
}

pub(crate) struct PreparedExport {
    registration: WorkerRegistration,
    sql: String,
    format: ExportFormat,
}

pub(crate) struct PreparedMutation {
    registration: WorkerRegistration,
    sql: String,
    verb: String,
    destructive: bool,
    history_kind: &'static str,
    history_epoch: u64,
}

struct WorkerRegistration {
    _worker_slot: WorkerSlot,
    entry: Arc<SessionEntry>,
    operation: ActiveOperation,
    supervisor: Arc<Mutex<Supervisor>>,
}

impl Drop for WorkerRegistration {
    fn drop(&mut self) {
        // Normal completion clears the lane. If the task is dropped or unwinds
        // before settlement, only retire this exact operation.
        let Ok(mut state) = self.entry.state.lock() else {
            return;
        };
        let id = self.operation.operation;
        if state
            .interactive
            .as_ref()
            .is_some_and(|active| active.operation == id)
        {
            if let Ok(mut supervisor) = self.supervisor.lock() {
                let _ = supervisor.invalidate(id);
            }
            state.interactive = None;
            state.worker = None;
            if state
                .sqlite_owner
                .as_ref()
                .is_some_and(|(owner, _)| *owner == id)
            {
                state.sqlite_owner = None;
            }
        }
    }
}

/// The 900DB application core.
///
/// Composes one [`Supervisor`] (deterministic session/operation state) with the
/// live SQLite connections. The session table lock is held only briefly.
/// Each session guards its own connection and operation state with
/// `std::sync::Mutex`. The app is `Send + Sync` for Tauri managed state.
///
/// The two native human-input hooks (SPRINT-024 H2/H4) are Rust-side state
/// installed at construction: [`SaveDialogHook`] (the OS save dialog that
/// alone chooses an export target) and [`ConfirmHook`] (the OS confirmation
/// dialog that alone supplies the elevation/mutation user factor). They are
/// never reachable over IPC — no command accepts or mutates a hook; only
/// [`Db900App::new`] wires the native defaults and only the test-only
/// [`Db900App::with_hooks`] replaces them.
pub struct Db900App {
    supervisor: Arc<Mutex<Supervisor>>,
    workers: Arc<Mutex<ConcurrencyBudget>>,
    sessions: Mutex<HashMap<String, Arc<SessionEntry>>>,
    /// Serializes opening SQLite files with the final export check and rename.
    /// Never held while acquiring a connection, session or supervisor lock.
    export_protection: Mutex<ExportProtection>,
    next_review: AtomicU64,
    save_dialog: SaveDialogHook,
    confirm: ConfirmHook,
    open_dialog: OpenDialogHook,
    /// The OPTIONAL local metadata store (SPRINT-026): `None` when the open
    /// failed (honest degradation — see the module docs). One instance per
    /// process; a plain `Mutex` keeps the type `Send + Sync`. The store's
    /// lock is a LEAF: it is never held while acquiring another lock.
    meta: Mutex<Option<MetaStore>>,
    /// Advances with a successful clear under the metadata lock. Pending
    /// workers cannot restore the cleared history.
    history_epoch: AtomicU64,
    /// session-id string -> typed id, so tests can observe supervisor state
    /// even after `close_session` removed the entry (test-only).
    #[cfg(test)]
    session_probe: Mutex<HashMap<String, SessionId>>,
}

impl Default for Db900App {
    fn default() -> Self {
        Self::new()
    }
}

/// The default (native) save-dialog hook: a BLOCKING `rfd` save dialog seeded
/// with the suggested default file name. No network egress; speaks the OS
/// dialog API only.
fn native_save_dialog() -> SaveDialogHook {
    Arc::new(|default_name| {
        rfd::FileDialog::new()
            .set_file_name(default_name)
            .save_file()
    })
}

/// The default (native) confirmation hook: BLOCKING `rfd` message dialogs.
/// The elevation dialog is an explicit yes/no warning; the mutation dialog
/// shows the EXACT statement text (the single place statement text is
/// displayed — it is never logged or echoed anywhere else).
fn native_open_dialog() -> OpenDialogHook {
    Arc::new(|| {
        rfd::FileDialog::new()
            .add_filter("SQLite", &["db", "sqlite", "sqlite3"])
            .pick_file()
    })
}

fn native_confirm() -> ConfirmHook {
    Arc::new(|confirmation| {
        let result = match confirmation {
            Confirmation::Elevation { file_label } => rfd::MessageDialog::new()
                .set_title("900DB")
                .set_description(format!(
                    "Enable write mode for this session?\n\nFile: {file_label}\n\n\
                     Writes will change this database file."
                ))
                .set_level(rfd::MessageLevel::Warning)
                .set_buttons(rfd::MessageButtons::YesNo)
                .show(),
            Confirmation::Mutation {
                database_path,
                sql,
                verb,
                destructive,
            } => {
                let caution = if *destructive {
                    format!("This {verb} statement is destructive.")
                } else {
                    format!("This {verb} statement changes the database.")
                };
                rfd::MessageDialog::new()
                    .set_title("900DB — confirm statement")
                    .set_description(format!(
                        "Database: {database_path}\n\nRun this exact statement?\n\n{sql}\n\n{caution} \
                         Verify the statement text before confirming."
                    ))
                    .set_level(rfd::MessageLevel::Warning)
                    .set_buttons(rfd::MessageButtons::OkCancel)
                    .show()
            }
        };
        matches!(
            result,
            rfd::MessageDialogResult::Yes | rfd::MessageDialogResult::Ok
        )
    })
}

impl Db900App {
    /// A new app: a supervisor with the runtime-derived concurrency cap and the
    /// M0-04 default limits, an empty session table, and the NATIVE human-input
    /// hooks (OS save dialog + OS confirmation dialogs). NO local metadata
    /// store: persistence methods return the distinct honest refusal.
    pub fn new() -> Self {
        Self::with_parts(
            native_save_dialog(),
            native_confirm(),
            native_open_dialog(),
            None,
        )
    }

    /// A new app with its local metadata store opened from `dir` (SPRINT-026 /
    /// M1 packet 9 part 2). The 025 engine handles migrations, backup, and
    /// recovery internally. Open FAILURE degrades honestly — never panics,
    /// never fails: the store stays `None`, sessions and queries are entirely
    /// unaffected, and every persistence method returns the distinct
    /// "local state unavailable" refusal (an honest diagnostic goes to
    /// stderr). `dir` is native-only state (e.g. `app_data_dir`) and never
    /// crosses IPC.
    pub fn with_meta_dir(dir: &Path) -> Self {
        Self::with_parts(
            native_save_dialog(),
            native_confirm(),
            native_open_dialog(),
            Some(dir),
        )
    }

    /// Test-only constructor with deterministic hooks AND a metadata store
    /// from `dir` (the same honest degradation as [`Db900App::with_meta_dir`]).
    /// Compiled out of the shipped binary; no IPC surface can reach it.
    /// (`dead_code` allowed: it serves the integration suites, which compile
    /// this module via `#[path]`; the bin's own cfg(test) module does not
    /// call it.)
    #[cfg(test)]
    #[allow(dead_code)]
    pub fn with_hooks_and_meta_dir(
        save_dialog: SaveDialogHook,
        confirm: ConfirmHook,
        dir: &Path,
    ) -> Self {
        Self::with_parts(save_dialog, confirm, native_open_dialog(), Some(dir))
    }

    /// Test-only constructor with deterministic hooks (SPRINT-024 H2/H4).
    /// Compiled out of the shipped binary; no IPC surface can reach it.
    #[cfg(test)]
    pub fn with_hooks(save_dialog: SaveDialogHook, confirm: ConfirmHook) -> Self {
        Self::with_parts(save_dialog, confirm, native_open_dialog(), None)
    }

    /// Test-only constructor including a scripted open dialog (native-only
    /// connect path). Compiled out of the shipped binary.
    #[cfg(test)]
    #[allow(dead_code)]
    pub fn with_open_dialog(
        save_dialog: SaveDialogHook,
        confirm: ConfirmHook,
        open_dialog: OpenDialogHook,
    ) -> Self {
        Self::with_parts(save_dialog, confirm, open_dialog, None)
    }

    /// The single struct constructor.
    fn with_parts(
        save_dialog: SaveDialogHook,
        confirm: ConfirmHook,
        open_dialog: OpenDialogHook,
        meta_dir: Option<&Path>,
    ) -> Self {
        let meta = meta_dir.and_then(|dir| match MetaStore::open(dir) {
            Ok(outcome) => Some(outcome.store),
            Err(e) => {
                eprintln!("900DB: local metadata store unavailable: {e}");
                None
            }
        });
        let workspace = meta_dir.map(|dir| dir.join(DB_FILE_NAME));
        Db900App {
            supervisor: Arc::new(Mutex::new(Supervisor::new())),
            workers: Arc::new(Mutex::new(ConcurrencyBudget::from_runtime())),
            sessions: Mutex::new(HashMap::new()),
            export_protection: Mutex::new(ExportProtection::new(workspace.as_deref())),
            next_review: AtomicU64::new(1),
            save_dialog,
            confirm,
            open_dialog,
            meta: Mutex::new(meta),
            history_epoch: AtomicU64::new(0),
            #[cfg(test)]
            session_probe: Mutex::new(HashMap::new()),
        }
    }

    /// Open a SQLite database read-only and register a supervisor session for it.
    ///
    /// 1. Reject a SQLite URI query string on the path (unless it is the
    ///    reserved `:memory:` pseudo-path). Defense-in-depth with the adapter's
    ///    own `reject_uri_query`.
    /// 2. Open read-only and read SQLite's schema version before reporting
    ///    success. Opening the file handle alone does not read its header.
    /// 3. Create a supervisor session tagged with the engine, drive it through
    ///    `begin_connect` -> `connect_succeeded` (Connected, read-only asserted).
    /// 4. Store the connection keyed by the opaque session id.
    /// 5. Return a [`SessionInfo`] snapshot.
    pub fn connect_sqlite(&self, path: &str) -> Result<SessionInfo, AppError> {
        // (1) Reject URI query strings up front. `:memory:` is the only reserved
        // pseudo-path. Mirrors the adapter so the rejection is attributable here
        // and the engine never sees a `file:...?mode=`.
        reject_untrusted_sqlite_path(path)?;

        // (2) Open read-only via the REAL adapter. The adapter also rejects a
        // `?` in non-`:memory:` paths, so this is redundant-but-safe.
        let profile = SqliteProfile::new(path);
        let connection = {
            let mut protection = self.lock_export_protection();
            let sqlite = SqliteAdapter::open(&profile)?;
            SessionConnection::new(sqlite, path, &mut protection)
        };
        // SQLite defers its first database read. Refuse an unreadable file
        // before the renderer retires the working session it would replace.
        connection
            .sqlite
            .query_row("PRAGMA main.schema_version", [], |row| row.get::<_, i64>(0))
            .map_err(|err| sqlite_error("open", db900db_sqlite::error::normalize(err)))?;

        // (3) Supervisor session: create tagged, then Connecting -> Connected.
        let mut supervisor = self.supervisor.lock().expect("supervisor mutex poisoned");
        let session = supervisor.create_session_with_engine(EngineId::Sqlite);
        supervisor.begin_connect(session)?;
        supervisor.connect_succeeded(session)?;

        // Read-only is the default for a freshly connected session. Confirm it
        // against the supervisor rather than assuming it.
        let read_only = supervisor.session_mode(session) == Some(SessionMode::ReadOnly);
        drop(supervisor);

        // (4) Store the connection under the opaque session id string.
        let session_id = format!("{session:?}");
        self.sessions
            .lock()
            .expect("sessions mutex poisoned")
            .insert(
                session_id.clone(),
                Arc::new(SessionEntry {
                    session,
                    path: path.to_string(),
                    state: Mutex::new(SessionActivity {
                        connection: Some(Arc::new(Mutex::new(connection))),
                        interactive: None,
                        metadata: None,
                        synchronous_connection_accesses: 0,
                        worker: None,
                        latest_request_id: 0,
                        request_cancelled_before_admission: false,
                        early_cancels: Vec::new(),
                        sqlite_owner: None,
                        mode_revision: 0,
                        preview: PreviewState::default(),
                        browse_offsets: BrowseOffsets::default(),
                        pending_write: None,
                        #[cfg(test)]
                        last_op: None,
                    }),
                }),
            );
        #[cfg(test)]
        self.session_probe
            .lock()
            .expect("session probe mutex poisoned")
            .insert(session_id.clone(), session);

        // (5) Snapshot for the caller.
        Ok(SessionInfo {
            session_id,
            engine: ENGINE_SQLITE.to_string(),
            read_only,
        })
    }

    /// Open a SQLite file chosen ONLY by the user in the native open dialog
    /// (no renderer path parameter). A dialog cancel is
    /// [`ConnectOutcome::Cancelled`], not an error.
    pub fn connect_sqlite_from_dialog(&self) -> Result<ConnectOutcome, AppError> {
        let Some(path) = (self.open_dialog)() else {
            return Ok(ConnectOutcome::Cancelled);
        };
        let path = path.to_string_lossy();
        let session = self.connect_sqlite(path.as_ref())?;
        Ok(ConnectOutcome::Connected { session })
    }

    /// Apply to synchronous IPCs that can otherwise wait for a worker's SQLite
    /// connection on the WebView dispatcher. Worker admission checks the same
    /// state lock, so it cannot acquire the connection after this check.
    pub(crate) fn with_synchronous_connection<T>(
        &self,
        session_id: &str,
        run: impl FnOnce() -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        let entry = self.session_entry(session_id)?;
        {
            let mut state = entry.activity();
            state.connection()?;
            if let Some(worker) = state.worker {
                let message = match worker {
                    WorkerKind::Preview => "A query preview is in progress.",
                    WorkerKind::BrowseOrExport => "A Browse or Export request is in progress.",
                    WorkerKind::Mutation(_) => "A reviewed write is in progress.",
                };
                return Err(AppError::new(format!(
                    "{message} Cancel it or wait for it to finish, then try again."
                )));
            }
            state.synchronous_connection_accesses += 1;
        }
        let _access = SynchronousConnectionAccess(entry);
        run()
    }

    /// Enumerate the user-visible objects (tables/views) of a connected session.
    ///
    /// Names and kinds only — columns load on expand via [`Self::describe_object`].
    /// Runs as a supervised **metadata** operation so it shares the lane/cap
    /// rules and does not steal the interactive query lane. Oversized names
    /// are skipped; the list is capped at [`OBJECT_LIST_ABSOLUTE`].
    pub fn discover(&self, session_id: &str) -> Result<DiscoverResult, AppError> {
        let entry = self.session_entry(session_id)?;
        self.run_supervised(
            &entry,
            OperationLane::Metadata,
            OperationKind::Read,
            CancellationTarget::Legacy,
            |conn, _| {
                let objects = SqliteAdapter
                    .discover(conn)
                    .map_err(|e| sqlite_error("discover", e))?;
                let mut out = Vec::new();
                let mut truncated = objects.len() > OBJECT_LIST_ABSOLUTE;
                for obj in objects.into_iter().take(OBJECT_LIST_ABSOLUTE) {
                    if obj.name.len() > OBJECT_NAME_MAX || obj.name.is_empty() {
                        truncated = true;
                        continue;
                    }
                    let kind = match obj.kind {
                        ObjectKind::Table => "table",
                        ObjectKind::View => "view",
                    }
                    .to_string();
                    out.push(ObjectInfo {
                        name: obj.name,
                        kind,
                        columns: Vec::new(),
                    });
                }
                Ok(DiscoverResult {
                    objects: out,
                    truncated,
                })
            },
        )
    }

    /// Load columns for ONE already-listed object (lazy tree expand).
    ///
    /// Supervised on the metadata lane. The name is untrusted; it is bounded
    /// and passed to the adapter's quoted `PRAGMA table_xinfo` path.
    pub fn describe_object(&self, session_id: &str, name: &str) -> Result<ObjectInfo, AppError> {
        if name.is_empty() || name.len() > OBJECT_NAME_MAX {
            return Err(AppError::new(
                "describe refused: object name is empty or exceeds the name ceiling".to_string(),
            ));
        }
        let entry = self.session_entry(session_id)?;
        let name = name.to_string();
        self.run_supervised(
            &entry,
            OperationLane::Metadata,
            OperationKind::Read,
            CancellationTarget::Legacy,
            |conn, _| {
                let obj = DatabaseObject {
                    name: name.clone(),
                    kind: ObjectKind::Table,
                    schema: Some("main".to_string()),
                };
                let descriptor = SqliteAdapter
                    .describe(conn, &obj)
                    .map_err(|e| sqlite_error("describe", e))?;
                let mut columns = Vec::new();
                for col in descriptor.columns.into_iter().take(COLUMN_LIST_ABSOLUTE) {
                    if col.name.len() > OBJECT_NAME_MAX {
                        continue;
                    }
                    columns.push(ColumnInfo {
                        name: col.name,
                        type_affinity: col.declared_type,
                    });
                }
                Ok(ObjectInfo {
                    name,
                    kind: "table".to_string(),
                    columns,
                })
            },
        )
    }

    /// Execute one bounded read query and return its rows as typed cells.
    ///
    /// Read-only is enforced in layers (DEC-0003 + AGENTS.md "client-side
    /// classification is a safety aid, not an authorization boundary"):
    /// 1. The SQL is run through the REAL M1 tokenizer classifier
    ///    ([`classify_operation_kind`]; SPRINT-023a core). Write/DDL/admin
    ///    verbs, multi-statement input, and anything unclassifiable (per
    ///    "unknown fails into the stricter mutation barrier") map to a kind
    ///    that `requires_write()` and are refused here with a message that is
    ///    honest in EVERY session mode (L1: it never claims the session is
    ///    read-only — an elevated session is still refused here and pointed
    ///    at the reviewed mutation flow).
    /// 2. The read runs as a SUPERVISED operation (SPRINT-024 M3):
    ///    `start_operation` -> Running -> Completed/Failed, so the
    ///    supervisor's connected-state, lane, and concurrency rules are
    ///    enforced on the live path.
    /// 3. The adapter classifies the SQL before preparation and checks that
    ///    SQLite marked the compiled statement read-only, even on an elevated session.
    /// 4. The adapter enforces the M0-04 [`Limits`] (rows/bytes/cell/depth).
    ///
    /// Returns the typed rows as `Vec<Vec<DbValue>>` (positional cells).
    pub fn execute_query(&self, session_id: &str, sql: &str) -> Result<QueryResult, AppError> {
        if sql.len() > DEFAULT_LIMITS.cell_string_max {
            return Err(AppError::new(
                "query refused: statement text exceeds the bounded-input ceiling".to_string(),
            ));
        }
        let kind = classify_operation_kind(sql);
        if kind.requires_write() {
            return Err(AppError::new(
                "query refused: only single read-only statements run on the query path; \
                 use the reviewed mutation flow for data writes and schema changes"
                    .to_string(),
            ));
        }

        let entry = self.session_entry(session_id)?;
        let operation = {
            let mut state = entry.activity();
            let operation = self.start_read_operation(&entry, &mut state, None)?;
            state.preview.reset();
            operation
        };
        let result = self.run_registered(&entry, &operation, |active| {
            self.read_batch(&entry, active, sql, 0, &DEFAULT_LIMITS)
        })?;
        // SPRINT-026: record the executed read NATIVELY (no exception for
        // `:memory:` sessions — every executed statement counts; local,
        // capped, clearable). Refused queries above recorded NOTHING. The
        // append is best-effort: it can never fail the user's query.
        self.record_history(sql, HISTORY_KIND_READ, HISTORY_OUTCOME_SUCCEEDED, None);
        Ok(result.into())
    }

    /// Register the first pull before dispatching any blocking work.
    pub(crate) fn prepare_start_preview(
        &self,
        session_id: &str,
        sql: String,
        preview_id: Option<u64>,
    ) -> Result<PreparedPreview, AppError> {
        if sql.len() > DEFAULT_LIMITS.cell_string_max {
            return Err(AppError::new(
                "query refused: statement text exceeds the bounded-input ceiling".to_string(),
            ));
        }
        let kind = classify_operation_kind(&sql);
        if kind.requires_write() {
            return Err(AppError::new(
                "query refused: only single read-only statements run on the query path; \
                 use the reviewed mutation flow for data writes and schema changes"
                    .to_string(),
            ));
        }

        let entry = self.session_entry(session_id)?;
        let mut state = entry.activity();
        state.connection()?;
        state.preview.check_reviewed_start(preview_id)?;
        let registration = self.admit_worker(
            &entry,
            &mut state,
            WorkerKind::Preview,
            CancellationTarget::for_preview(preview_id),
        )?;
        if let Some(review) = state.preview.matching_review(preview_id) {
            review.state = ReviewedPreviewState::Retired;
        }
        let generation = state.preview.reset();
        let read = ActiveRead {
            sql,
            delivered: 0,
            bytes: 0,
            column_signature: None,
            preview_id,
            history_epoch: self.history_epoch.load(Ordering::Relaxed),
        };
        drop(state);
        Ok(PreparedPreview {
            registration,
            session_id: session_id.to_owned(),
            generation,
            read,
        })
    }

    /// Consume exactly the continuation issued for this session and batch.
    /// A delayed or duplicate request cannot advance a newer preview.
    pub(crate) fn prepare_next_batch(
        &self,
        session_id: &str,
        token: &str,
    ) -> Result<PreparedPreview, AppError> {
        let entry = self.session_entry(session_id)?;
        let mut state = entry.activity();
        state.connection()?;
        if state.preview.cancelled_token.as_deref() == Some(token) {
            return Err(AppError::cancelled("query preview cancelled"));
        }
        if state.preview.pending.is_none() {
            return Err(AppError::new(
                "no remaining batch: start a query first".into(),
            ));
        }
        if token != state.preview.token(session_id) {
            return Err(AppError::new(
                "stale preview request: the query has changed".into(),
            ));
        }
        let preview_id = state
            .preview
            .pending
            .as_ref()
            .and_then(|read| read.preview_id);
        let admission = self.admit_worker(
            &entry,
            &mut state,
            WorkerKind::Preview,
            CancellationTarget::for_preview(preview_id),
        );
        let read = state
            .preview
            .pending
            .take()
            .expect("pending preview checked above");
        let generation = state.preview.reset();
        drop(state);
        match admission {
            Ok(registration) => Ok(PreparedPreview {
                registration,
                session_id: session_id.to_owned(),
                generation,
                read,
            }),
            Err(error) => {
                // A failed pull ends the renderer's Run. Retire this token
                // with one terminal outcome even when SQLite was never started.
                self.record_preview_history(&read, HISTORY_OUTCOME_FAILED);
                Err(error)
            }
        }
    }

    /// Reserve both the shared dispatch slot and this session's interactive
    /// lane before queueing work. The registration owns both until settlement.
    fn admit_worker(
        &self,
        entry: &Arc<SessionEntry>,
        state: &mut SessionActivity,
        worker: WorkerKind,
        target: CancellationTarget,
    ) -> Result<WorkerRegistration, AppError> {
        state.check_request(target)?;
        if state.synchronous_connection_accesses != 0 {
            return Err(AppError::new(
                "A schema or session mode command is in progress. Wait for it to finish, then try again."
                    .into(),
            ));
        }
        let worker_slot = self.reserve_worker(worker)?;
        let kind = match worker {
            WorkerKind::Preview | WorkerKind::BrowseOrExport => OperationKind::Read,
            WorkerKind::Mutation(kind) => kind,
        };
        let operation =
            self.start_operation(entry, state, OperationLane::Interactive, kind, target)?;
        state.worker = Some(worker);
        Ok(WorkerRegistration {
            entry: Arc::clone(entry),
            operation,
            supervisor: Arc::clone(&self.supervisor),
            _worker_slot: worker_slot,
        })
    }

    fn reserve_worker(&self, worker: WorkerKind) -> Result<WorkerSlot, AppError> {
        let mut budget = self.workers.lock().expect("worker budget poisoned");
        if !budget.try_acquire() {
            let limit = match worker {
                WorkerKind::Preview => "preview worker limit",
                WorkerKind::BrowseOrExport | WorkerKind::Mutation(_) => "shared worker limit",
            };
            return Err(AppError::new(format!(
                "operation refused: the {limit} is reached; wait for a running operation to finish"
            )));
        }
        Ok(WorkerSlot(Arc::clone(&self.workers)))
    }

    /// Each pull re-executes the original SQL and skips delivered rows.
    /// SQLite runs without holding the session state lock.
    pub(crate) fn run_preview(&self, preview: PreparedPreview) -> Result<QueryResult, AppError> {
        let PreparedPreview {
            registration,
            session_id,
            generation,
            mut read,
        } = preview;
        let WorkerRegistration {
            entry, operation, ..
        } = &registration;
        let mut limits = preview_pull_limits();
        let remaining_bytes = limits.preview_byte_cap - read.bytes;
        limits.batch_row_absolute = limits
            .batch_row_absolute
            .min(limits.preview_row_cap - read.delivered);
        limits.batch_byte_absolute = limits.batch_byte_absolute.min(remaining_bytes);
        let batch = operation.check_cancellation().and_then(|()| {
            self.read_batch(entry, operation, &read.sql, read.delivered as u64, &limits)
        });
        let mut result = batch.and_then(|batch| {
            // Pulls can re-run against a changed schema. Match the Query
            // workspace's column check without retaining the column text.
            if !batch.envelope.rows.is_empty() {
                let mut hasher = DefaultHasher::new();
                batch.columns.hash(&mut hasher);
                let columns = hasher.finish();
                if *read.column_signature.get_or_insert(columns) != columns {
                    return Err(AppError::new(
                        "Preview stopped because the result columns changed. Run again to refresh."
                            .into(),
                    ));
                }
            }
            read.bytes += batch.envelope.estimated_encoded_bytes();
            read.delivered += batch.envelope.rows.len();
            Ok(QueryResult::from(batch))
        });
        // Only the adapter's extra-row probe establishes truncation. A
        // short batch with the entire remaining byte budget cannot fit its
        // excluded row on another pull. Never retry a zero-progress batch.
        let can_continue = result.as_ref().is_ok_and(|result| {
            let byte_limited = remaining_bytes == limits.batch_byte_absolute
                && result.rows.len() < limits.batch_row_absolute;
            result.truncated
                && !result.rows.is_empty()
                && !byte_limited
                && read.delivered < limits.preview_row_cap
                && limits.preview_byte_cap.saturating_sub(read.bytes)
                    > Envelope::empty().estimated_encoded_bytes()
        });

        let history = {
            let mut state = entry.activity();
            if operation.is_cancelled() && result.is_ok() {
                result = Err(AppError::cancelled("query preview cancelled"));
            }
            // Settle the preview while it still owns the interactive lane.
            // Close can invalidate this generation, but another query cannot
            // take the lane between settling a batch and saving its token.
            let history = match &mut result {
                _ if state.preview.generation != generation => None,
                Ok(result) if can_continue => {
                    result.next_token = Some(state.preview.token(&session_id));
                    state.preview.pending = Some(read);
                    None
                }
                Ok(_) => Some((read, HISTORY_OUTCOME_SUCCEEDED)),
                Err(error) if error.cancelled => Some((read, HISTORY_OUTCOME_CANCELLED)),
                Err(_) => Some((read, HISTORY_OUTCOME_FAILED)),
            };
            self.finish_registered(&mut state, operation, &result);
            history
        };
        if let Some((read, outcome)) = history {
            self.record_preview_history(&read, outcome);
        }
        result
    }

    /// One generated browse page of up to 100 rows. Identifiers are adapter-quoted;
    /// filter values are bound. Offset paging is labeled unstable. Never
    /// runs `COUNT(*)`.
    #[allow(dead_code)] // Synchronous entry point for the benchmark and native fixtures.
    pub fn browse_page_for_request(
        &self,
        session_id: &str,
        request: BrowsePageRequest,
        request_id: u64,
    ) -> Result<BrowsePage, AppError> {
        let browse = self.prepare_browse_page(session_id, request, request_id)?;
        self.run_browse_page(browse)
    }

    pub(crate) fn prepare_browse_page(
        &self,
        session_id: &str,
        request: BrowsePageRequest,
        request_id: u64,
    ) -> Result<PreparedBrowse, AppError> {
        self.prepare_browse_with_target(
            session_id,
            request,
            CancellationTarget::Request(request_id),
        )
    }

    fn prepare_browse_with_target(
        &self,
        session_id: &str,
        request: BrowsePageRequest,
        target: CancellationTarget,
    ) -> Result<PreparedBrowse, AppError> {
        let history_epoch = self.history_epoch.load(Ordering::Relaxed);
        let entry = self.begin_request(session_id, target)?;
        if request.object_name.is_empty() || request.object_name.len() > OBJECT_NAME_MAX {
            return Err(AppError::new(
                "browse refused: object name is empty or exceeds the name ceiling".to_string(),
            ));
        }
        // Match the column ceiling in describe_object before queueing
        // renderer-supplied names for a blocking worker.
        if [
            request.filter_column.as_deref(),
            request.sort_column.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|name| name.len() > OBJECT_NAME_MAX)
        {
            return Err(AppError::new(
                "browse refused: column name exceeds the name ceiling".into(),
            ));
        }
        let Some(direction) = SortDirection::parse(request.sort_direction.as_deref()) else {
            return Err(AppError::new(
                "browse refused: sort direction must be asc or desc".to_string(),
            ));
        };
        if let Some(value) = request.filter_value.as_deref() {
            if value.len() > DEFAULT_LIMITS.cell_string_max {
                return Err(AppError::new(
                    "browse refused: filter value exceeds the bounded-input ceiling".to_string(),
                ));
            }
        }

        let registration = self.admit_worker(
            &entry,
            &mut entry.activity(),
            WorkerKind::BrowseOrExport,
            target,
        )?;
        let spec = BrowseSpec {
            schema: Some("main".to_string()),
            object_name: request.object_name,
            filter_column: request.filter_column,
            filter_value: request.filter_value,
            sort_column: request.sort_column,
            sort_direction: direction,
            page: request.page,
        };
        Ok(PreparedBrowse {
            registration,
            spec,
            history_epoch,
        })
    }

    pub(crate) fn run_browse_page(&self, browse: PreparedBrowse) -> Result<BrowsePage, AppError> {
        let PreparedBrowse {
            registration,
            spec,
            history_epoch,
        } = browse;
        let WorkerRegistration {
            entry, operation, ..
        } = &registration;
        let (page_result, compiled_sql) = self.run_registered(entry, operation, |active| {
            self.run_sqlite(entry, active, |conn| {
                let obj = DatabaseObject {
                    name: spec.object_name.clone(),
                    kind: ObjectKind::Table,
                    schema: spec.schema.clone(),
                };
                let descriptor = SqliteAdapter
                    .describe(conn, &obj)
                    .map_err(|e| sqlite_error("describe", e))?;
                let compiled = compile_browse(&spec, &descriptor.columns)
                    .map_err(|e| sqlite_error("browse", e))?;
                let mut limits = preview_pull_limits();
                limits.batch_row_absolute = compiled.page_size;
                limits.batch_row_target = compiled.page_size;
                active.check_cancellation()?;
                // The connection serializes reads. Release the session lock
                // while stepping so cancellation and close remain available.
                let mut offsets = std::mem::take(&mut entry.activity().browse_offsets);
                let batch = offsets
                    .read(conn, &compiled, &limits, || active.is_cancelled())
                    .map_err(|e| sqlite_error("browse", e))?;
                entry.activity().browse_offsets = offsets;
                Ok((
                    BrowsePage {
                        object_name: spec.object_name,
                        columns: batch.columns,
                        rows: batch.envelope.rows.into_iter().map(|r| r.values).collect(),
                        page: spec.page,
                        page_size: compiled.page_size as u32,
                        truncated: batch.truncated,
                        paging: compiled.paging.to_string(),
                        total_known: false,
                    },
                    compiled.sql,
                ))
            })
        })?;
        self.record_history(
            &compiled_sql,
            HISTORY_KIND_READ,
            HISTORY_OUTCOME_SUCCEEDED,
            Some(history_epoch),
        );
        Ok(page_result)
    }

    /// Cancel only the named Browse, Export, or mutation request.
    pub fn cancel_request(&self, session_id: &str, request_id: u64) -> Result<(), AppError> {
        validate_request_id(request_id)?;
        let entry = self.session_entry(session_id)?;
        let mut state = entry.activity();
        state.connection()?;
        if let Some(active) = state
            .interactive
            .as_ref()
            .filter(|active| active.target == CancellationTarget::Request(request_id))
        {
            self.cancel_registered(&entry, &state, active);
        } else if request_id == state.latest_request_id {
            state.request_cancelled_before_admission = true;
        } else if request_id > state.latest_request_id && !state.early_cancels.contains(&request_id)
        {
            if state.early_cancels.len() == EARLY_CANCEL_LIMIT {
                return Err(AppError::new(
                    "too many pending cancellation requests; try Cancel again".into(),
                ));
            }
            state.early_cancels.push(request_id);
        }
        Ok(())
    }

    /// A preview can be executing, between pulls, or already superseded.
    /// Never apply its Cancel to a different preview or to a Browse read.
    pub fn cancel_matching(
        &self,
        session_id: &str,
        preview_id: Option<u64>,
    ) -> Result<(), AppError> {
        let entry = self.session_entry(session_id)?;
        let pending = {
            let mut state = entry.activity();
            state.connection()?;
            if let Some(active) = state
                .interactive
                .as_ref()
                .filter(|op| op.target == CancellationTarget::for_preview(preview_id))
            {
                self.cancel_registered(&entry, &state, active);
                return Ok(());
            }
            if let Some(review) = state.preview.matching_review(preview_id) {
                if review.state == ReviewedPreviewState::Ready {
                    review.state = ReviewedPreviewState::Cancelled;
                }
            }
            let pending = state
                .preview
                .pending
                .take_if(|read| read.preview_id == preview_id);
            if pending.is_some() {
                state.preview.cancelled_token = Some(state.preview.token(session_id));
            }
            pending
        };
        // A session-only Cancel can arrive after a different operation ended.
        // Only a matching Query request confirms cancellation between pulls.
        if let Some(read) = pending.filter(|read| read.preview_id.is_some()) {
            self.record_preview_history(&read, HISTORY_OUTCOME_CANCELLED);
        }
        Ok(())
    }

    fn cancel_registered(
        &self,
        entry: &SessionEntry,
        state: &SessionActivity,
        active: &ActiveOperation,
    ) {
        if !active.cancel.swap(true, Ordering::AcqRel) {
            let mut supervisor = self.supervisor.lock().expect("supervisor mutex poisoned");
            let _ = supervisor.cancel(entry.session, active.operation, active.generation);
        }
        if let Some((owner, interrupt)) = &state.sqlite_owner {
            if *owner == active.operation {
                interrupt.interrupt();
            }
        }
    }

    /// Export the result of a read-only SELECT (CSV safe-default or NDJSON).
    ///
    /// SPRINT-024 hardening:
    /// - **M5 (native read gate)**: the SQL is classified FIRST; only a
    ///   single-statement read-only classification (SELECT/WITH/VALUES/
    ///   EXPLAIN) may be exported — on ANY session, elevated or not, so a
    ///   read-write connection can never be fed a mutation through the
    ///   export path.
    /// - **H2 (native-bound path)**: the target is chosen ONLY by the user
    ///   in the OS save dialog opened INSIDE this method (blocking, seeded
    ///   with a sensible default file name). The renderer never transmits a
    ///   path; cancelling the dialog is the honest [`ExportOutcome::Cancelled`]
    ///   outcome, not an error, and writes NOTHING.
    /// - **M3/L2**: the request owns a supervised operation before the picker.
    ///   Cancellation while it is open prevents work after it returns.
    ///
    /// The query is streamed one row at a time through the existing M0-08
    /// export pipeline. Only a completed temporary file replaces the destination.
    #[allow(dead_code)] // Synchronous entry point for native fixtures.
    pub fn export_query_for_request(
        &self,
        session_id: &str,
        sql: &str,
        format: ExportFormat,
        request_id: u64,
    ) -> Result<ExportOutcome, AppError> {
        let export = self.prepare_export_query(session_id, sql.to_owned(), format, request_id)?;
        self.run_export_query(export)
    }

    pub(crate) fn prepare_export_query(
        &self,
        session_id: &str,
        sql: String,
        format: ExportFormat,
        request_id: u64,
    ) -> Result<PreparedExport, AppError> {
        self.prepare_export_with_target(
            session_id,
            sql,
            format,
            CancellationTarget::Request(request_id),
        )
    }

    fn prepare_export_with_target(
        &self,
        session_id: &str,
        sql: String,
        format: ExportFormat,
        target: CancellationTarget,
    ) -> Result<PreparedExport, AppError> {
        let entry = self.begin_request(session_id, target)?;
        if sql.len() > DEFAULT_LIMITS.cell_string_max {
            return Err(AppError::new(
                "export refused: statement text exceeds the bounded-input ceiling".to_string(),
            ));
        }
        let classification = classify(&sql);
        if classification.class != StatementClass::ReadOnly || classification.multi_statement {
            return Err(AppError::new(
                "export refused: only a single read-only SELECT/WITH/VALUES/EXPLAIN \
                 statement can be exported; use the reviewed mutation flow for \
                 data writes and schema changes"
                    .to_string(),
            ));
        }

        let registration = self.admit_worker(
            &entry,
            &mut entry.activity(),
            WorkerKind::BrowseOrExport,
            target,
        )?;
        Ok(PreparedExport {
            registration,
            sql,
            format,
        })
    }

    pub(crate) fn run_export_query(
        &self,
        export: PreparedExport,
    ) -> Result<ExportOutcome, AppError> {
        let PreparedExport {
            registration,
            sql,
            format,
        } = export;
        let WorkerRegistration {
            entry, operation, ..
        } = &registration;
        // A queued cancellation must not open the picker. A cancellation
        // during the dialog is checked again by run_registered before I/O.
        if let Err(error) = operation.check_cancellation() {
            let result = Err(error);
            self.finish_registered(&mut entry.activity(), operation, &result);
            return result;
        }
        let default_name = match format {
            ExportFormat::Csv => "export.csv",
            ExportFormat::Ndjson => "export.ndjson",
        };
        let Some(path) = (self.save_dialog)(default_name) else {
            let mut state = entry.activity();
            self.cancel_registered(entry, &state, operation);
            let result = Err::<(), _>(AppError::cancelled("export cancelled"));
            self.finish_registered(&mut state, operation, &result);
            return Ok(ExportOutcome::Cancelled);
        };

        let summary = self.run_registered(entry, operation, |active| {
            self.run_sqlite(entry, active, |conn| {
                self.lock_export_protection()
                    .check(&path)
                    .map_err(|error| export_error("open", error))?;
                match format {
                    ExportFormat::Csv => {
                        let writer = StreamingWriter::open(&path, CsvEncoder::new())
                            .map_err(|error| export_error("open", error))?;
                        self.run_export(conn, &sql, writer, &active.cancel)
                    }
                    ExportFormat::Ndjson => {
                        let writer = StreamingWriter::open(&path, NdjsonEncoder)
                            .map_err(|error| export_error("open", error))?;
                        self.run_export(conn, &sql, writer, &active.cancel)
                    }
                }
            })
        })?;
        Ok(ExportOutcome::Completed { summary })
    }

    /// Close a session NATIVELY and totally (SPRINT-024 H3): the supervisor
    /// close transition runs (elevation is disabled first — it dies with the
    /// session), any running statement is interrupted, and the connection is
    /// dropped by removing the entry from the session table. Post-close
    /// lookups on the session id fail ("unknown session"), and a reconnect
    /// is always a FRESH read-only session (non-replay intact). Error paths
    /// still remove the connection so no half-closed live session remains.
    pub fn close_session(&self, session_id: &str) -> Result<(), AppError> {
        let entry = self.session_entry(session_id)?;
        let (closed, connection) = {
            let mut state = entry.activity();
            let connection = state
                .connection
                .take()
                .ok_or_else(|| AppError::new("unknown session".into()))?;
            state.preview.reset();
            state.pending_write = None;
            state.early_cancels.clear();
            for active in [&state.interactive, &state.metadata].into_iter().flatten() {
                active.cancel.store(true, Ordering::Release);
            }
            if let Some((_, interrupt)) = &state.sqlite_owner {
                interrupt.interrupt();
            }
            let mut supervisor = self.supervisor.lock().expect("supervisor mutex poisoned");
            // Kill elevation while the state machine still allows it; a
            // failure here (never expected from Connected) must not abort the
            // close — `closed()` lands the session in Disconnected, from
            // which no operation can start.
            let _ = supervisor.disable_write(entry.session);
            let closed = supervisor
                .close_session(entry.session)
                .and_then(|()| supervisor.closed(entry.session));
            (closed, connection)
        };
        // The connection dies regardless of the supervisor outcome: no caller
        // — renderer or native — can reach the (possibly read-write)
        // connection again once the entry leaves the table.
        self.sessions
            .lock()
            .expect("sessions mutex poisoned")
            .remove(session_id);
        drop(connection);
        closed.map_err(AppError::from)
    }

    fn read_batch(
        &self,
        entry: &SessionEntry,
        active: &ActiveOperation,
        sql: &str,
        skip: u64,
        limits: &Limits,
    ) -> Result<BatchResult, AppError> {
        self.run_sqlite(entry, active, |conn| {
            let mut request = ExecuteRequest::new(sql);
            request.skip = skip;
            SqliteAdapter::execute_cancellable(conn, &request, limits, || active.is_cancelled())
                .map_err(|e| sqlite_error("execute", e))
        })
    }

    /// Run one engine operation under the supervisor (SPRINT-024 M3):
    /// `start_operation` (Created->Accepted->Running; enforces connected
    /// state, per-session lane, the global concurrency cap, and — for
    /// write/DDL kinds — `WriteEnabled` mode) -> run -> Completed/Failed.
    /// A confirmed interrupt or cooperative stop resolves `Canceled`.
    /// Other failures after a cancel request resolve `Unknown` and success
    /// after a cancel request completes normally.
    fn run_supervised<T>(
        &self,
        entry: &SessionEntry,
        lane: OperationLane,
        kind: OperationKind,
        target: CancellationTarget,
        run: impl FnOnce(&mut DbConnection, &ActiveOperation) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        let active = self.start_operation(entry, &mut entry.activity(), lane, kind, target)?;
        self.run_registered(entry, &active, |active| {
            self.run_sqlite(entry, active, |conn| run(conn, active))
        })
    }

    fn start_read_operation(
        &self,
        entry: &SessionEntry,
        state: &mut SessionActivity,
        preview_id: Option<u64>,
    ) -> Result<ActiveOperation, AppError> {
        self.start_operation(
            entry,
            state,
            OperationLane::Interactive,
            OperationKind::Read,
            CancellationTarget::for_preview(preview_id),
        )
    }

    fn start_operation(
        &self,
        entry: &SessionEntry,
        state: &mut SessionActivity,
        lane: OperationLane,
        kind: OperationKind,
        target: CancellationTarget,
    ) -> Result<ActiveOperation, AppError> {
        state.connection()?;
        state.check_request(target)?;
        let mut supervisor = self.supervisor.lock().expect("supervisor mutex poisoned");
        let (operation, generation) = supervisor
            .start_operation(entry.session, lane, kind)
            .map_err(Self::operation_refusal)?;
        let active = ActiveOperation {
            operation,
            generation,
            lane,
            target,
            write_revision: kind.requires_write().then_some(state.mode_revision),
            cancel: Arc::new(AtomicBool::new(false)),
        };
        *state.lane(lane) = Some(active.clone());
        #[cfg(test)]
        {
            state.last_op = Some(operation);
        }
        Ok(active)
    }

    fn run_registered<T>(
        &self,
        entry: &SessionEntry,
        active: &ActiveOperation,
        run: impl FnOnce(&ActiveOperation) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        let result = active.check_cancellation().and_then(|()| run(active));
        self.finish_registered(&mut entry.activity(), active, &result);
        result
    }

    fn finish_registered<T>(
        &self,
        state: &mut SessionActivity,
        active: &ActiveOperation,
        result: &Result<T, AppError>,
    ) {
        let mut supervisor = self.supervisor.lock().expect("supervisor mutex poisoned");
        let operation = active.operation;
        match supervisor.operation_state(operation) {
            Some(OperationState::Running | OperationState::CancelRequested) if result.is_ok() => {
                let _ = supervisor.complete(operation);
            }
            Some(OperationState::CancelRequested) => {
                let canceled = result.as_ref().is_err_and(|error| error.cancelled);
                let outcome = if canceled {
                    TerminalState::Canceled
                } else {
                    TerminalState::Unknown
                };
                let _ = supervisor.resolve_cancel(operation, outcome);
            }
            Some(OperationState::Running) => {
                let _ = supervisor.fail(operation);
            }
            _ => {}
        }
        *state.lane(active.lane) = None;
        if active.lane == OperationLane::Interactive {
            state.worker = None;
        }
    }

    fn run_sqlite<T>(
        &self,
        entry: &SessionEntry,
        active: &ActiveOperation,
        run: impl FnOnce(&mut DbConnection) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        let connection = Arc::clone(entry.activity().connection()?);
        let mut connection = connection.lock().expect("connection mutex poisoned");
        let conn = &mut connection.sqlite;
        {
            let mut state = entry.activity();
            state.connection()?;
            active.check_cancellation()?;
            if let Some(revision) = active.write_revision {
                self.require_write_enabled(entry.session)?;
                if state.mode_revision != revision {
                    return Err(AppError::new(
                        "mutation refused: the session mode changed during confirmation. \
                         Review the statement again."
                            .into(),
                    ));
                }
            }
            let interrupt = SqliteAdapter::interrupt_handle(conn)?;
            state.sqlite_owner = Some((active.operation, interrupt));
        }
        let result = active.check_cancellation().and_then(|()| run(conn));
        // Clear ownership before releasing SQLite so an interrupt picked for
        // this operation cannot reach the next native caller.
        entry.activity().sqlite_owner = None;
        result
    }

    /// Inner export loop: iterate rusqlite rows one at a time, write each to the
    /// streaming writer, finalize on completion. The connection lock is held for
    /// the export duration, with Cancel available independently. Each row is
    /// mapped to a `Row` via the REAL M0-07 value mapper and dropped before the
    /// next pull, preserving the streaming O(batch) memory bound.
    ///
    /// SPRINT-024 M1: EVERY rusqlite error on this path maps through the
    /// adapter's redacting normalizer (`db900db_sqlite::error::normalize`) —
    /// the surfaced message is the already-redacted `redacted_message` plus a
    /// stable `[label]`, never a raw `rusqlite::Error` `Display`.
    fn run_export<E: RowEncoder>(
        &self,
        conn: &DbConnection,
        sql: &str,
        mut writer: StreamingWriter<E>,
        cancel: &AtomicBool,
    ) -> Result<ExportSummary, AppError> {
        if cancel.load(Ordering::Acquire) {
            writer.cancel_and_cleanup();
            return Err(AppError::cancelled("export cancelled"));
        }
        let mut stmt = match SqliteAdapter::prepare_read_only(conn, sql) {
            Ok(s) => s,
            Err(e) => {
                writer.cancel_and_cleanup();
                return Err(sqlite_error("prepare", e));
            }
        };

        let col_count = stmt.column_count();
        let mut rows_iter = match stmt.query([]) {
            Ok(r) => r,
            Err(e) => {
                writer.cancel_and_cleanup();
                return Err(sqlite_error("execute", db900db_sqlite::error::normalize(e)));
            }
        };

        let mut count: u64 = 0;
        loop {
            if count.is_multiple_of(db900db_export::CANCEL_CHECK_EVERY)
                && cancel.load(Ordering::Acquire)
            {
                writer.cancel_and_cleanup();
                return Err(AppError::cancelled("export cancelled"));
            }
            match rows_iter.next() {
                Ok(Some(row)) => {
                    let mut cells = Vec::with_capacity(col_count);
                    let mut cell_err: Option<AppError> = None;
                    for i in 0..col_count {
                        match row.get_ref(i) {
                            Ok(vref) => match value_ref_to_dbvalue(vref, &DEFAULT_LIMITS) {
                                Ok(dbv) => cells.push(dbv),
                                Err(e) => {
                                    cell_err = Some(AppError::new(format!(
                                        "sqlite cell limit: {}",
                                        e.redacted_message.as_str()
                                    )));
                                    break;
                                }
                            },
                            Err(e) => {
                                cell_err = Some(sqlite_error(
                                    "read cell",
                                    db900db_sqlite::error::normalize(e),
                                ));
                                break;
                            }
                        }
                    }
                    if let Some(e) = cell_err {
                        writer.cancel_and_cleanup();
                        return Err(e);
                    }
                    let row = Row { values: cells };
                    if let Err(e) = writer.write_row(&row) {
                        return Err(AppError::new(format!(
                            "export write failed [{}]",
                            e.label()
                        )));
                    }
                    count += 1;
                }
                Ok(None) => break,
                Err(e) => {
                    writer.cancel_and_cleanup();
                    return Err(sqlite_error("iterate", db900db_sqlite::error::normalize(e)));
                }
            }
        }

        // A cancellation can arrive after the final row, including during
        // flush or sync. Only a confirmed cancellation is reported as such.
        let result = writer
            .finalize_checked(cancel, |target| {
                let protection = self.lock_export_protection();
                protection.check(target)?;
                Ok(protection)
            })
            .map_err(|error| export_error("finalize", error))?;
        Ok(ExportSummary {
            rows_written: result.rows_written,
            bytes_written: result.bytes_written,
            format: match result.format {
                db900db_export::ExportFormat::Csv => ExportFormat::Csv,
                db900db_export::ExportFormat::Ndjson => ExportFormat::Ndjson,
            },
            truncated: result.truncated,
        })
    }

    fn lock_export_protection(&self) -> MutexGuard<'_, ExportProtection> {
        self.export_protection
            .lock()
            .expect("export protection mutex poisoned")
    }

    /// Look up a session's [`Arc<SessionEntry>`] under the short-lived
    /// session-table lock. Cloning the [`Arc`] lets the caller release the
    /// table lock before accessing the session.
    fn session_entry(&self, session_id: &str) -> Result<Arc<SessionEntry>, AppError> {
        let sessions = self.sessions.lock().expect("sessions mutex poisoned");
        let entry = sessions
            .get(session_id)
            .ok_or_else(|| AppError::new("unknown session".to_string()))?;
        Ok(Arc::clone(entry))
    }

    /// Claim the request before validating its payload or opening a dialog.
    /// A higher ID can supersede an earlier request that has not started yet.
    fn begin_request(
        &self,
        session_id: &str,
        target: CancellationTarget,
    ) -> Result<Arc<SessionEntry>, AppError> {
        let entry = self.session_entry(session_id)?;
        if let CancellationTarget::Request(id) = target {
            validate_request_id(id)?;
            let mut state = entry.activity();
            state.connection()?;
            if id <= state.latest_request_id {
                return Err(AppError::new(
                    "operation request ID is no longer current; try again".into(),
                ));
            }
            state.latest_request_id = id;
            // Check cancellation at worker admission, after a reviewed write
            // has consumed its matching single-use review. Retire older IDs
            // even if validation or admission fails.
            state.request_cancelled_before_admission = state.early_cancels.contains(&id);
            state.early_cancels.retain(|pending| *pending > id);
        }
        Ok(entry)
    }

    // ------------------------------------------------------------------
    // SPRINT-023b: session elevation + typed confirmation + gated writes.
    // ------------------------------------------------------------------

    /// Require native confirmation before opening the same file for writing.
    /// A concurrent session mode change supersedes a pending confirmation.
    pub fn request_change_session(&self, session_id: &str) -> Result<SessionInfo, AppError> {
        let entry = self.session_entry(session_id)?;
        if entry.path == ":memory:" {
            // Reopening would connect to a different, empty database.
            return Err(AppError::new(
                "elevation refused: an in-memory database cannot be reopened read-write \
                 (a new connection would be a different database); reconnect to a file"
                    .to_string(),
            ));
        }
        let revision = {
            let state = entry.activity();
            state.connection()?;
            state.mode_revision
        };
        if !(self.confirm)(&Confirmation::Elevation {
            file_label: file_label_for_dialog(&entry.path),
        }) {
            return Err(AppError::new(
                "elevation refused: the native confirmation to leave read-only mode was declined"
                    .to_string(),
            ));
        }
        self.change_session_mode(
            &entry,
            session_id,
            SessionMode::WriteEnabled,
            Some(revision),
        )
    }

    /// Return the session to safe mode. A failed reopen leaves the previous
    /// consistent mode and connection available.
    pub fn leave_change_session(&self, session_id: &str) -> Result<SessionInfo, AppError> {
        let entry = self.session_entry(session_id)?;
        self.change_session_mode(&entry, session_id, SessionMode::ReadOnly, None)
    }

    fn change_session_mode(
        &self,
        entry: &SessionEntry,
        session_id: &str,
        mode: SessionMode,
        confirmed_revision: Option<u64>,
    ) -> Result<SessionInfo, AppError> {
        let connection = Arc::clone(entry.activity().connection()?);
        let mut conn = connection.lock().expect("connection mutex poisoned");
        let info = SessionInfo {
            session_id: session_id.to_string(),
            engine: ENGINE_SQLITE.to_string(),
            read_only: mode == SessionMode::ReadOnly,
        };
        if let Some(revision) = confirmed_revision {
            let state = entry.activity();
            state.connection()?;
            if state.mode_revision != revision {
                return Err(AppError::new(
                    "elevation refused: the session mode changed during confirmation; \
                     request a change session again"
                        .into(),
                ));
            }
            let supervisor = self.supervisor.lock().expect("supervisor mutex poisoned");
            if supervisor.session_mode(entry.session) == Some(SessionMode::WriteEnabled) {
                return Ok(info);
            }
        }

        // Prepare the replacement before changing the supervisor. Reopens
        // serialize with SQLite execution and one another. Close stays able
        // to detach a session while an open is in progress.
        let profile = SqliteProfile::new(entry.path.clone());
        let mut protection = self.lock_export_protection();
        let replacement = match mode {
            SessionMode::ReadOnly => SqliteAdapter::open(&profile).map_err(|err| {
                AppError::new(format!(
                    "Could not reopen the database read-only. The session mode is unchanged. \
                     Check file access or disconnect. [{}]",
                    err.label.as_str()
                ))
            })?,
            SessionMode::WriteEnabled => {
                SqliteAdapter::open_read_write(&profile).map_err(|err| {
                    AppError::new(format!(
                        "elevation failed: the database could not be opened for writing \
                     (check the file's write permission); the session stays read-only [{}]",
                        err.label.as_str()
                    ))
                })?
            }
        };
        let replacement = SessionConnection::new(replacement, &entry.path, &mut protection);
        drop(protection);
        let previous = {
            let mut state = entry.activity();
            state.connection()?;
            let mut supervisor = self.supervisor.lock().expect("supervisor mutex poisoned");
            match mode {
                SessionMode::ReadOnly => supervisor.disable_write(entry.session)?,
                SessionMode::WriteEnabled => supervisor.enable_write(entry.session)?,
            }
            state.mode_revision += 1;
            state.browse_offsets = BrowseOffsets::default();
            std::mem::replace(&mut *conn, replacement)
        };
        drop(previous);
        Ok(info)
    }

    /// Classify without executing. Only a reviewable write receives an ID.
    /// A subsequent review replaces the session's pending statement.
    pub fn review_statement(
        &self,
        session_id: &str,
        sql: &str,
    ) -> Result<StatementReview, AppError> {
        self.review_statement_with_preview(session_id, sql, None)
    }

    /// Record the tagged Run before its asynchronous start command can be polled.
    pub(crate) fn review_statement_with_preview(
        &self,
        session_id: &str,
        sql: &str,
        preview_id: Option<u64>,
    ) -> Result<StatementReview, AppError> {
        let entry = self.session_entry(session_id)?;
        // The statement text is untrusted input; bound the classifier's scan
        // with the same ceiling the adapter applies to mutations.
        if sql.len() > DEFAULT_LIMITS.cell_string_max {
            return Err(AppError::new(
                "review refused: statement text exceeds the bounded-input ceiling".to_string(),
            ));
        }
        let c = classify(sql);
        let pending = match c.class {
            StatementClass::DataWrite | StatementClass::SchemaChange => {
                let serial = self.next_review.fetch_add(1, Ordering::Relaxed);
                Some(PendingWriteReview {
                    id: format!("{session_id}:{serial}"),
                    sql: sql.to_owned(),
                })
            }
            _ => None,
        };
        let review_id = pending.as_ref().map(|review| review.id.clone());
        {
            let mut state = entry.activity();
            state.connection()?;
            if let Some(id) = preview_id {
                if state
                    .preview
                    .reviewed
                    .as_ref()
                    .is_some_and(|review| id <= review.id)
                {
                    return Err(AppError::new(
                        "query review request is no longer current; run the query again".into(),
                    ));
                }
                let review_state = if c.class == StatementClass::ReadOnly && !c.multi_statement {
                    ReviewedPreviewState::Ready
                } else {
                    ReviewedPreviewState::Retired
                };
                state.preview.reviewed = Some(ReviewedPreview {
                    id,
                    state: review_state,
                });
            }
            state.pending_write = pending;
        }
        Ok(StatementReview {
            review_id,
            class: statement_class_label(c.class).to_string(),
            primary_verb: c.primary_verb().map(str::to_string),
            multi_statement: c.multi_statement,
            destructive: c.destructive,
        })
    }

    /// Prepare one gated mutation for a bounded worker. All rules are enforced
    /// natively, in order:
    ///
    /// 0. oversized statement text is refused up front — the same
    ///    bounded-input ceiling [`Self::review_statement`] applies — so the
    ///    classifier never scans unbounded input;
    /// 1. the session exists;
    /// 2. `confirmed_sql` is BYTE-EQUAL to `sql` (the user re-typed/approved
    ///    the exact statement — no normalization, no trimming);
    /// 3. the REAL classifier yields a single-statement DataWrite or
    ///    SchemaChange with a keyword-table primary verb (reads get an honest
    ///    "use the query path" message; admin verbs and transactions are
    ///    refused in every mode; unknown fails closed);
    /// 4. destructive statements additionally require `typed_word` to equal
    ///    the primary verb (trimmed, case-insensitive) — a renderer-supplied
    ///    value that remains a NATIVELY verified rule, not trust;
    /// 5. the single-use review ID and exact SQL match this session, then
    ///    the supervisor starts a LIVE supervised operation of the classified
    ///    kind (M3: `WriteDisabled`, lane, and the concurrency cap are
    ///    enforced here on the real path — a read-only session is refused
    ///    BEFORE any dialog);
    /// 6. the NATIVE user factor (SPRINT-024 H4): inside the supervised run,
    ///    a blocking confirmation dialog showing the EXACT statement text
    ///    (the one place statement text is displayed, never logged) must be
    ///    approved. A declined dialog refuses the mutation with zero side
    ///    effects and fails the operation. The dialog is the unspoofable
    ///    human gate on top of the renderer-supplied echo/typed word; the
    ///    adapter then runs the statement on the session's (elevated)
    ///    connection. The mode and its revision are rechecked under the
    ///    connection lock before the write so a confirmation cannot carry
    ///    across a demotion or subsequent elevation.
    ///
    /// Every refusal is a distinct, actionable, redacted [`AppError`]; user
    /// statement text is never echoed into an error (the only dynamic tokens
    /// are keyword-table verbs, which are classifier-owned).
    pub(crate) fn prepare_mutation(
        &self,
        session_id: &str,
        sql: String,
        confirmed_sql: &str,
        typed_word: Option<&str>,
        review_id: &str,
        request_id: u64,
    ) -> Result<PreparedMutation, AppError> {
        self.prepare_mutation_with_target(
            session_id,
            sql,
            confirmed_sql,
            typed_word,
            review_id,
            CancellationTarget::Request(request_id),
        )
    }

    fn prepare_mutation_with_target(
        &self,
        session_id: &str,
        sql: String,
        confirmed_sql: &str,
        typed_word: Option<&str>,
        review_id: &str,
        target: CancellationTarget,
    ) -> Result<PreparedMutation, AppError> {
        let history_epoch = self.history_epoch.load(Ordering::Relaxed);
        let entry = self.begin_request(session_id, target)?;
        // (0) Bounded input, mirroring review_statement's refusal: the
        // statement text is untrusted; refuse it BEFORE the classifier (or
        // any other rule) runs.
        if sql.len() > DEFAULT_LIMITS.cell_string_max {
            return Err(AppError::new(
                "mutation refused: statement text exceeds the bounded-input ceiling".to_string(),
            ));
        }
        // (2) Byte-equal confirmation echo.
        if confirmed_sql.as_bytes() != sql.as_bytes() {
            return Err(AppError::new(
                "mutation refused: the confirmation does not match the statement \
                 byte-for-byte; confirm the exact statement text"
                    .to_string(),
            ));
        }
        // (3) Classification gate (REAL classifier; fail-closed).
        let c = classify(&sql);
        if c.multi_statement {
            return Err(AppError::new(
                "mutation refused: exactly one native statement is allowed per run \
                 (multi-statement input is rejected)"
                    .to_string(),
            ));
        }
        match c.class {
            StatementClass::DataWrite | StatementClass::SchemaChange => {}
            StatementClass::ReadOnly => {
                return Err(AppError::new(
                    "mutation refused: the statement is a read query; run it with the \
                     query execution path instead"
                        .to_string(),
                ));
            }
            StatementClass::Admin => {
                return Err(AppError::new(
                    "mutation refused: admin/connection-level statements (transactions, \
                     PRAGMA, ATTACH, ...) are never executed in any mode"
                        .to_string(),
                ));
            }
            StatementClass::Unknown => {
                return Err(AppError::new(
                    "mutation refused: the statement could not be classified as a data \
                     write or schema change"
                        .to_string(),
                ));
            }
        }
        let verb = c.primary_verb().ok_or_else(|| {
            AppError::new(
                "mutation refused: no primary verb could be determined for the statement"
                    .to_string(),
            )
        })?;
        // (4) Typed confirmation for destructive statements.
        if c.destructive {
            let confirmed = typed_word
                .map(|w| w.trim().eq_ignore_ascii_case(verb))
                .unwrap_or(false);
            if !confirmed {
                return Err(AppError::new(format!(
                    "destructive mutation refused: type the primary verb {verb} exactly \
                     as the typed confirmation word"
                )));
            }
        }
        let (kind, history_kind) = if c.class == StatementClass::SchemaChange {
            (OperationKind::Ddl, HISTORY_KIND_SCHEMA_CHANGE)
        } else {
            (OperationKind::Write, HISTORY_KIND_DATA_WRITE)
        };
        let registration = {
            // Retire only this review, even if Cancel arrived before the
            // command was polled or the shared worker pool is full.
            let mut state = entry.activity();
            state.connection()?;
            let reviewed = state
                .pending_write
                .take_if(|pending| pending.id == review_id && pending.sql == sql);
            if reviewed.is_none() {
                return Err(AppError::new(
                    "mutation refused: review this statement again for the current database session"
                        .to_owned(),
                ));
            }
            self.admit_worker(&entry, &mut state, WorkerKind::Mutation(kind), target)?
        };
        Ok(PreparedMutation {
            registration,
            sql,
            verb: verb.to_owned(),
            destructive: c.destructive,
            history_kind,
            history_epoch,
        })
    }

    /// The queued job owns its slot and lane through settlement. Check Cancel
    /// on both sides of native confirmation without holding a session lock.
    pub(crate) fn run_mutation(
        &self,
        mutation: PreparedMutation,
    ) -> Result<MutationOutcome, AppError> {
        let PreparedMutation {
            registration,
            sql,
            verb,
            destructive,
            history_kind,
            history_epoch,
        } = mutation;
        let WorkerRegistration {
            entry, operation, ..
        } = &registration;
        self.run_registered(entry, operation, |active| {
            // (6) NATIVE user factor (H4): the dialog text carries the EXACT
            // statement for human verification. Declined -> refused, nothing
            // executed (and nothing recorded in history — it never ran).
            let confirmed = (self.confirm)(&Confirmation::Mutation {
                database_path: entry.path.clone(),
                sql: sql.clone(),
                verb,
                destructive,
            });
            active.check_cancellation()?;
            if !confirmed {
                return Err(AppError::new(
                    "mutation refused: the native confirmation was declined; \
                     nothing was executed"
                        .to_string(),
                ));
            }
            let outcome = self.run_sqlite(entry, active, |conn| {
                // A write can change row sizes and ordering, even on a
                // statement failure that leaves earlier changes in place.
                entry.activity().browse_offsets = BrowseOffsets::default();
                // Only an attempt that reached SQLite belongs in history.
                Ok(SqliteAdapter::execute_mutation_cancellable(
                    conn,
                    &sql,
                    &DEFAULT_LIMITS,
                    || active.is_cancelled(),
                ))
            })?;
            // Use the engine outcome. A late Cancel cannot undo a commit.
            let rows = match outcome {
                Ok(rows) => {
                    self.record_history(
                        &sql,
                        history_kind,
                        HISTORY_OUTCOME_SUCCEEDED,
                        Some(history_epoch),
                    );
                    rows
                }
                Err(e) => {
                    if e.label.as_str() != SqliteAdapter::CANCELLED_BEFORE_STEP {
                        let outcome = if e.category == ErrorCategory::Cancelled {
                            HISTORY_OUTCOME_CANCELLED
                        } else {
                            HISTORY_OUTCOME_FAILED
                        };
                        self.record_history(&sql, history_kind, outcome, Some(history_epoch));
                    }
                    return Err(sqlite_error("execute_mutation", e));
                }
            };
            Ok(MutationOutcome {
                rows_affected: rows,
            })
        })
    }

    /// Refuse unless the supervisor says the session is write-enabled.
    fn require_write_enabled(&self, session: SessionId) -> Result<(), AppError> {
        let supervisor = self.supervisor.lock().expect("supervisor mutex poisoned");
        match supervisor.session_mode(session) {
            Some(SessionMode::WriteEnabled) => Ok(()),
            Some(SessionMode::ReadOnly) => Err(AppError::new(
                "mutation refused: the session is read-only; request a change session \
                 (elevation) first"
                    .to_string(),
            )),
            None => Err(AppError::new("unknown session".to_string())),
        }
    }

    /// Map a supervisor refusal to start an operation into an actionable,
    /// redacted [`AppError`] (M3: these fire on the LIVE path now).
    fn operation_refusal(err: SupervisorError) -> AppError {
        match err {
            SupervisorError::WriteDisabled { .. } => AppError::new(
                "mutation refused: the session is read-only; request a change session \
                 (elevation) first"
                    .to_string(),
            ),
            SupervisorError::ConcurrencyExhausted { .. } => AppError::new(
                "operation refused: the operation concurrency limit is reached; wait \
                 for a running operation to finish"
                    .to_string(),
            ),
            SupervisorError::LaneBusy { .. } => AppError::new(
                "operation refused: another operation is already running on this \
                 session; cancel it or wait for it to finish"
                    .to_string(),
            ),
            SupervisorError::NotConnected(_) => {
                AppError::new("operation refused: the session is not connected".to_string())
            }
            other => AppError::from(other),
        }
    }

    // ------------------------------------------------------------------
    // SPRINT-026 (M1 packet 9 part 2): local persistence surface.
    // ------------------------------------------------------------------

    fn record_preview_history(&self, read: &ActiveRead, outcome: &'static str) {
        self.record_history(
            &read.sql,
            HISTORY_KIND_READ,
            outcome,
            Some(read.history_epoch),
        );
    }

    /// Record one executed statement in local history (NATIVE only — no IPC
    /// command can append; the renderer can only list and clear). The meta
    /// lock is a LEAF lock, and the append is BEST-EFFORT: a failure (store
    /// absent, bounded-input refusal, or an I/O error) produces an honest
    /// stderr diagnostic and NEVER fails the user's operation.
    fn record_history(
        &self,
        sql: &str,
        kind: &'static str,
        outcome: &'static str,
        started_epoch: Option<u64>,
    ) {
        let mut meta = self.meta.lock().expect("meta store mutex poisoned");
        if started_epoch.is_some_and(|epoch| epoch != self.history_epoch.load(Ordering::Relaxed)) {
            return;
        }
        if let Some(store) = meta.as_mut() {
            if let Err(e) = store.append_history(sql, kind, outcome) {
                eprintln!("900DB: history append failed (operation unaffected): {e}");
            }
        }
    }

    /// The distinct honest refusal for every persistence method when the
    /// local metadata store is unavailable (open failed at startup): local
    /// state is disabled; sessions and queries are unaffected.
    fn local_state_unavailable() -> AppError {
        AppError::new(
            "local state unavailable: the local metadata store could not be opened; \
             preferences, drafts, and history persistence are disabled \
             (sessions and queries are unaffected)"
                .to_string(),
        )
    }

    /// Run one store operation, mapping the distinct no-store degradation
    /// and the (redacted-by-construction) `MetaError` Display.
    fn with_meta_store<T>(
        &self,
        run: impl FnOnce(&mut MetaStore) -> Result<T, MetaError>,
    ) -> Result<T, AppError> {
        let mut meta = self.meta.lock().expect("meta store mutex poisoned");
        match meta.as_mut() {
            Some(store) => run(store).map_err(|e| AppError::new(format!("local state: {e}"))),
            None => Err(Self::local_state_unavailable()),
        }
    }

    /// Store or update one non-secret preference. Bounds and refusals are
    /// the meta crate's (key <= 128 chars, value <= 8 KiB, capped row count;
    /// refusals never echo the content).
    pub fn set_preference(&self, key: &str, value: &str) -> Result<(), AppError> {
        self.with_meta_store(|store| store.set_preference(key, value))
    }

    /// All preferences as `(key, value)` pairs (ordered by key). Non-secret
    /// by construction: only strings stored through [`Self::set_preference`]
    /// can appear.
    pub fn get_all_preferences(&self) -> Result<Vec<(String, String)>, AppError> {
        self.with_meta_store(|store| store.get_all_preferences())
    }

    /// Save the single query-tab draft slot (bounded text; restore-as-text
    /// is a part-2b UI concern and NEVER executes anything).
    pub fn save_draft(&self, text: &str) -> Result<(), AppError> {
        self.with_meta_store(|store| store.save_draft(text))
    }

    /// The current draft text, or `None` when nothing was saved.
    pub fn load_draft(&self) -> Result<Option<String>, AppError> {
        self.with_meta_store(|store| store.load_draft())
    }

    /// The most recent executed-statement history rows, newest first
    /// (`limit` clamped 1..=HISTORY_CAP by the store).
    pub fn list_history(&self, limit: usize) -> Result<Vec<HistoryRecord>, AppError> {
        Ok(self
            .with_meta_store(|store| store.list_history(limit))?
            .into_iter()
            .map(HistoryRecord::from)
            .collect())
    }

    /// Remove every history row (user-controllable).
    pub fn clear_history(&self) -> Result<(), AppError> {
        self.with_meta_store(|store| {
            store.clear_history()?;
            self.history_epoch.fetch_add(1, Ordering::Relaxed);
            Ok(())
        })
    }

    /// The supervisor's session state for a session-id string (test
    /// observation of the M3/H3 live-path transitions; survives
    /// `close_session` removing the entry).
    #[cfg(test)]
    pub fn supervisor_session_state(&self, session_id: &str) -> Option<SessionState> {
        let session = self
            .session_probe
            .lock()
            .expect("session probe mutex poisoned")
            .get(session_id)
            .copied()?;
        let supervisor = self.supervisor.lock().expect("supervisor mutex poisoned");
        supervisor.session_state(session)
    }

    /// The supervisor state of the session's most recently started operation
    /// (test observation of the M3 Running -> Completed/Failed transitions).
    #[cfg(test)]
    pub fn supervisor_operation_state(&self, session_id: &str) -> Option<OperationState> {
        let entry = self.session_entry(session_id).ok()?;
        let operation = entry.activity().last_op?;
        let supervisor = self.supervisor.lock().expect("supervisor mutex poisoned");
        supervisor.operation_state(operation)
    }
}

#[cfg(test)]
#[allow(dead_code)]
impl Db900App {
    /// Legacy session cancellation can interrupt an untagged operation and
    /// discard an untagged continuation, without attributing it to a Query.
    pub fn cancel_operation(&self, session_id: &str) -> Result<(), AppError> {
        self.cancel_matching(session_id, None)
    }

    pub fn browse_page(
        &self,
        session_id: &str,
        request: BrowsePageRequest,
    ) -> Result<BrowsePage, AppError> {
        let browse =
            self.prepare_browse_with_target(session_id, request, CancellationTarget::Legacy)?;
        self.run_browse_page(browse)
    }

    pub fn export_query(
        &self,
        session_id: &str,
        sql: &str,
        format: ExportFormat,
    ) -> Result<ExportOutcome, AppError> {
        let export = self.prepare_export_with_target(
            session_id,
            sql.to_owned(),
            format,
            CancellationTarget::Legacy,
        )?;
        self.run_export_query(export)
    }

    pub fn execute_mutation(
        &self,
        session_id: &str,
        sql: &str,
        confirmed_sql: &str,
        typed_word: Option<&str>,
        review_id: &str,
    ) -> Result<MutationOutcome, AppError> {
        let mutation = self.prepare_mutation_with_target(
            session_id,
            sql.to_owned(),
            confirmed_sql,
            typed_word,
            review_id,
            CancellationTarget::Legacy,
        )?;
        self.run_mutation(mutation)
    }

    pub fn execute_mutation_for_request(
        &self,
        session_id: &str,
        sql: &str,
        confirmed_sql: &str,
        typed_word: Option<&str>,
        review_id: &str,
        request_id: u64,
    ) -> Result<MutationOutcome, AppError> {
        let mutation = self.prepare_mutation(
            session_id,
            sql.to_owned(),
            confirmed_sql,
            typed_word,
            review_id,
            request_id,
        )?;
        self.run_mutation(mutation)
    }

    /// Start a preview pull: first 100-row (or byte-capped) batch of `sql`.
    pub fn start_query(&self, session_id: &str, sql: &str) -> Result<QueryResult, AppError> {
        self.start_preview(session_id, sql, None)
    }

    pub fn start_preview(
        &self,
        session_id: &str,
        sql: &str,
        preview_id: Option<u64>,
    ) -> Result<QueryResult, AppError> {
        let preview = self.prepare_start_preview(session_id, sql.to_owned(), preview_id)?;
        self.run_preview(preview)
    }

    pub fn next_batch(&self, session_id: &str, token: &str) -> Result<QueryResult, AppError> {
        let preview = self.prepare_next_batch(session_id, token)?;
        self.run_preview(preview)
    }

    pub(crate) fn set_test_concurrency_cap(&mut self, cap: usize) {
        self.supervisor = Arc::new(Mutex::new(Supervisor::with_cap_and_limits(
            cap,
            DEFAULT_LIMITS,
        )));
        self.workers = Arc::new(Mutex::new(ConcurrencyBudget::with_cap(cap)));
    }

    pub(crate) fn active_test_operation(
        &self,
        session_id: &str,
        lane: OperationLane,
    ) -> Option<OperationId> {
        let entry = self.session_entry(session_id).ok()?;
        let operation = entry.activity().lane(lane).as_ref()?.operation;
        Some(operation)
    }

    pub(crate) fn test_operation_state(&self, operation: OperationId) -> Option<OperationState> {
        self.supervisor
            .lock()
            .expect("supervisor mutex poisoned")
            .operation_state(operation)
    }

    pub(crate) fn inspect_test_connection<T>(
        &self,
        session_id: &str,
        inspect: impl FnOnce(&mut DbConnection, SessionMode) -> T,
    ) -> T {
        let entry = self.session_entry(session_id).unwrap();
        let connection = Arc::clone(entry.activity().connection().unwrap());
        let mut conn = connection.lock().unwrap();
        let mode = self
            .supervisor
            .lock()
            .unwrap()
            .session_mode(entry.session)
            .unwrap();
        inspect(&mut conn.sqlite, mode)
    }
}

/// The engine identity label for a SQLite session (matches the connector
/// `EngineId::Sqlite` serde `snake_case` tag).
const ENGINE_SQLITE: &str = "sqlite";

/// Hard ceiling on objects returned by one discover (names only). Extra
/// objects are omitted and `truncated` is set.
const OBJECT_LIST_ABSOLUTE: usize = 10_000;
/// Hard ceiling on a single object/column name.
const OBJECT_NAME_MAX: usize = 256;
/// Hard ceiling on columns returned by one describe.
const COLUMN_LIST_ABSOLUTE: usize = 1_024;

fn validate_request_id(request_id: u64) -> Result<(), AppError> {
    if !(1..=(1 << 53) - 1).contains(&request_id) {
        return Err(AppError::new(
            "operation request ID must be a positive safe integer".into(),
        ));
    }
    Ok(())
}

fn preview_pull_limits() -> Limits {
    let mut limits = DEFAULT_LIMITS;
    limits.batch_row_target = BROWSE_PAGE_SIZE;
    limits.batch_row_absolute = BROWSE_PAGE_SIZE;
    limits
}

/// History kind tags (SPRINT-026): derived from the NATIVE classifier's
/// statement class on the execute paths — `read` for the query path,
/// `data_write`/`schema_change` for admitted mutations. Only statements
/// that ACTUALLY executed are recorded.
const HISTORY_KIND_READ: &str = "read";
const HISTORY_KIND_DATA_WRITE: &str = "data_write";
const HISTORY_KIND_SCHEMA_CHANGE: &str = "schema_change";
const HISTORY_OUTCOME_SUCCEEDED: &str = "succeeded";
const HISTORY_OUTCOME_FAILED: &str = "failed";
const HISTORY_OUTCOME_CANCELLED: &str = "cancelled";

/// Map an adapter [`ContractError`] into an [`AppError`] with an `op` context
/// label. Surfaces the adapter's already-redacted `redacted_message`, never the
/// raw driver text (DEC: credentials/errors are untrusted, redaction-safe).
fn sqlite_error(op: &'static str, err: ContractError) -> AppError {
    AppError {
        message: format!(
            "sqlite {op} failed: {} [{}]",
            err.redacted_message.as_str(),
            err.label.as_str()
        ),
        cancelled: err.category == ErrorCategory::Cancelled,
    }
}

fn export_error(stage: &str, error: ExportError) -> AppError {
    match error {
        ExportError::Cancelled => AppError::cancelled("export cancelled"),
        ExportError::ProtectedDestination => AppError::new(format!(
            "Choose a different export destination. The selected path is protected because it \
             belongs to an open SQLite database or the local workspace. [{}]",
            error.label()
        )),
        _ => AppError::new(format!("export {stage} failed [{}]", error.label())),
    }
}

/// Reject renderer-or-dialog paths that are SQLite URIs or network shares.
/// `:memory:` is the only reserved pseudo-path. `?` is rejected first so the
/// existing URI-query refusal message stays stable; `file:` and UNC forms
/// are refused even without a query string.
fn reject_untrusted_sqlite_path(path: &str) -> Result<(), AppError> {
    if path == ":memory:" {
        return Ok(());
    }
    if path.contains('?') {
        return Err(AppError::new(
            "sqlite profile path must not contain a URI query string".to_string(),
        ));
    }
    if path.to_ascii_lowercase().starts_with("file:") {
        return Err(AppError::new(
            "sqlite profile path must be a filesystem path, not a file: URI".to_string(),
        ));
    }
    if path.starts_with("\\\\") || path.starts_with("//") {
        return Err(AppError::new(
            "sqlite profile path must not be a network share".to_string(),
        ));
    }
    Ok(())
}

/// Dialog-only file label: the last path component, or a static token for
/// `:memory:`. Never a URI/UNC (those are refused before elevation).
fn file_label_for_dialog(path: &str) -> String {
    if path == ":memory:" {
        return "in-memory database".to_string();
    }
    std::path::Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("database file")
        .to_string()
}

/// The snake_case serde/display tag for a [`StatementClass`].
fn statement_class_label(class: StatementClass) -> &'static str {
    match class {
        StatementClass::ReadOnly => "read_only",
        StatementClass::DataWrite => "data_write",
        StatementClass::SchemaChange => "schema_change",
        StatementClass::Admin => "admin",
        StatementClass::Unknown => "unknown",
    }
}

/// Classify `sql` into an [`OperationKind`] via the REAL M1 dialect-aware
/// classifier (SPRINT-023a core; this mapping landed here in SPRINT-023b per
/// the 023a disposition — the sqlite crate cannot name `OperationKind`
/// because adapters depend inward on the connector interfaces only).
///
/// Mapping (the DEC-0003 "unknown fails into the stricter mutation barrier"
/// rule): ReadOnly -> Read; DataWrite -> Write; SchemaChange and Admin -> Ddl
/// (never executes in any mode); Unknown -> Write (the strictest barrier:
/// `requires_write()` is true for both Write and Ddl, so unknown statements
/// are refused on read-only sessions and must pass the mutation gate's
/// fail-closed classification check when elevated).
///
/// This is a client-side safety aid (NOT the authorization boundary — the
/// connection flags and the adapter gates are); read paths use it to refuse
/// non-read statements before touching the engine.
fn classify_operation_kind(sql: &str) -> OperationKind {
    match classify(sql).class {
        StatementClass::ReadOnly => OperationKind::Read,
        StatementClass::DataWrite => OperationKind::Write,
        StatementClass::SchemaChange => OperationKind::Ddl,
        StatementClass::Admin => OperationKind::Ddl,
        StatementClass::Unknown => OperationKind::Write,
    }
}
