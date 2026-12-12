//! Minimal engine adapter trait (declared in M0-07).
//!
//! This is the abstract adapter surface that concrete engine adapters
//! implement. It is deliberately MINIMAL for the M0-07 spike: it declares only
//! the connect / discover / describe / execute / interrupt surface needed to
//! prove the first real driver (SQLite). Every value that crosses the boundary
//! is a typed [`DbValue`] carried inside the M0-04 [`Envelope`]; the trait
//! consumes those types without redefining them.
//!
//! ## Dependency direction
//!
//! Per `engineering/system-architecture.md` (line 60): "Core depends on abstract
//! adapter traits... Engine adapters depend inward on connector interfaces."
//! This trait lives in `connectors` — the shared adapter boundary, BUILD-SPEC
//! §4.2 ("Shared connectors defines lifecycle and tagged wire values") — so
//! that `db900db-core` can depend on the trait without depending on any
//! concrete driver, and concrete drivers (`db900db-sqlite`, later
//! `db900db-postgres`, `db900db-mysql`, `db900db-mongo`) depend inward on it.
//! No adapter imports the renderer, the desktop shell, or core.
//!
//! ## Explicit types over dynamic JSON
//!
//! `adapter-contract.md` line 32: "The actual Rust API is selected in M0 and
//! should favor explicit associated types/results over dynamic JSON." This
//! trait therefore exposes [`EngineAdapter::Connection`],
//! [`EngineAdapter::InterruptHandle`], [`EngineAdapter::Profile`], and
//! [`EngineAdapter::BatchResult`] as associated types, and the metadata types
//! ([`DatabaseObject`], [`ObjectDescriptor`]) are explicit structs — not
//! `serde_json::Value` / `Box<dyn Any>`.
//!
//! ## What is deferred (explicitly NOT in M0-07)
//!
//! The full conceptual trait in `adapter-contract.md` ("Conceptual trait") is
//! larger. These are deferred to later packets and are intentionally absent
//! from this surface:
//!
//! - **Export** (`export(ExportRequest, writer) -> ExportEvents`): M0-08
//!   (streaming export spike). The adapter returns bounded [`BatchResult`]
//!   batches here; streaming to a writer is a separate service.
//! - **Transactions** (`begin/commit/rollback`): later. The spike assumes
//!   autocommit read-only; [`OperationProtocol`] documents the transaction
//!   state machine, but no `begin` is exposed yet.
//! - **Write / DDL**: rejected by DEC-0003 (read-only default). The spike opens
//!   `SQLITE_OPEN_READ_ONLY` and MUST NOT expose any write/DDL path. The
//!   conditional safe-write gate is an M1 packet.
//! - **Credential resolution** (`SecretResolver` in `connect(profile,
//!   SecretResolver)`): DEC-0002 / M0-09. SQLite has no network auth, so the
//!   spike's [`EngineAdapter::Profile`] carries only a local file path.
//! - **Full cancel-truth integration**: the spike proves a query is
//!   *interruptible* via [`EngineAdapter::InterruptHandle`]; wiring that into
//!   the supervisor's `cancel-requested -> canceled|unknown` terminal-state
//!   protocol (operation-protocol "Cancellation truth") is M1.
//! - **Versioned capability negotiation / streaming pages / stable keyset
//!   paging**: later packets. [`EngineAdapter::discover`] returns a bounded
//!   `Vec`; paging is not part of this surface.

use crate::envelope::Envelope;
use crate::error::ContractError;
use crate::limits::Limits;
use crate::value::{DbValue, EngineId};

/// Kind of a discovered database object (relational subset for the spike).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ObjectKind {
    Table,
    View,
}

/// A database object discovered by browsing the engine's metadata.
///
/// This is the list item returned by [`EngineAdapter::discover`] (tables and
/// views for SQLite via `sqlite_master`). Field values are ENGINE-SUPPLIED and
/// therefore UNTRUSTED: they are carried verbatim for the spike and are bounded
/// in length by the adapter at construction. They are never used as a freeform
/// secret sink.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseObject {
    /// Unqualified object name (e.g. `synthetic_types`).
    pub name: String,
    /// Object kind.
    pub kind: ObjectKind,
    /// Containing schema/database name, if the engine exposes one. SQLite has a
    /// single `main` schema; `None` means "not reported".
    pub schema: Option<String>,
}

/// Column metadata for one object (from `PRAGMA table_xinfo` for SQLite).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnDescriptor {
    /// Column name (engine-supplied, untrusted text).
    pub name: String,
    /// Declared type / type affinity text (e.g. `INTEGER`, `TEXT`, `BLOB`).
    /// Engine-supplied, untrusted.
    pub declared_type: String,
    /// `true` if the column is nullable (`notnull == 0` in `table_xinfo`).
    pub nullable: bool,
    /// `true` if the column is part of the primary key (`pk > 0`).
    pub primary_key: bool,
}

/// A described object: its identity plus its ordered column list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectDescriptor {
    /// The object this descriptor describes.
    pub object: DatabaseObject,
    /// Columns in declaration order.
    pub columns: Vec<ColumnDescriptor>,
}

