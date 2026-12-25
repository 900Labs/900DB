//! The SQLite read-only engine adapter.
//!
//! Implements [`db900db_connectors::EngineAdapter`] against `rusqlite` and
//! proves the M0-07 risky paths: open read-only, discover schema, describe
//! columns, execute bounded SELECT batches with type fidelity, interrupt a
//! running query, and normalize errors with redaction.
//!
//! ## Read-only enforcement (DEC-0003)
//!
//! Two layers, outermost first:
//!
//! 1. **Statement classification**: before any statement reaches the engine,
//!    [`EngineAdapter::execute`] runs it through the M1 dialect-aware
//!    classifier ([`crate::classify`]). Only a single-statement
//!    [`StatementClass::ReadOnly`](crate::classify::StatementClass) —
//!    `SELECT` or `VALUES`, including CTEs and plans for those reads — is
//!    admitted. SQLite must also mark the prepared statement read-only.
//!    Data writes, schema changes, admin verbs (including `PRAGMA` and `ATTACH`),
//!    multi-statement input, and anything the tokenizer cannot confidently
//!    scan are refused up front with
//!    [`AuthPermission`](db900db_connectors::ErrorCategory::AuthPermission).
//!    Per DEC-0003, unknown fails into the stricter mutation barrier;
//!    classification is a safety aid, not an authorization boundary.
//! 2. **Engine flag**: connections are opened with `SQLITE_OPEN_READ_ONLY |
//!    SQLITE_OPEN_URI | SQLITE_OPEN_NOMUTEX` (defense in depth). The
//!    `SQLITE_OPEN_CREATE` and `SQLITE_OPEN_READWRITE` flags are NEVER set
//!    on the default path, so a non-existent file is not created and no
//!    statement can mutate the database. A write/DDL attempted through
//!    [`EngineAdapter::execute`] would also fail at the SQLite level with
//!    `SQLITE_READONLY` (mapped to
//!    [`AuthPermission`](db900db_connectors::ErrorCategory::AuthPermission)).
//!
//! ## Gated mutation surface (SPRINT-023b, DEC-0003 M1 gate)
//!
//! The ONLY write capability in this adapter is the explicitly elevated pair
//! [`SqliteAdapter::open_read_write`] + [`SqliteAdapter::execute_mutation`],
//! used by the desktop shell's session-elevation flow
//! (`request_change_session` -> confirmed/typed `execute_mutation`):
//!
//! - `open_read_write` opens `SQLITE_OPEN_READ_WRITE | SQLITE_OPEN_URI |
//!   SQLITE_OPEN_NOMUTEX` — still NO `SQLITE_OPEN_CREATE`, so a missing file
//!   (a typo) fails instead of creating a database, and the same
//!   `reject_uri_query` defense applies. File permissions remain the real
//!   authority: an unwritable file fails to open and elevation fails closed.
//! - `execute_mutation` admits ONLY a single-statement
//!   [`StatementClass::DataWrite`](crate::classify::StatementClass) or
//!   [`StatementClass::SchemaChange`](crate::classify::StatementClass)
//!   statement with no unbound parameters or result columns, and returns the
//!   engine's changed-row count. Admin verbs and transactions are refused in
//!   every mode. Reads belong to [`EngineAdapter::execute`]. Engine errors
//!   flow through the same redacting `error::normalize` as the read path.
//! - The default [`EngineAdapter::connect`] path is untouched and stays
//!   read-only; nothing in this adapter elevates a session on its own.
//!
//! ## No extension / no attach (adapter-contract §SQLite)
//!
//! The driver omits its `load_extension` feature. The bundled C library
//! includes extension support, but the adapter leaves SQL loading disabled
//! on both connection modes and never executes `ATTACH DATABASE`.
//!
//! ## Bounded-results policy
//!
//! [`EngineAdapter::execute`] enforces the M0-04 [`Limits`]:
//! - **Absolute row ceiling** (`batch_row_absolute`) and **absolute encoded-byte
//!   ceiling** (`batch_byte_absolute`): the batch is capped at the ceiling and
//!   returned with `truncated = true` (TRUNCATION, not an error). At-limit
//!   results return `truncated = false`; `limit + 1` rows sets `truncated = true`.
//! - **Per-cell ceilings** (`cell_string_max`, `cell_binary_max`, numeric text,
//!   nesting depth): a single oversized cell REJECTS the batch with a
//!   [`ResourceLimit`](db900db_connectors::ErrorCategory::ResourceLimit) error —
//!   a cell cannot be partially delivered without losing type fidelity.
//! - **Cells-per-row ceiling** (`cells_per_row_max`): a result wider than the
//!   ceiling is rejected.

