//! Export outcome, error, format, and the row-encoder contract shared by the
//! encoders and the streaming writer.
//!
//! [`ExportError`] wraps the connector [`ContractError`] and a plain
//! [`std::io::Error`] so a caller sees a single concrete error type from the
//! export pipeline. Errors are actionable and never carry raw driver text: an
//! `Io`/`Encode` failure is produced by this crate, and a `Contract` failure
//! carries an already-redacted [`ContractError`].
//!
//! [`RowEncoder`] is the small trait every encoder satisfies so the streaming
//! writer can drive any format uniformly while still counting rows and bytes.

use std::fmt;

use db900db_connectors::{ContractError, Row};

/// The export format produced by an encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    /// Spreadsheet-safe (or raw) CSV. Presentation-oriented; may be type-lossy.
    Csv,
    /// Typed NDJSON, one JSON value per line. Lossless via the M0-04 serde model.
    Ndjson,
}

/// Outcome of a completed (finalized) export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportResult {
    /// Number of rows written to the finalized file.
    pub rows_written: u64,
    /// Number of encoded payload bytes written (logical bytes; the finalized
    /// file is at least this large).
    pub bytes_written: u64,
    /// The format that was produced.
    pub format: ExportFormat,
    /// `true` if the export was truncated by a cap before completion. Always
    /// `false` in this slice; the cap path is SPRINT-009 / M0-08b.
    pub truncated: bool,
}

/// Errors raised by the export pipeline.
///
/// Variants:
/// - [`ExportError::Io`] — a filesystem read/write/rename failure.
/// - [`ExportError::Encode`] — a cell/row failed to encode (e.g. an NDJSON serde
///   failure). The message is produced by this crate (not raw driver text).
/// - [`ExportError::Contract`] — a connector contract error carried through.
/// - [`ExportError::Aborted`] — the writer was already aborted by a prior error
///   and cannot be driven further.
/// - [`ExportError::Cancelled`] — a cooperative cancel token was observed by the
///   streaming pipeline. The writer attempts cleanup and leaves the target
///   untouched. Surfaced by [`crate::pipeline::stream`].
/// - [`ExportError::ProtectedDestination`] — a native destination check refused
///   to replace a file in active use.
#[derive(Debug)]
pub enum ExportError {
    Io(std::io::Error),
    Encode(String),
    Contract(ContractError),
    Aborted,
    /// The export was cooperatively cancelled mid-stream.
    Cancelled,
    /// The chosen destination is protected by the caller.
    ProtectedDestination,
}

impl ExportError {
    /// Short, stable, machine-readable category label (bounded; safe to log).
    pub fn label(&self) -> &'static str {
        match self {
            ExportError::Io(_) => "export_io",
            ExportError::Encode(_) => "export_encode",
            ExportError::Contract(_) => "export_contract",
            ExportError::Aborted => "export_aborted",
            ExportError::Cancelled => "export_cancelled",
            ExportError::ProtectedDestination => "export_protected_destination",
        }
    }
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExportError::Io(e) => write!(f, "export io error: {e}"),
            ExportError::Encode(m) => write!(f, "export encode error: {m}"),
            ExportError::Contract(e) => write!(
                f,
                "export contract error: {} ({})",
                e.redacted_message.as_str(),
                e.label.as_str()
            ),
            ExportError::Aborted => {
                write!(f, "export writer aborted by a prior error; cannot continue")
            }
            ExportError::Cancelled => {
                write!(f, "export cancelled by cancel token")
            }
            ExportError::ProtectedDestination => write!(f, "export destination is protected"),
        }
    }
}

impl std::error::Error for ExportError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ExportError::Io(e) => Some(e),
            ExportError::Encode(_)
            | ExportError::Contract(_)
            | ExportError::Aborted
            | ExportError::Cancelled
            | ExportError::ProtectedDestination => None,
        }
    }
}

impl From<std::io::Error> for ExportError {
    fn from(e: std::io::Error) -> Self {
        ExportError::Io(e)
    }
}

impl From<serde_json::Error> for ExportError {
    fn from(e: serde_json::Error) -> Self {
        ExportError::Encode(format!("ndjson serialize: {e}"))
    }
}

impl From<ContractError> for ExportError {
    fn from(e: ContractError) -> Self {
        ExportError::Contract(e)
    }
}

/// Encodes one positional [`Row`] at a time into a growable `String` buffer.
///
/// The buffer is caller-owned so an encoder can be driven incrementally by the
/// streaming writer without per-row allocation churn at the trait boundary.
pub trait RowEncoder {
    /// The format this encoder produces.
    fn format(&self) -> ExportFormat;

    /// Append the encoded form of `row` (including its line terminator) to
    /// `out`. The appended text is treated as opaque UTF-8 bytes by the writer.
    fn encode_row(&self, row: &Row, out: &mut String) -> Result<(), ExportError>;
}