/// A read request: one native SQL statement plus its typed bind parameters.
///
/// `sql` is the user's native SQL, run verbatim (the operation protocol does
/// NOT inject `LIMIT` into raw SQL). Parameters are bound as TYPED VALUES via
/// the driver's parameter binding — they are NEVER string-interpolated into
/// `sql` (adapter-contract §"Generated browsing": "generated scalar values
/// bound; identifiers quoted segment-by-segment; sort directions/operators come
/// from enums, never arbitrary string interpolation").
///
/// `skip` is the number of engine result rows to discard before collecting this
/// batch. `next_batch` / offset browse cannot hold a live `rusqlite` cursor
/// across IPC, so the adapter re-executes and skips already-delivered rows.
#[derive(Debug, Clone)]
pub struct ExecuteRequest {
    /// One native SQL statement (the supervisor/classifier guarantees one
    /// statement for the spike; the adapter does not split).
    pub sql: String,
    /// Typed bind parameters, mapped to the engine's native bind by the adapter.
    pub params: Vec<DbValue>,
    /// Result rows to skip before collecting this batch (0 for the first batch).
    pub skip: u64,
}

impl ExecuteRequest {
    /// Construct a parameterless read request (no skip).
    pub fn new(sql: impl Into<String>) -> Self {
        ExecuteRequest {
            sql: sql.into(),
            params: Vec::new(),
            skip: 0,
        }
    }
}

/// A bounded result batch returned by [`EngineAdapter::execute`].
///
/// Carries the result-set column names, the bounded M0-04 [`Envelope`] (rows of
/// typed [`DbValue`] cells), and a `truncated` flag that is `true` when the
/// engine had more rows/bytes than the supplied [`Limits`] allow (the batch was
/// capped at the absolute row/byte ceiling; see the adapter's documented
/// bounded-results policy).
#[derive(Debug, Clone)]
pub struct BatchResult {
    /// Result-set column names, in column order.
    pub columns: Vec<String>,
    /// The bounded payload. This is what the supervisor validates via
    /// [`Envelope::validate`] and pushes into its bounded batch channel.
    pub envelope: Envelope,
    /// `true` iff the result was capped at a row/byte absolute ceiling.
    pub truncated: bool,
}

/// Capability to abort a running query on a connection.
///
/// Implemented by the adapter's [`EngineAdapter::InterruptHandle`] associated
/// type. Calling [`Interrupt::interrupt`] aborts a busy query; it is idempotent
/// (a no-op when no query is running). The resulting engine error is mapped by
/// the adapter to a [`ContractError`] of category
/// [`Cancelled`](crate::error::ErrorCategory::Cancelled).
pub trait Interrupt {
    /// Abort a running query on the associated connection (idempotent).
    fn interrupt(&self);
}

/// Minimal engine adapter trait (M0-07 surface).
///
/// Concrete adapters implement this against their native driver. The associated
/// types keep the surface explicit (no `Box<dyn>`, no dynamic JSON).
pub trait EngineAdapter {
    /// Structured connection profile (engine-specific). For SQLite this is a
    /// local file path / `:memory:`; no secret material lives here (DEC-0002).
    type Profile;
    /// Opaque, owned connection handle (e.g. `rusqlite::Connection`).
    type Connection;
    /// A handle that can interrupt a running query on a [`Self::Connection`].
    type InterruptHandle: Interrupt;

    /// Stable engine identity tag carried by opaque type metadata.
    fn engine() -> EngineId;

    /// Open a connection from `profile`. The connection MUST be read-only by
    /// default (DEC-0003). Returns a [`ContractError`] of category
    /// [`Connection`](crate::error::ErrorCategory::Connection) on failure.
    fn connect(&self, profile: &Self::Profile) -> Result<Self::Connection, ContractError>;

    /// Derive an [`Interrupt`] handle for `conn`. The handle is safe to move
    /// across threads (std::thread) and call while a query runs on `conn`.
    fn interrupt_handle(conn: &Self::Connection) -> Result<Self::InterruptHandle, ContractError>;

    /// Enumerate the user-visible objects (tables/views). Returns a bounded
    /// `Vec`; an engine that exposes none returns an empty `Vec`, NOT an error.
    fn discover(&self, conn: &Self::Connection) -> Result<Vec<DatabaseObject>, ContractError>;

    /// Describe one object's columns (type affinity, nullability, primary key).
    /// An unknown object yields an empty column list, NOT an error.
    fn describe(
        &self,
        conn: &Self::Connection,
        object: &DatabaseObject,
    ) -> Result<ObjectDescriptor, ContractError>;

    /// Execute one bounded read. Iterates the result set, maps each cell to the
    /// correct [`DbValue`] variant, enforces `limits` (rows/bytes/cell/depth),
    /// and returns a bounded [`BatchResult`]. A write/DDL attempted through
    /// this path MUST fail (the connection is read-only).
    fn execute(
        &self,
        conn: &mut Self::Connection,
        request: &ExecuteRequest,
        limits: &Limits,
    ) -> Result<BatchResult, ContractError>;
}
