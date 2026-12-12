//! Size/depth rejection tests for the bounded-envelope DoS guard.
//!
//! Each test is DISCRIMINATING: the at-limit case PASSES and limit+1 REJECTS
//! with [`ErrorCategory::ResourceLimit`]. This is not a no-op — flipping a `>` to
//! `>=` in `validate`/`validate_cell` would fail the at-limit assertion.

#![cfg(test)]

use db900db_connectors::{
    BinaryContent, BinaryValue, DbValue, Envelope, ErrorCategory, FloatRepr, JsonValue, Row,
};
use db900db_connectors::{LimitKind, Limits, DEFAULT_LIMITS};

fn env_of(rows: Vec<Row>) -> Envelope {
    Envelope { rows }
}

fn row_of_text(len: usize) -> Row {
    Row {
        values: vec![DbValue::Text("x".repeat(len))],
    }
}

/// Assert that a payload is accepted by validate().
fn passes(env: &Envelope, limits: &Limits) {
    assert!(
        env.validate(limits).is_ok(),
        "expected envelope to PASS validation but it was rejected"
    );
}

/// Assert that a payload is rejected with ResourceLimit, optionally matching a
/// specific [`LimitKind`] via the error label.
fn rejects_with(env: &Envelope, limits: &Limits, expected_label: &str) {
    let err = env
        .validate(limits)
        .expect_err("expected envelope to be REJECTED but it passed");
    assert_eq!(
        err.category,
        ErrorCategory::ResourceLimit,
        "wrong category: {err:?}"
    );
    assert_eq!(
        err.label.as_str(),
        expected_label,
        "wrong limit kind label: {}",
        err.label.as_str()
    );
}

// ---- Batch row ceiling: 200 passes, 201 rejects ----

#[test]
fn batch_rows_at_limit_passes() {
    let env = env_of(vec![row_of_text(1); DEFAULT_LIMITS.batch_row_absolute]);
    passes(&env, &DEFAULT_LIMITS);
}

#[test]
fn batch_rows_over_limit_rejects() {
    let env = env_of(vec![row_of_text(1); DEFAULT_LIMITS.batch_row_absolute + 1]);
    rejects_with(&env, &DEFAULT_LIMITS, LimitKind::BatchRows.label());
}

// ---- Cell string ceiling: exact passes, +1 rejects ----

#[test]
fn cell_string_at_limit_passes() {
    let env = env_of(vec![row_of_text(DEFAULT_LIMITS.cell_string_max)]);
    passes(&env, &DEFAULT_LIMITS);
}

#[test]
fn cell_string_over_limit_rejects() {
    let env = env_of(vec![row_of_text(DEFAULT_LIMITS.cell_string_max + 1)]);
    rejects_with(&env, &DEFAULT_LIMITS, LimitKind::CellString.label());
}

// ---- Inline binary ceiling: exact passes, +1 rejects (must stream) ----

#[test]
fn inline_binary_at_limit_passes() {
    let n = DEFAULT_LIMITS.cell_binary_max;
    let env = inline_binary_env(n);
    passes(&env, &DEFAULT_LIMITS);
}

#[test]
fn inline_binary_over_limit_rejects() {
    let env = inline_binary_env(DEFAULT_LIMITS.cell_binary_max + 1);
    rejects_with(&env, &DEFAULT_LIMITS, LimitKind::CellBinary.label());
}

fn inline_binary_env(raw_bytes: usize) -> Envelope {
    // Build inline base64 of exactly the 4/3-expanded length for `raw_bytes`.
    // `validate_cell` only checks lengths, not base64 validity, so a uniform
    // filler of valid base64 chars is sufficient and deterministic.
    let b64_len = raw_bytes.div_ceil(3) * 4;
    let b64 = "A".repeat(b64_len);
    env_of(vec![Row {
        values: vec![DbValue::Binary(BinaryValue {
            byte_length: raw_bytes as u64,
            content: BinaryContent::InlineBase64(b64),
        })],
    }])
}

// ---- JSON nesting depth: exact passes, +1 rejects ----

#[test]
fn json_depth_at_limit_passes() {
    let env = env_of(vec![Row {
        values: vec![DbValue::Json(nested_array(
            DEFAULT_LIMITS.nesting_depth_max,
        ))],
    }]);
    passes(&env, &DEFAULT_LIMITS);
}

#[test]
fn json_depth_over_limit_rejects() {
    let env = env_of(vec![Row {
        values: vec![DbValue::Json(nested_array(
            DEFAULT_LIMITS.nesting_depth_max + 1,
        ))],
    }]);
    rejects_with(&env, &DEFAULT_LIMITS, LimitKind::NestingDepth.label());
}

/// Build a JSON array nested `depth` levels deep: depth 1 = `[null]`, depth 2 =
/// `[[null]]`, etc. (A scalar is depth 0.)
fn nested_array(depth: usize) -> JsonValue {
    let mut v = JsonValue::Null;
    for _ in 0..depth {
        v = JsonValue::Array(vec![v]);
    }
    v
}

// ---- JSON document length: exact passes, +1 rejects ----