use std::time::Duration;

use db900db_connectors::{
    BatchResult, ColumnDescriptor, ContractError, DatabaseObject, EngineAdapter, EngineId,
    Envelope, ErrorCategory, ExecuteRequest, Interrupt, Limits, ObjectDescriptor, ObjectKind,
    RetryClassification, Row,
};
use rusqlite::{Connection, OpenFlags};

use crate::classify::{classify, StatementClass};
use crate::error;
use crate::profile::SqliteProfile;
use crate::quote::quote_identifier;
use crate::value;

/// The SQLite read-only engine adapter (stateless).
#[derive(Debug, Default, Clone, Copy)]
pub struct SqliteAdapter;

/// A handle that can interrupt a running SQLite query.
///
/// Wraps [`rusqlite::InterruptHandle`], which is `Send + Sync` and safe to call
/// from a different thread while a query runs on the owning connection.
pub struct SqliteInterruptHandle(rusqlite::InterruptHandle);

impl std::fmt::Debug for SqliteInterruptHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqliteInterruptHandle")
            .finish_non_exhaustive()
    }
}

impl Interrupt for SqliteInterruptHandle {
    fn interrupt(&self) {
        self.0.interrupt();
    }
}

impl SqliteAdapter {
    /// Stable error label for a cooperative stop before a statement is stepped.
    pub const CANCELLED_BEFORE_STEP: &'static str = "sqlite.cancelled_before_step";

