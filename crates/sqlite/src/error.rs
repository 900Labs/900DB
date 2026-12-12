//! rusqlite error -> stable, redacted `ContractError` normalization.
//!
//! Native messages can contain complete SQL, paths or arbitrary text chosen
//! by a database trigger. Only structured codes cross this boundary. All
//! guidance, labels and retry decisions come from the adapter.

use db900db_connectors::{ContractError, ErrorCategory, RetryClassification};
use rusqlite::Error as RusqliteError;

// SQLite primary result codes (the low byte of the extended code). Stable
// across SQLite versions (documented in the SQLite C API).
const SQLITE_ERROR: i32 = 1;
const SQLITE_BUSY: i32 = 5;
const SQLITE_LOCKED: i32 = 6;
const SQLITE_NOMEM: i32 = 7;
const SQLITE_READONLY: i32 = 8;
const SQLITE_INTERRUPT: i32 = 9;
const SQLITE_IOERR: i32 = 10;
const SQLITE_CORRUPT: i32 = 11;
const SQLITE_CANTOPEN: i32 = 14;
const SQLITE_TOOBIG: i32 = 18;
const SQLITE_CONSTRAINT: i32 = 19;
const SQLITE_MISMATCH: i32 = 20;
const SQLITE_NOTADB: i32 = 26;

/// Map a rusqlite error into a stable, redacted [`ContractError`].
///
/// Never format the driver error, even as a fallback. In particular,
/// `SqlInputError` carries a copy of the input statement.
pub fn normalize(err: RusqliteError) -> ContractError {
    match err {
        RusqliteError::SqliteFailure(error, _) | RusqliteError::SqlInputError { error, .. } => {
            let primary = error.extended_code.get() & 0xff;
            let (category, retry, label) = classify_primary(primary);
            let (code, guidance) = code_and_guidance(primary);
            ContractError::new(category, retry, guidance, None, Some(code), label)
        }
        RusqliteError::InvalidPath(_) => ContractError::new(
            ErrorCategory::Connection,
            RetryClassification::Never,
            "Invalid database path. Choose a local SQLite file.",
            None,
            Some("RUSQLITE"),
            "sqlite.connection",
        ),
        driver_error => ContractError::new(
            ErrorCategory::QuerySyntax,
            RetryClassification::Never,
            match driver_error {
                RusqliteError::InvalidParameterCount(..)
                | RusqliteError::InvalidParameterName(_) => {
                    "Check the statement for missing or incorrect parameters."
                }
                _ => "SQLite could not process the statement. Check the columns and value types.",
            },
            None,
            Some("RUSQLITE"),
            "sqlite.rusqlite_error",
        ),
    }
}

/// Classify a SQLite primary result code into a stable category + retry + label.
fn classify_primary(primary: i32) -> (ErrorCategory, RetryClassification, &'static str) {
    match primary {
        SQLITE_INTERRUPT => (
            ErrorCategory::Cancelled,
            RetryClassification::SafeReadOnlyRetryOnly,
            "sqlite.interrupt",
        ),
        SQLITE_BUSY | SQLITE_LOCKED => (
            ErrorCategory::Timeout,
            RetryClassification::SafeReadOnlyRetryOnly,
            "sqlite.locked",
        ),
        SQLITE_CANTOPEN | SQLITE_IOERR => (
            ErrorCategory::Connection,
            RetryClassification::SafeReadOnlyRetryOnly,
            "sqlite.connection",
        ),
        // A write/DDL attempted on the read-only connection. This IS the
        // read-only enforcement firing (DEC-0003): permission denied, no retry.
        SQLITE_READONLY => (
            ErrorCategory::AuthPermission,
            RetryClassification::Never,
            "sqlite.readonly",
        ),
        SQLITE_NOMEM | SQLITE_TOOBIG => (
            ErrorCategory::ResourceLimit,
            RetryClassification::Never,
            "sqlite.resource",
        ),
        SQLITE_CORRUPT | SQLITE_NOTADB => (
            ErrorCategory::Unknown,
            RetryClassification::Never,
            "sqlite.corrupt",
        ),
        SQLITE_CONSTRAINT | SQLITE_MISMATCH | SQLITE_ERROR => (
            ErrorCategory::QuerySyntax,
            RetryClassification::Never,
            "sqlite.query",
        ),
        _ => (
            ErrorCategory::Unknown,
            RetryClassification::Never,
            "sqlite.unknown",
        ),
    }
}