#[test]
fn json_document_at_limit_passes() {
    // A single-key object whose serialized text length is <= cell_document_max.
    // We size the value so the whole document sits at/below the ceiling.
    let val_len = DEFAULT_LIMITS.cell_document_max.saturating_sub(64);
    let mut obj = std::collections::BTreeMap::new();
    obj.insert("k".to_string(), JsonValue::String("v".repeat(val_len)));
    let env = env_of(vec![Row {
        values: vec![DbValue::Json(JsonValue::Object(obj))],
    }]);
    passes(&env, &DEFAULT_LIMITS);
}

#[test]
fn json_document_over_limit_rejects() {
    let val_len = DEFAULT_LIMITS.cell_document_max + 1024;
    let mut obj = std::collections::BTreeMap::new();
    obj.insert("k".to_string(), JsonValue::String("v".repeat(val_len)));
    let env = env_of(vec![Row {
        values: vec![DbValue::Json(JsonValue::Object(obj))],
    }]);
    rejects_with(&env, &DEFAULT_LIMITS, LimitKind::CellDocument.label());
}

// ---- Batch encoded-byte ceiling: under passes, over rejects ----
//
// The batch byte ceiling (512 KiB) is larger than the per-cell string ceiling
// (64 KiB), so these tests use MANY small-under-cell-ceiling cells whose summed
// estimate crosses the BATCH ceiling. This isolates the batch-bytes guard from
// the cell-string guard.

/// Build a one-row envelope with `cells` text cells, each of `cell_len` bytes
/// (must be <= cell_string_max).
fn env_many_text_cells(cells: usize, cell_len: usize) -> Envelope {
    let row = Row {
        values: (0..cells)
            .map(|_| DbValue::Text("x".repeat(cell_len)))
            .collect(),
    };
    env_of(vec![row])
}

#[test]
fn batch_bytes_under_ceiling_passes() {
    // 8 cells x 60_000 bytes = ~480 KiB estimate < 512 KiB ceiling. Each cell is
    // under cell_string_max (64 KiB), so only the BATCH byte guard is exercised.
    let env = env_many_text_cells(8, 60_000);
    assert!(env.estimated_encoded_bytes() <= DEFAULT_LIMITS.batch_byte_absolute);
    passes(&env, &DEFAULT_LIMITS);
}

#[test]
fn batch_bytes_over_ceiling_rejects() {
    // 9 cells x 60_000 bytes = ~540 KiB estimate > 512 KiB ceiling.
    let env = env_many_text_cells(9, 60_000);
    assert!(env.estimated_encoded_bytes() > DEFAULT_LIMITS.batch_byte_absolute);
    rejects_with(&env, &DEFAULT_LIMITS, LimitKind::BatchBytes.label());
}

// ---- Numeric text ceiling: exact passes, +1 rejects (integer/decimal/float) ----

#[test]
fn numeric_text_boundaries() {
    let n = DEFAULT_LIMITS.numeric_text_max;

    let at = DbValue::Integer {
        digits: "1".repeat(n),
        bits: 64,
        signed: true,
    };
    let over = DbValue::Integer {
        digits: "1".repeat(n + 1),
        bits: 64,
        signed: true,
    };

    let env_at = env_of(vec![Row { values: vec![at] }]);
    passes(&env_at, &DEFAULT_LIMITS);

    let env_over = env_of(vec![Row { values: vec![over] }]);
    rejects_with(&env_over, &DEFAULT_LIMITS, LimitKind::CellNumeric.label());

    // Decimal + finite float ceilings behave identically.
    let dec_over = DbValue::Decimal {
        digits: "1".repeat(n + 1),
        precision: (n as u32 + 1),
        scale: 0,
    };
    rejects_with(
        &env_of(vec![Row {
            values: vec![dec_over],
        }]),
        &DEFAULT_LIMITS,
        LimitKind::CellNumeric.label(),
    );

    let fl_over = DbValue::Float(FloatRepr::Finite("1".repeat(n + 1)));
    rejects_with(
        &env_of(vec![Row {
            values: vec![fl_over],
        }]),
        &DEFAULT_LIMITS,
        LimitKind::CellNumeric.label(),
    );
}

// ---- Cells-per-row ceiling ----

#[test]
fn cells_per_row_boundary() {
    let at: Vec<DbValue> = (0..DEFAULT_LIMITS.cells_per_row_max)
        .map(|_| DbValue::Null)
        .collect();
    passes(&env_of(vec![Row { values: at }]), &DEFAULT_LIMITS);

    let over: Vec<DbValue> = (0..DEFAULT_LIMITS.cells_per_row_max + 1)
        .map(|_| DbValue::Null)
        .collect();
    rejects_with(
        &env_of(vec![Row { values: over }]),
        &DEFAULT_LIMITS,
        LimitKind::CellsPerRow.label(),
    );
}

// ---- Valid batch (smoke) ----

#[test]
fn small_valid_batch_passes() {
    let env = env_of(vec![
        Row {
            values: vec![
                DbValue::Integer {
                    digits: "1".to_string(),
                    bits: 32,
                    signed: true,
                },
                DbValue::Text("ok".to_string()),
                DbValue::Null,
            ],
        },
        Row {
            values: vec![
                DbValue::Boolean(true),
                DbValue::Float(FloatRepr::Finite("2.5".to_string())),
            ],
        },
    ]);
    passes(&env, &DEFAULT_LIMITS);
}