    /// Prepare a single read for either query or streaming export.
    /// Classify first because some SQLite commands take effect during preparation.
    pub fn prepare_read_only<'conn>(
        conn: &'conn Connection,
        sql: &str,
    ) -> Result<rusqlite::Statement<'conn>, ContractError> {
        let classification = classify(sql);
        if classification.class != StatementClass::ReadOnly || classification.multi_statement {
            return Err(non_read_statement());
        }
        let stmt = conn.prepare(sql).map_err(error::normalize)?;
        if !stmt.readonly() {
            return Err(non_read_statement());
        }
        Ok(stmt)
    }

    /// Open flags: read-only + URI + serialized-threading-off. NEVER includes
    /// `CREATE` or `READWRITE`.
    fn open_flags() -> OpenFlags {
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
    }

    // Allow brief contention, but keep the synchronous reviewed-write path
    // from inheriting the driver's five-second wait. This limits SQLite's
    // busy sleeps, not the total duration of a statement.
    fn open_session(path: &str, flags: OpenFlags) -> Result<Connection, ContractError> {
        reject_uri_query(path)?;
        let conn = Connection::open_with_flags(path, flags).map_err(error::normalize)?;
        conn.busy_timeout(Duration::from_millis(500))
            .map_err(error::normalize)?;
        Ok(conn)
    }

    /// Convenience: open a read-only connection from a profile (used by tests
    /// and by [`EngineAdapter::connect`]).
    pub fn open(profile: &SqliteProfile) -> Result<Connection, ContractError> {
        Self::open_session(&profile.path, Self::open_flags())
    }

    /// Open a READ-WRITE connection for the session-elevation mutation path
    /// (SPRINT-023b / DEC-0003 M1 gate).
    ///
    /// Flags: `SQLITE_OPEN_READ_WRITE | SQLITE_OPEN_URI |
    /// SQLITE_OPEN_NOMUTEX` — deliberately WITHOUT `SQLITE_OPEN_CREATE`, so a
    /// missing file (e.g. a typo in the path) fails to open instead of
    /// silently creating an empty database. The same `reject_uri_query`
    /// defense as the read-only path applies. The FILE's permissions remain
    /// the authority: `SQLITE_OPEN_READ_WRITE` alone silently degrades to a
    /// read-only open when the file is write-protected (SQLite open
    /// semantics), so the connection is probed with
    /// `sqlite3_db_readonly`-backed [`Connection::is_readonly`] and the open
    /// FAILS with `sqlite.readwrite_unavailable` instead of returning a
    /// connection that cannot write — elevation fails closed and the
    /// caller's session stays read-only.
    pub fn open_read_write(profile: &SqliteProfile) -> Result<Connection, ContractError> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Self::open_session(&profile.path, flags)?;
        // Fail closed if the engine degraded the open (or the probe itself
        // errored): an elevation that cannot write is not an elevation.
        if conn.is_readonly(rusqlite::MAIN_DB).unwrap_or(true) {
            return Err(ContractError::new(
                ErrorCategory::Connection,
                RetryClassification::Never,
                "database file is not writable",
                None,
                None,
                "sqlite.readwrite_unavailable",
            ));
        }
        Ok(conn)
    }

    /// Execute ONE gated mutation on an already-elevated read-write
    /// connection and return the engine's changed-row count
    /// (SPRINT-023b / DEC-0003 M1 gate).
    ///
    /// Gate, in order (every refusal is a stable, redacted `ContractError`;
    /// user SQL text is never echoed into a message):
    /// 1. The statement text is untrusted input and is bounded by the
    ///    `cell_string_max` ceiling before the classifier's linear scan.
    /// 2. `classify` must yield a single-statement
    ///    [`StatementClass::DataWrite`] or [`StatementClass::SchemaChange`].
    ///    Multi-statement input is refused by reusing the read gate's
    ///    `sqlite.non_read_statement` label; anything that is not a mutation
    ///    (reads, admin verbs, transactions, unknown) is refused with
    ///    `sqlite.not_mutation_class`.
    /// 3. `prepare` compiles the (by construction single) statement.
    /// 4. `parameter_count() > 0` is refused with
    ///    `sqlite.mutation_params_unbound` — the confirmed-statement flow has
    ///    no parameter bindings.
    /// 5. `column_count() > 0` is refused before execution with
    ///    `sqlite.mutation_returns_rows` (for example, SQLite `RETURNING`).
    /// 6. `execute` runs it in autocommit mode and the changed-row count is
    ///    returned.
    pub fn execute_mutation(
        conn: &Connection,
        sql: &str,
        limits: &Limits,
    ) -> Result<u64, ContractError> {
        Self::execute_mutation_cancellable(conn, sql, limits, || false)
    }

    /// Execute a mutation with a cooperative cancellation check before stepping.
    /// The caller can also interrupt an in-flight SQLite step.
    pub fn execute_mutation_cancellable(
        conn: &Connection,
        sql: &str,
        limits: &Limits,
        cancelled: impl Fn() -> bool,
    ) -> Result<u64, ContractError> {
        if sql.len() > limits.cell_string_max {
            return Err(error::resource_limit(
                "mutation statement text exceeds the cell-string ceiling",
                db900db_connectors::LimitKind::CellString.label(),
            ));
        }
        let classification = classify(sql);
        if classification.multi_statement {
            return Err(ContractError::new(
                ErrorCategory::AuthPermission,
                RetryClassification::Never,
                "multi-statement input is rejected (one native statement per run)",
                None,
                None,
                "sqlite.non_read_statement",
            ));
        }
        match classification.class {
            StatementClass::DataWrite | StatementClass::SchemaChange => {}
            _ => {
                return Err(ContractError::new(
                    ErrorCategory::AuthPermission,
                    RetryClassification::Never,
                    "statement is not a data write or schema change",
                    None,
                    None,
                    "sqlite.not_mutation_class",
                ));
            }
        }
        let prepared = conn.prepare(sql);
        check_before_step(&cancelled)?;
        let mut stmt = prepared.map_err(error::normalize)?;
        if stmt.parameter_count() > 0 {
            return Err(ContractError::new(
                ErrorCategory::QuerySyntax,
                RetryClassification::Never,
                "mutation statement must not contain unbound parameters",
                None,
                None,
                "sqlite.mutation_params_unbound",
            ));
        }
        // rusqlite can report an unexpected row only after stepping and
        // resetting the statement. Reject from prepared metadata so no write
        // can commit while this API reports a result-shape error.
        if stmt.column_count() > 0 {
            return Err(error::query_error(
                "mutation returns rows. Remove the RETURNING clause and review the statement again.",
                "sqlite.mutation_returns_rows",
            ));
        }
        // `Statement::execute` returns `sqlite3_changes()`, which SQLite only
        // defines after INSERT/UPDATE/DELETE — for DDL it would leak the
        // PREVIOUS statement's count. Data writes report the engine's number
        // verbatim; schema changes deterministically report 0.
        check_before_step(&cancelled)?;
        let changed = match classification.class {
            StatementClass::DataWrite => stmt.execute([]).map_err(error::normalize)? as u64,
            StatementClass::SchemaChange => {
                stmt.execute([]).map_err(error::normalize)?;
                0
            }
            _ => 0,
        };
        Ok(changed)
    }
}

impl EngineAdapter for SqliteAdapter {
    type Profile = SqliteProfile;
    type Connection = Connection;
    type InterruptHandle = SqliteInterruptHandle;

    fn engine() -> EngineId {
        EngineId::Sqlite
    }

