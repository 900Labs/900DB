//! Redacted-by-construction error taxonomy for the metadata store.
//!
//! Every refusal the store can raise is one [`MetaError`] variant. Following
//! the `db900db-secrets` precedent, no variant carries a filesystem path,
//! caller-supplied text, or SQLite message text: `Display` names only the
//! operation, the fixed file/directory names, and integer versions, so every
//! string conversion is safe for logs and (in part 2) renderer-facing
//! surfaces. `Debug` is derived and equally path-free because no variant has
//! a path-shaped field.

use std::fmt;

/// A failure or refusal raised by the metadata store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetaError {
    /// The caller-supplied migration set is not a contiguous ladder starting
    /// at version 1 with non-empty names and scripts. Nothing was opened or
    /// created. (Programming error; the production set is fixed in code.)
    InvalidMigrationSet,
    /// The database's recorded schema version `db` is newer than the highest
    /// migration version `binary` known to this build. Refused: the database
    /// was not touched and no backup was written.
    DowngradeBlocked { db: u32, binary: u32 },
    /// The pre-migration backup of the database (at version `pre_version`)
    /// could not be created. The migration was refused fail-closed; the
    /// database is unchanged.
    BackupFailed { pre_version: u32 },
    /// The migration to `version` failed and was rolled back completely
    /// (schema script and version bump share one transaction). The database
    /// remains at the previous version; the pre-migration backup file
    /// remains on disk as a valid snapshot and is replaced by the next
    /// attempt.
    MigrationFailed { version: u32 },
    /// Preservation or removal of the corrupt SQLite file set could not be
    /// completed, or SQLite sidecars exist without their main database.
    /// The store was not opened.
    PreserveFailed,
    /// The corrupt original was preserved under the recovery directory, but
    /// creating the replacement store failed. The preserved original is
    /// intact; retry after resolving the environment.
    CorruptRecovered,
    /// The database state or bookkeeping could not be read consistently.
    Unreadable,
    /// A filesystem step failed. The label names the fixed operation only.
    IoFailed(&'static str),
    /// The database could not be created or opened as SQLite.
    OpenFailed,
    /// A typed-API write failed at the SQLite layer. The label names the
    /// fixed operation only (never statement or value content).
    StoreWriteFailed(&'static str),
    /// A typed-API read failed at the SQLite layer. The label names the
    /// fixed operation only.
    StoreReadFailed(&'static str),
    /// The preference key exceeds the key-length ceiling (characters).
    /// Refused before anything was stored; the oversized key is never echoed.
    PreferenceKeyTooLong,
    /// The preference value exceeds the value-size ceiling (bytes). Refused
    /// before anything was stored; the oversized value is never echoed.
    PreferenceValueTooLong,
    /// The preference table is at its row cap, so a NEW key was refused;
    /// updating an existing key still works.
    PreferencesFull,
    /// The draft text exceeds the draft-size ceiling (bytes). The draft was
    /// not saved; the oversized text is never echoed.
    DraftTextTooLong,
    /// The history statement text exceeds its ceiling (bytes). The entry was
    /// not recorded; the oversized text is never echoed.
    HistorySqlTooLong,
    /// A history kind/outcome label exceeds its ceiling. The entry was not
    /// recorded; the oversized label is never echoed.
    HistoryFieldTooLong,
}

impl fmt::Display for MetaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMigrationSet => f.write_str(
                "metadata migration set is invalid: versions must be contiguous starting at 1 with non-empty names and scripts",
            ),
            Self::DowngradeBlocked { db, binary } => write!(
                f,
                "metadata database is at schema version {db} but this build knows migrations only up to version {binary}; downgrade refused: the database was not touched and no backup was written"
            ),
            Self::BackupFailed { pre_version } => write!(
                f,
                "pre-migration backup of the metadata database (version {pre_version}) could not be created; migration refused and the database is unchanged at version {pre_version}"
            ),
            Self::MigrationFailed { version } => write!(
                f,
                "metadata migration to version {version} failed and was rolled back entirely; the database remains at the previous version; the pre-migration backup file remains on disk as a valid snapshot and is replaced by the next attempt"
            ),
            Self::PreserveFailed => f.write_str(
                "the metadata database and its SQLite sidecars could not be safely prepared for recovery; the store was not opened. Check the metadata store and recovery directory before retrying",
            ),
            Self::CorruptRecovered => f.write_str(
                "the unreadable metadata database file was preserved under the recovery directory, but creating the replacement store failed; the preserved original is intact",
            ),
            Self::Unreadable => f.write_str(
                "the metadata database could not be read consistently. Check for other processes using the metadata store and check its file permissions before retrying",
            ),
            Self::IoFailed(step) => write!(f, "metadata store filesystem step '{step}' failed"),
            Self::OpenFailed => {
                f.write_str("the metadata database could not be created or opened as SQLite")
            }
            Self::StoreWriteFailed(step) => {
                write!(f, "metadata store write '{step}' failed")
            }
            Self::StoreReadFailed(step) => {
                write!(f, "metadata store read '{step}' failed")
            }
            Self::PreferenceKeyTooLong => f.write_str(
                "preference key exceeds the 128-character ceiling; refused without storing anything and the key is not echoed",
            ),
            Self::PreferenceValueTooLong => f.write_str(
                "preference value exceeds the 8192-byte ceiling; refused without storing anything and the value is not echoed",
            ),
            Self::PreferencesFull => f.write_str(
                "the preference table is at its row cap; a new key was refused, but updating an existing key still works",
            ),
            Self::DraftTextTooLong => f.write_str(
                "draft text exceeds the 65536-byte ceiling; the draft was not saved and the text is not echoed",
            ),
            Self::HistorySqlTooLong => f.write_str(
                "history statement text exceeds the 65536-byte ceiling; the entry was not recorded and the text is not echoed",
            ),
            Self::HistoryFieldTooLong => f.write_str(
                "history kind or outcome label exceeds its ceiling; the entry was not recorded",
            ),
        }
    }
}

