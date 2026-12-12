//! SQLite connection profile (M0-07).
//!
//! Per DEC-0002 / M0-09 (deferred): NO secret material lives here. SQLite has
//! no network auth, so a profile is just a local database path (or the special
//! `:memory:` pseudo-path). The path is treated as UNTRUSTED input; it is never
//! logged or surfaced raw beyond the native core.

/// Minimal SQLite connection profile: a local database path.
#[derive(Debug, Clone)]
pub struct SqliteProfile {
    /// Filesystem path to the database file, or `:memory:` for an ephemeral
    /// in-memory database. The adapter opens this READ-ONLY; a non-existent
    /// file is not created. `:memory:` opens a fresh empty read-only database
    /// (tests that need pre-populated data use temp files instead).
    pub path: String,
}

impl SqliteProfile {
    /// Construct a profile from a path-like value.
    pub fn new(path: impl Into<String>) -> Self {
        SqliteProfile { path: path.into() }
    }

    /// `true` if this is the in-memory pseudo-database.
    pub fn is_memory(&self) -> bool {
        self.path == ":memory:"
    }
}