    fn connect(&self, profile: &Self::Profile) -> Result<Self::Connection, ContractError> {
        Self::open(profile)
    }

    fn interrupt_handle(conn: &Self::Connection) -> Result<Self::InterruptHandle, ContractError> {
        Ok(SqliteInterruptHandle(conn.get_interrupt_handle()))
    }

    fn discover(&self, conn: &Self::Connection) -> Result<Vec<DatabaseObject>, ContractError> {
        let mut stmt = conn
            .prepare(
                "SELECT name, type \
                 FROM sqlite_master \
                 WHERE type IN ('table','view') AND substr(name, 1, 7) COLLATE NOCASE != 'sqlite_' \
                 ORDER BY name",
            )
            .map_err(error::normalize)?;
        let mut out = Vec::new();
        let mut rows = stmt.query([]).map_err(error::normalize)?;
        while let Some(row) = rows.next().map_err(error::normalize)? {
            let name: String = row.get(0).map_err(error::normalize)?;
            let kind: String = row.get(1).map_err(error::normalize)?;
            let kind = match kind.as_str() {
                "view" => ObjectKind::View,
                _ => ObjectKind::Table,
            };
            out.push(DatabaseObject {
                name,
                kind,
                schema: Some("main".to_string()),
            });
        }
        Ok(out)
    }

    fn describe(
        &self,
        conn: &Self::Connection,
        object: &DatabaseObject,
    ) -> Result<ObjectDescriptor, ContractError> {
        // PRAGMA does not accept a bind parameter for the table name, so the
        // engine-supplied name is quoted segment-by-segment (never raw-interpolated).
        let sql = format!("PRAGMA table_xinfo({})", quote_identifier(&object.name));
        let mut stmt = conn.prepare(&sql).map_err(error::normalize)?;
        let mut columns = Vec::new();
        let mut rows = stmt.query([]).map_err(error::normalize)?;
        while let Some(row) = rows.next().map_err(error::normalize)? {
            // table_xinfo columns: cid, name, type, notnull, dflt_value, pk.
            let name: String = row.get(1).map_err(error::normalize)?;
            let declared_type: String = row
                .get::<_, Option<String>>(2)
                .ok()
                .flatten()
                .unwrap_or_default();
            let notnull: i64 = row.get(3).unwrap_or(0);
            let pk: i64 = row.get(5).unwrap_or(0);
            columns.push(ColumnDescriptor {
                name,
                declared_type,
                nullable: notnull == 0,
                primary_key: pk > 0,
            });
        }
        Ok(ObjectDescriptor {
            object: object.clone(),
            columns,
        })
    }

    fn execute(
        &self,
        conn: &mut Self::Connection,
        request: &ExecuteRequest,
        limits: &Limits,
    ) -> Result<BatchResult, ContractError> {
        Self::execute_cancellable(conn, request, limits, || false)
    }
}

impl SqliteAdapter {
    /// Execute a bounded read with a cooperative cancellation check before
    /// the first step, including when SQLite was busy preparing the SQL.
    pub fn execute_cancellable(
        conn: &Connection,
        request: &ExecuteRequest,
        limits: &Limits,
        cancelled: impl Fn() -> bool,
    ) -> Result<BatchResult, ContractError> {
        Self::read_window(conn, request, limits, 0, |_| {}, cancelled)
    }

