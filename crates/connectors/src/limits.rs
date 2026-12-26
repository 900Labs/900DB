//! Default limits for result envelopes.
//!
//! These limits bound the size of result data. Evaluate changes with benchmarks
//! and a denial-of-service review.

/// 1 KiB for conservative byte math.
pub const KIB: usize = 1024;
/// 1 MiB for conservative byte math.
pub const MIB: usize = 1024 * 1024;

/// Limits for each batch, cell, and preview.
///
/// Batch and preview byte limits apply to the envelope estimate. Serialized
/// JSON can be larger. An adapter may choose a lower row ceiling.
///
/// - Batch target: ≤ 100 rows / ≤ 256 KiB.
/// - Absolute ceiling: 200 rows / 512 KiB.
/// - Preview cap: 1 000 rows / 8 MiB.
/// - Cell string/binary/document length + nesting-depth ceilings: concrete
///   numbers below, negative-tested before renderer allocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Soft batch row target (100 by default).
    pub batch_row_target: usize,
    /// Soft estimated batch size target (256 KiB).
    pub batch_byte_target: usize,
    /// Hard batch row ceiling (200). A batch with more rows is rejected.
    pub batch_row_absolute: usize,
    /// Hard estimated batch size ceiling (512 KiB).
    pub batch_byte_absolute: usize,
    /// Preview cap across batches (1 000 rows) before truncation/close.
    pub preview_row_cap: usize,
    /// Estimated preview size cap across batches (8 MiB).
    pub preview_byte_cap: usize,
    /// Maximum cells per row, which bounds the size of wide results.
    pub cells_per_row_max: usize,
    /// Maximum UTF-8 byte length of a `Text`/opaque-display cell.
    pub cell_string_max: usize,
    /// Maximum raw byte length of an INLINE binary cell (larger MUST stream).
    pub cell_binary_max: usize,
    /// Maximum text length of a JSON/BSON document cell.
    pub cell_document_max: usize,
    /// Maximum nesting depth of a JSON/BSON document cell.
    pub nesting_depth_max: usize,
    /// Maximum length of a numeric (integer/decimal/float) decimal-text cell.
    pub numeric_text_max: usize,
    /// Maximum length of a binary stream-reference handle/mime string.
    pub stream_handle_max: usize,
}

/// Default limits used for bounded results.
pub const DEFAULT_LIMITS: Limits = Limits {
    batch_row_target: 100,
    batch_byte_target: 256 * KIB,
    batch_row_absolute: 200,
    batch_byte_absolute: 512 * KIB,
    preview_row_cap: 1_000,
    preview_byte_cap: 8 * MIB,
    cells_per_row_max: 1_024,
    cell_string_max: 64 * KIB,
    cell_binary_max: 64 * KIB,
    cell_document_max: 64 * KIB,
    nesting_depth_max: 64,
    numeric_text_max: 128,
    stream_handle_max: 256,
};

/// Maximum base64 text length for an inline binary of `raw_bytes` raw bytes
/// (standard 4/3 expansion, rounded up). Used to reject oversized inline base64.
pub const fn cell_binary_base64_max(raw_bytes: usize) -> usize {
    // ceil(raw_bytes / 3) * 4, const-evaluable.
    raw_bytes.div_ceil(3) * 4
}

/// Identifies which limit a [`crate::error::ContractError`] of category
/// `ResourceLimit` refers to. Exposed so tests can assert the discriminating
/// kind, and so a future caller can map a violation to user-facing guidance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)]
pub enum LimitKind {
    BatchRows,
    BatchBytes,
    CellsPerRow,
    CellString,
    CellBinary,
    CellDocument,
    CellNumeric,
    NestingDepth,
    Temporal,
}

impl LimitKind {
    /// Short stable machine label used as the error's safe code/label field.
    pub const fn label(self) -> &'static str {
        match self {
            LimitKind::BatchRows => "limit.batch_rows",
            LimitKind::BatchBytes => "limit.batch_bytes",
            LimitKind::CellsPerRow => "limit.cells_per_row",
            LimitKind::CellString => "limit.cell_string",
            LimitKind::CellBinary => "limit.cell_binary",
            LimitKind::CellDocument => "limit.cell_document",
            LimitKind::CellNumeric => "limit.cell_numeric",
            LimitKind::NestingDepth => "limit.nesting_depth",
            LimitKind::Temporal => "limit.temporal_range",
        }
    }
}
