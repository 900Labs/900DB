//! SQLite read-only engine adapter (M0-07 spike).
//!
//! The first real driver and first real I/O in the project. Implements
//! [`db900db_connectors::EngineAdapter`] against `rusqlite` (bundled SQLite,
//! compiled from C source at build time).
//!
//! See the module docs for the risky paths this adapter proves:
//! - [`adapter`] — open read-only, discover, describe, bounded execute,
//!   interrupt, the read-only / no-extension enforcement, and the gated
//!   session-elevation mutation pair (`open_read_write` +
//!   `execute_mutation`, SPRINT-023b).
//! - [`classify`] — the M1 dialect-aware statement classifier (read-only /
//!   data write / schema change / admin / unknown, CTE resolution,
//!   fail-closed multi-statement rejection) behind the execution gate.
//! - [`browse`] — generated 100-row browse pages: quoted identifiers, bound
//!   equality filters, enum sort, unstable offset paging.
//! - [`value`] — lossless SQLite-to-[`db900db_connectors::DbValue`] type
//!   fidelity (NULL/INTEGER/REAL/TEXT/BLOB).
//! - [`error`] — rusqlite error -> stable, redacted `ContractError` mapping.
//!
//! Scope fence (DEC-0003 + adapter-contract §SQLite): this adapter is
//! read-only by default, never loads extensions, never executes
//! `ATTACH DATABASE`, and never elevates a session on its own. The ONLY write
//! capability is the explicit, caller-driven elevation pair
//! [`SqliteAdapter::open_read_write`] + [`SqliteAdapter::execute_mutation`]
//! (classification-gated, no create-on-typo); it has no async runtime and no
//! credential resolution.

pub mod adapter;
pub mod browse;
pub mod classify;
pub mod error;
pub mod profile;
pub mod quote;
pub mod value;

pub use adapter::{SqliteAdapter, SqliteInterruptHandle};
pub use classify::{Classification, StatementClass};
pub use profile::SqliteProfile;