    /// Skip a known row prefix, then count any remaining whole Browse pages
    /// using the same byte and row boundaries as the returned batch. Query
    /// pulls already know their exact row offset and never skip whole pages.
    pub(crate) fn read_window(
        conn: &Connection,
        request: &ExecuteRequest,
        limits: &Limits,
        mut pages_to_skip: u64,
        mut next_page: impl FnMut(u64),
        cancelled: impl Fn() -> bool,
    ) -> Result<BatchResult, ContractError> {
        let prepared = Self::prepare_read_only(conn, &request.sql);
        check_before_step(&cancelled)?;
        let mut stmt = prepared?;
        let columns: Vec<String> = stmt.column_names().map(str::to_owned).collect();
        let ncols = stmt.column_count();
        if ncols > limits.cells_per_row_max {
            return Err(error::resource_limit(
                "result column count exceeds cells_per_row ceiling",
                db900db_connectors::LimitKind::CellsPerRow.label(),
            ));
        }
        // Bind parameters as typed values (no interpolation).
        let params: Vec<rusqlite::types::Value> = request
            .params
            .iter()
            .map(value::dbvalue_to_param)
            .collect::<Result<_, _>>()?;
        let mut rows = stmt
            .query(rusqlite::params_from_iter(params.iter()))
            .map_err(error::normalize)?;

        let mut collected: Vec<Row> = Vec::new();
        let framing = Envelope::empty().estimated_encoded_bytes();
        let mut total_bytes = framing;
        let mut page_start = request.skip;
        let mut page_rows = 0;
        let mut truncated = false;
        let mut skipped: u64 = 0;

        // sqlite3_interrupt may have no effect before any statement is
        // running. Do not start stepping after a cancellation during prepare.
        check_before_step(&cancelled)?;
        loop {
            if skipped < request.skip {
                match rows.next().map_err(error::normalize)? {
                    Some(_) => {
                        skipped += 1;
                        continue;
                    }
                    None => break,
                }
            }
            if pages_to_skip == 0 && page_rows >= limits.batch_row_absolute {
                // At the row ceiling: probe one more step to decide truncation.
                if rows.next().map_err(error::normalize)?.is_some() {
                    truncated = true;
                }
                break;
            }
            let row = match rows.next().map_err(error::normalize)? {
                Some(r) => r,
                None => break,
            };
            let mut cells: Vec<db900db_connectors::DbValue> = Vec::with_capacity(ncols);
            let mut row_bytes: usize = 32; // per-row framing
            for i in 0..ncols {
                let vr = row.get_ref(i).map_err(error::normalize)?;
                let dbv = value::value_ref_to_dbvalue(vr, limits)?;
                row_bytes += dbv.estimated_encoded_bytes();
                cells.push(dbv);
            }
            if page_rows == limits.batch_row_absolute
                || total_bytes + row_bytes > limits.batch_byte_absolute
            {
                if pages_to_skip == 0 || page_rows == 0 {
                    truncated = true;
                    break;
                }
                // This row is the first row of the next page. Do not lose it
                // when reconstructing an earlier boundary after a cache miss.
                pages_to_skip -= 1;
                page_start += page_rows as u64;
                next_page(page_start);
                page_rows = 0;
                total_bytes = framing;
                if total_bytes + row_bytes > limits.batch_byte_absolute {
                    truncated = true;
                    break;
                }
            }
            total_bytes += row_bytes;
            page_rows += 1;
            if pages_to_skip == 0 {
                collected.push(Row { values: cells });
            }
        }

        let envelope = Envelope { rows: collected };
        // Final contract DoS guard: covers the remaining per-cell ceilings
        // (numeric text, nesting depth, temporal range) not checked inline.
        envelope.validate(limits)?;

        Ok(BatchResult {
            columns,
            envelope,
            truncated,
        })
    }
}

fn check_before_step(cancelled: &impl Fn() -> bool) -> Result<(), ContractError> {
    if cancelled() {
        return Err(ContractError::new(
            ErrorCategory::Cancelled,
            RetryClassification::Never,
            "The operation was cancelled before the statement ran.",
            None,
            None,
            SqliteAdapter::CANCELLED_BEFORE_STEP,
        ));
    }
    Ok(())
}

/// Reject SQLite URI query strings on profile paths.
///
/// `SQLITE_OPEN_URI` is set so `:memory:` and ordinary filesystem paths work.
/// A user- or renderer-supplied `file:...?mode=` (or any `?`) must not reach
/// the engine. `:memory:` is the only reserved pseudo-path.
fn reject_uri_query(path: &str) -> Result<(), ContractError> {
    if path == ":memory:" {
        return Ok(());
    }
    if path.contains('?') {
        return Err(ContractError::new(
            ErrorCategory::Connection,
            RetryClassification::Never,
            "sqlite profile path must not contain a URI query string",
            None,
            None,
            "sqlite.uri_query_rejected",
        ));
    }
    if path.to_ascii_lowercase().starts_with("file:") {
        return Err(ContractError::new(
            ErrorCategory::Connection,
            RetryClassification::Never,
            "sqlite profile path must be a filesystem path, not a file: URI",
            None,
            None,
            "sqlite.uri_scheme_rejected",
        ));
    }
    if path.starts_with("\\\\") || path.starts_with("//") {
        return Err(ContractError::new(
            ErrorCategory::Connection,
            RetryClassification::Never,
            "sqlite profile path must not be a network share",
            None,
            None,
            "sqlite.network_path_rejected",
        ));
    }
    Ok(())
}

fn non_read_statement() -> ContractError {
    ContractError::new(
        ErrorCategory::AuthPermission,
        RetryClassification::Never,
        "only a single supported read or its EXPLAIN plan is allowed",
        None,
        None,
        "sqlite.non_read_statement",
    )
}