impl std::error::Error for MetaError {}

#[cfg(test)]
mod tests {
    use super::MetaError;

    const EVERY_VARIANT: &[MetaError] = &[
        MetaError::InvalidMigrationSet,
        MetaError::DowngradeBlocked { db: 41, binary: 7 },
        MetaError::BackupFailed { pre_version: 3 },
        MetaError::MigrationFailed { version: 9 },
        MetaError::PreserveFailed,
        MetaError::CorruptRecovered,
        MetaError::Unreadable,
        MetaError::IoFailed("create-store-directory"),
        MetaError::OpenFailed,
        MetaError::StoreWriteFailed("append-history"),
        MetaError::StoreReadFailed("list-history"),
        MetaError::PreferenceKeyTooLong,
        MetaError::PreferenceValueTooLong,
        MetaError::PreferencesFull,
        MetaError::DraftTextTooLong,
        MetaError::HistorySqlTooLong,
        MetaError::HistoryFieldTooLong,
    ];

    #[test]
    fn display_is_non_empty_for_every_variant() {
        for error in EVERY_VARIANT {
            assert!(!error.to_string().is_empty(), "{error:?}");
        }
    }

    #[test]
    fn display_carries_no_path_separators_or_drives() {
        // Structural redaction proof: no variant can name a filesystem path,
        // because Display never interpolates anything except integers and
        // compile-time operation labels. Checked here as "no separator
        // characters at all"; the integration suite additionally proves no
        // caller-supplied absolute path leaks end to end.
        for error in EVERY_VARIANT {
            let text = error.to_string();
            assert!(!text.contains('/'), "{error:?}: {text:?}");
            assert!(!text.contains('\\'), "{error:?}: {text:?}");
        }
    }

    #[test]
    fn display_names_both_versions_on_downgrade_block() {
        let text = MetaError::DowngradeBlocked { db: 41, binary: 7 }.to_string();
        assert!(text.contains("41") && text.contains("7"), "{text}");
    }

    #[test]
    fn display_names_the_failed_migration_version() {
        let text = MetaError::MigrationFailed { version: 9 }.to_string();
        assert!(text.contains("9"), "{text}");
    }
}
