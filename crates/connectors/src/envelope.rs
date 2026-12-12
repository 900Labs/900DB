//! The bounded result envelope and its denial-of-service guard.
//!
//! [`Envelope`] is the concrete payload that carries result rows across the
//! boundary (it is what gets wrapped by [`crate::wire::Enveloped`] on the wire).
//! [`Envelope::validate`] checks row count, encoded size, cell limits, and
//! nesting depth in linear time. Validate before allocating a serialized
//! buffer or renderer state.

use serde::{Deserialize, Serialize};

use crate::error::{ContractError, ErrorCategory, RetryClassification};
use crate::limits::{LimitKind, Limits};
use crate::value::DbValue;

/// One row of cells. Positional (relational); document engines map a document
/// into a single [`DbValue::Json`] / [`DbValue::Bson`] cell or a typed cell set
/// as suits the view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub values: Vec<DbValue>,
}

/// The bounded result envelope (a batch of rows).
///
/// This is the concrete payload validated against [`Limits`]. On the wire it is
/// carried inside [`crate::wire::Enveloped<Envelope>`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    pub rows: Vec<Row>,
}

impl Envelope {
    /// Construct an empty envelope.
    pub fn empty() -> Self {
        Envelope { rows: Vec::new() }
    }

    /// Conservative upper-bound estimate of this envelope's serialized byte
    /// cost. Exposed so callers/tests can drive exact byte boundaries. Sums
    /// [`DbValue::estimated_encoded_bytes`] plus per-row/per-cell framing.
    pub fn estimated_encoded_bytes(&self) -> usize {
        let mut total = 32; // envelope framing
        for row in &self.rows {
            total += 32; // per-row framing
            for cell in &row.values {
                total += cell.estimated_encoded_bytes();
            }
        }
        total
    }

    /// Validate this envelope against `limits` BEFORE a consumer allocates.
    ///
    /// Rejects (in order): absolute row count, absolute encoded bytes, per-row
    /// cell count, then per-cell string/binary/document/depth/numeric/temporal
    /// ceilings. Returns the FIRST [`ContractError`] of category
    /// [`ErrorCategory::ResourceLimit`] encountered. O(total content).
    ///
    /// This guard runs on already-built in-memory batches produced by an
    /// adapter; it prevents the *delivery* allocation (serialized IPC buffer /
    /// renderer DOM) from being driven by an oversized payload. It does not
    /// itself allocate a serialized form.
    pub fn validate(&self, limits: &Limits) -> Result<(), ContractError> {
        // 1. Absolute row ceiling.
        if self.rows.len() > limits.batch_row_absolute {
            return Err(ContractError::limit(
                LimitKind::BatchRows,
                "batch row count exceeds absolute ceiling",
            ));
        }

        // 2. Absolute encoded-byte ceiling (conservative estimate).
        if self.estimated_encoded_bytes() > limits.batch_byte_absolute {
            return Err(ContractError::limit(
                LimitKind::BatchBytes,
                "batch encoded byte estimate exceeds absolute ceiling",
            ));
        }

        // 3. Per-row cell count + per-cell ceilings.
        for row in &self.rows {
            if row.values.len() > limits.cells_per_row_max {
                return Err(ContractError::limit(
                    LimitKind::CellsPerRow,
                    "row cell count exceeds ceiling",
                ));
            }
            for cell in &row.values {
                cell.validate_cell(limits)?;
            }
        }
        Ok(())
    }
}

/// Reject an envelope that exceeds the preview cap (across batches). Used by a
/// future streaming consumer; defined here so the cap constant is honored in one
/// place. Counts are supplied by the caller (this layer does not accumulate
/// across batches).
pub fn enforce_preview_cap(
    rows_so_far: usize,
    bytes_so_far: usize,
    limits: &Limits,
) -> Result<(), ContractError> {
    if rows_so_far > limits.preview_row_cap {
        return Err(ContractError::new(
            ErrorCategory::ResourceLimit,
            RetryClassification::Never,
            "preview row cap exceeded across batches",
            None,
            None,
            LimitKind::BatchRows.label(),
        ));
    }
    if bytes_so_far > limits.preview_byte_cap {
        return Err(ContractError::new(
            ErrorCategory::ResourceLimit,
            RetryClassification::Never,
            "preview byte cap exceeded across batches",
            None,
            None,
            LimitKind::BatchBytes.label(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::DEFAULT_LIMITS;
    use crate::value::{BinaryContent, BinaryValue};

    #[test]
    fn empty_envelope_is_valid() {
        assert!(Envelope::empty().validate(&DEFAULT_LIMITS).is_ok());
    }

    #[test]
    fn rejects_oversized_inline_binary() {
        // byte_length just over the inline ceiling -> reject (must stream).
        let over = DEFAULT_LIMITS.cell_binary_max + 1;
        let env = Envelope {
            rows: vec![Row {
                values: vec![DbValue::Binary(BinaryValue {
                    byte_length: over as u64,
                    content: BinaryContent::InlineBase64("AAAA".to_string()),
                })],
            }],
        };
        let err = env.validate(&DEFAULT_LIMITS).unwrap_err();
        assert_eq!(err.category, ErrorCategory::ResourceLimit);
    }
}
