//! `db900db-export`: spreadsheet-safe CSV + lossless NDJSON encoders and an
//! atomic streaming writer.
//!
//! ## Export components
//!
//! - [`CsvEncoder`] writes spreadsheet-safe CSV by default by neutralizing
//!   formula-like text. [`CsvMode`] also offers a raw mode to library callers.
//! - [`NdjsonEncoder`] writes lossless typed NDJSON using
//!   [`db900db_connectors::DbValue`].
//! - [`StreamingWriter`] writes to a new, randomized sibling file, then flushes,
//!   syncs and renames it on success. Failure or cancellation triggers
//!   best-effort cleanup of the writer's temporary file.
//! - [`pipeline::stream`] pulls one row at a time from a [`pipeline::RowSource`]
//!   and checks for cancellation before the first row and then every
//!   [`CANCEL_CHECK_EVERY`] rows, at end of input and before publication.
//!   Tests exercise cancellation, write failure and bounded memory over a
//!   million rows.
//!
//! ## Boundary
//!
//! Depends inward on [`db900db_connectors`] only (consumed, not modified). No
//! async runtime, no tokio, no `csv` crate, no network egress, no UI/credential
//! concerns. Encoding and local file operations are synchronous.
//!
//! See `docs/user-guide/exports.md` for the desktop export workflow.

pub mod csv;
pub mod ndjson;
pub mod pipeline;
pub mod result;
pub mod writer;

pub use csv::{CsvEncoder, CsvMode};
pub use ndjson::NdjsonEncoder;
pub use pipeline::{stream, stream_arc, RowSource, CANCEL_CHECK_EVERY};
pub use result::{ExportError, ExportFormat, ExportResult, RowEncoder};
pub use writer::StreamingWriter;
