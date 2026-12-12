//! Lossless typed NDJSON encoder.
//!
//! One JSON value per line. Each row is serialized as a positional JSON array
//! of its cells, and each cell is rendered through the M0-04 serde
//! representation of [`DbValue`] (adjacent-tagged `{"kind":"...","value":...}`).
//! Because integers/decimals/floats are carried as decimal strings and
//! NaN/±Inf are explicit tags, a row round-trips EXACTLY through
//! `serde_json` (e.g. `9007199254740993` is not coerced through `f64`).
//!
//! A line is the JSON array followed by a single `\n`. There is no trailing
//! separator line; a finalized file contains exactly one line per row.

use db900db_connectors::Row;

use crate::result::{ExportError, ExportFormat, RowEncoder};

/// The NDJSON encoder. Cheap to construct; holds no state.
#[derive(Debug, Default, Clone, Copy)]
pub struct NdjsonEncoder;

impl NdjsonEncoder {
    pub fn new() -> Self {
        NdjsonEncoder
    }
}

impl RowEncoder for NdjsonEncoder {
    fn format(&self) -> ExportFormat {
        ExportFormat::Ndjson
    }

    fn encode_row(&self, row: &Row, out: &mut String) -> Result<(), ExportError> {
        // Serialize the positional cell vector directly as a bare JSON array of
        // tagged cell objects. `row.values: Vec<DbValue>` already derives the
        // M0-04 adjacent-tagged serde model, so this is lossless by construction.
        let json = serde_json::to_string(&row.values)?;
        out.push_str(&json);
        out.push('\n');
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use db900db_connectors::{BinaryContent, BinaryValue, DbValue, FloatRepr};

    fn row(cells: &[DbValue]) -> Row {
        Row {
            values: cells.to_vec(),
        }
    }

    /// Round-trip a row through the encoder and serde_json, asserting the
    /// decoded cells equal the originals cell-for-cell.
    fn round_trip(cells: &[DbValue]) {
        let encoder = NdjsonEncoder::new();
        let mut out = String::new();
        encoder.encode_row(&row(cells), &mut out).unwrap();

        // Exactly one line terminated by '\n', no extra trailing line.
        assert!(out.ends_with('\n'), "line must end with newline: {out:?}");
        let line = out.strip_suffix('\n').unwrap();
        assert!(
            !line.contains('\n'),
            "expected exactly one line, got: {out:?}"
        );

        let decoded: Vec<DbValue> =
            serde_json::from_str(line).expect("NDJSON line must deserialize back to Vec<DbValue>");
        assert_eq!(
            decoded.as_slice(),
            cells,
            "NDJSON round-trip mismatch for line: {line}"
        );
    }

    #[test]
    fn lossless_big_integer() {
        // Beyond f64 safe-integer range (2^53 + 1). Must NOT collapse to f64.
        round_trip(&[DbValue::Integer {
            digits: "9007199254740993".to_string(),
            bits: 64,
            signed: true,
        }]);
    }

    #[test]
    fn lossless_float_specials() {
        round_trip(&[
            DbValue::Float(FloatRepr::Nan),
            DbValue::Float(FloatRepr::PositiveInfinity),
            DbValue::Float(FloatRepr::NegativeInfinity),
            DbValue::Float(FloatRepr::Finite("3.14159".to_string())),
            DbValue::Float(FloatRepr::Finite("-0.0".to_string())),
        ]);
    }

    #[test]
    fn lossless_binary_and_null() {
        round_trip(&[
            DbValue::Null,
            DbValue::Binary(BinaryValue {
                byte_length: 3,
                content: BinaryContent::InlineBase64("YWJj".to_string()),
            }),
        ]);
    }

    #[test]
    fn nan_serializes_as_tag_not_null() {
        let mut out = String::new();
        NdjsonEncoder::new()
            .encode_row(&row(&[DbValue::Float(FloatRepr::Nan)]), &mut out)
            .unwrap();
        // NaN must be a structured tag, never a bare JSON `null`.
        assert!(out.contains("\"nan\""), "NaN not tagged: {out}");
        assert!(
            !out.trim_end().ends_with("null"),
            "NaN leaked as null: {out}"
        );
    }

    #[test]
    fn multi_cell_row_is_array() {
        let mut out = String::new();
        NdjsonEncoder::new()
            .encode_row(
                &row(&[
                    DbValue::Null,
                    DbValue::Boolean(true),
                    DbValue::Integer {
                        digits: "5".to_string(),
                        bits: 8,
                        signed: false,
                    },
                ]),
                &mut out,
            )
            .unwrap();
        let line = out.strip_suffix('\n').unwrap();
        assert!(
            line.starts_with('[') && line.ends_with(']'),
            "not an array: {line}"
        );
        // Three tagged cell objects.
        assert_eq!(line.matches("\"kind\"").count(), 3);
    }
}
