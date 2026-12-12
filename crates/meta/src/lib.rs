//! 900DB local metadata store (SPRINT-025/026 / M1 packet 9).
//!
//! Implements the BUILD-SPEC §4.4 "Local data" contract for 900DB's OWN
//! state, as a pure, Tauri-free, path-injected library crate:
//!
//! - **Separate metadata DB** — the store lives in its own SQLite database
//!   file (`<dir>/900db-meta.db`), never inside a user database.
//! - **Versioned migrations** — schema changes are an ordered, contiguous
//!   set of [`Migration`]s; each migration (schema script + version bump)
//!   commits inside ONE SQLite transaction, so a failure leaves the database
//!   at the previous version with zero partial schema.
//! - **Backup-before-migration** — before applying pending migrations to an
//!   existing database, the engine snapshots it with `VACUUM INTO` to
//!   `<dir>/backups/900db-meta-v<N>.db` (N = pre-migration version). Backup
//!   failure refuses the migration (fail-closed, database untouched). The
//!   backup is skipped only for a brand-new (absent or schema-empty) file.
//! - **Recovery mode** — a corrupt metadata DB or one with unknown
//!   bookkeeping is preserved at `<dir>/recovery/900db-meta-corrupt-<id>.db`
//!   with any matching SQLite sidecars before a fresh store is built in
//!   its place ([`StartupKind::Recovered`]).
//! - **Downgrade block** — a database whose recorded version is newer than
//!   the highest migration this build knows is refused
//!   ([`MetaError::DowngradeBlocked`]) without touching the file or writing
//!   a backup; 900DB is never a migration authority over newer schemas.
//! - **Non-secret-only by construction** — the schema is bookkeeping plus
//!   the v2 preferences/drafts/history tables; no secret field exists in
//!   this crate, and the typed APIs (SPRINT-026) keep it that way
//!   (credentials are opaque OS-store references and never live here).
//! - **Caps** — all history/log tables are bounded: history rows by
//!   [`HISTORY_CAP`] with same-transaction eviction on every append, the
//!   draft slot by its single-row `CHECK` constraint, and every stored
//!   string by the input ceilings (see the constants on [`MetaStore`]'s
//!   module).
//!
//! Boundary rules: no Tauri, no tokio, no renderer-visible types (path
//! fields such as `Recovered { backup_of }` are engine-internal metadata,
//! typed only — part 2 keeps them native). The wiring assumption is a
//! single store instance per process (see [`MetaStore`]).

#![forbid(unsafe_code)]

pub mod error;
mod recovery;
pub mod store;

pub use error::MetaError;
pub use store::{HistoryEntry, MetaStore, Migration, OpenOutcome, StartupKind};