/// Safe engine code and user guidance, including for unrecognized codes.
fn code_and_guidance(primary: i32) -> (&'static str, &'static str) {
    match primary {
        SQLITE_ERROR => ("SQLITE_ERROR", "Check the SQL syntax, table names and column names."),
        SQLITE_BUSY => ("SQLITE_BUSY", "The database is busy. Wait for other operations to finish."),
        SQLITE_LOCKED => ("SQLITE_LOCKED", "The database is locked. Check for an open transaction."),
        SQLITE_NOMEM => ("SQLITE_NOMEM", "SQLite ran out of memory. Reduce the size of the operation."),
        SQLITE_READONLY => ("SQLITE_READONLY", "The database is read-only. Check the session mode and file permissions."),
        SQLITE_INTERRUPT => ("SQLITE_INTERRUPT", "The operation was interrupted."),
        SQLITE_IOERR => ("SQLITE_IOERR", "Database I/O failed. Check storage availability and file permissions."),
        SQLITE_CORRUPT => ("SQLITE_CORRUPT", "SQLite detected corruption. Check the database against a backup."),
        SQLITE_CANTOPEN => ("SQLITE_CANTOPEN", "Cannot open the database. Check that the file exists and you have permission to access it."),
        SQLITE_TOOBIG => ("SQLITE_TOOBIG", "A value exceeds the SQLite size limit. Reduce the value size."),
        SQLITE_CONSTRAINT => ("SQLITE_CONSTRAINT", "A database constraint rejected the change. Check the values and table rules."),
        SQLITE_MISMATCH => ("SQLITE_MISMATCH", "Check that the values match the required column types."),
        SQLITE_NOTADB => ("SQLITE_NOTADB", "SQLite could not read the file as a database. Check the file format."),
        _ => ("SQLITE_UNKNOWN", "SQLite could not complete the operation. Check the database and session state."),
    }
}

/// Build a resource-limit [`ContractError`] (used by the streaming bounds and
/// cell guards). The detail text is still redacted.
pub(crate) fn resource_limit(detail: &str, label: &str) -> ContractError {
    ContractError::new(
        ErrorCategory::ResourceLimit,
        RetryClassification::Never,
        detail,
        None,
        None,
        label,
    )
}

/// Build a query/syntax [`ContractError`] (used for unsupported bind values).
pub(crate) fn query_error(detail: &str, label: &str) -> ContractError {
    ContractError::new(
        ErrorCategory::QuerySyntax,
        RetryClassification::Never,
        detail,
        None,
        None,
        label,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::ffi::{Error as FfiError, ErrorCode};

    fn sqlite_failure(code: ErrorCode, extended: i32, msg: Option<&str>) -> RusqliteError {
        RusqliteError::SqliteFailure(
            FfiError {
                code,
                extended_code: extended.try_into().expect("nonzero SQLite error code"),
            },
            msg.map(|s| s.to_string()),
        )
    }

    #[test]
    fn interrupt_maps_to_cancelled() {
        let e = normalize(sqlite_failure(
            ErrorCode::OperationInterrupted,
            9,
            Some("interrupted"),
        ));
        assert_eq!(e.category, ErrorCategory::Cancelled);
        assert_eq!(e.retry, RetryClassification::SafeReadOnlyRetryOnly);
        assert_eq!(
            e.engine_code.as_ref().map(|c| c.as_str()),
            Some("SQLITE_INTERRUPT")
        );
        assert_eq!(e.label.as_str(), "sqlite.interrupt");
    }

    #[test]
    fn readonly_maps_to_auth_permission() {
        let e = normalize(sqlite_failure(
            ErrorCode::ReadOnly,
            8,
            Some("attempt to write a readonly database"),
        ));
        assert_eq!(e.category, ErrorCategory::AuthPermission);
        assert_eq!(e.retry, RetryClassification::Never);
        assert_eq!(
            e.engine_code.as_ref().map(|c| c.as_str()),
            Some("SQLITE_READONLY")
        );
    }

    #[test]
    fn cantopen_maps_to_connection() {
        let e = normalize(sqlite_failure(
            ErrorCode::CannotOpen,
            SQLITE_CANTOPEN | (1 << 8),
            Some("unable to open database file: /synthetic/path_marker.sqlite"),
        ));
        assert_eq!(e.category, ErrorCategory::Connection);
        assert_eq!(e.retry, RetryClassification::SafeReadOnlyRetryOnly);
        assert_eq!(e.label.as_str(), "sqlite.connection");
        assert_eq!(e.engine_code.as_ref().unwrap().as_str(), "SQLITE_CANTOPEN");
        assert!(!format!("{e:?}").contains("path_marker"));
    }

    #[test]
    fn driver_only_errors_do_not_echo_their_payload() {
        for error in [
            RusqliteError::InvalidPath("/synthetic/driver_marker.sqlite".into()),
            RusqliteError::InvalidColumnName("driver_marker".into()),
            RusqliteError::InvalidParameterName(":driver_marker".into()),
        ] {
            let e = normalize(error);
            assert!(!format!("{e:?}").contains("driver_marker"));
            assert_eq!(e.retry, RetryClassification::Never);
            assert!(!e.redacted_message.as_str().is_empty());
        }
    }

    #[test]
    fn driver_text_cannot_change_public_fields_even_for_unknown_codes() {
        let raw = "no such table: synthetic_password=leaktoken99XYZ";
        for code in [SQLITE_ERROR, SQLITE_CONSTRAINT, SQLITE_IOERR, 255] {
            let with_text = normalize(sqlite_failure(ErrorCode::Unknown, code, Some(raw)));
            let without_text = normalize(sqlite_failure(ErrorCode::Unknown, code, None));
            assert_eq!(with_text, without_text);
            assert!(!format!("{with_text:?}").contains("leaktoken99XYZ"));
            assert!(!with_text.redacted_message.as_str().is_empty());
        }
    }
}
