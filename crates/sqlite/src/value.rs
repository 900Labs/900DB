//! Lossless SQLite value <-> [`DbValue`] mapping.
//!
//! Implements adapter-contract §"Typed value invariants" for SQLite:
//!
//! | SQLite | [`DbValue`] variant |
//! |---|---|
//! | `NULL` | [`Null`](DbValue::Null) (distinct) |
//! | `INTEGER` | [`Integer`](DbValue::Integer) — decimal string, i64 range, signed, 64-bit |
//! | `REAL` | [`Float`](DbValue::Float) — NaN/±Inf explicit tags, finite as shortest round-trip decimal text |
//! | `TEXT` | [`Text`](DbValue::Text) — bounded by `cell_string_max`; invalid UTF-8 falls to [`Opaque`](DbValue::Opaque) |
//! | `BLOB` | [`Binary`](DbValue::Binary) — byte length + bounded inline base64 (≤ `cell_binary_max`) |
//! | unknown/edge | [`Opaque`](DbValue::Opaque) — display + type identity; no panic, no drop |
//!
//! Losslessness proof: a large integer such as 2^53+1 (9007199254740993) is
//! stored as SQLite `INTEGER` and read back as `DbValue::Integer` with the exact
//! decimal string, NEVER coerced through `f64` (which would round it to
//! 9007199254740992). See `tests/sqlite_adapter.rs::type_fidelity_lossless`.

use db900db_connectors::{
    BinaryContent, BinaryValue, ContractError, DbValue, EngineId, FloatRepr, LimitKind, Limits,
    TypeIdentity,
};
use rusqlite::types::{Value, ValueRef};

use crate::error;

/// Map a borrowed SQLite value ([`ValueRef`]) into an owned, typed [`DbValue`],
/// enforcing per-cell limits. Text/Blob lengths are checked BEFORE conversion
/// (length-first DoS guard).
pub fn value_ref_to_dbvalue(v: ValueRef<'_>, limits: &Limits) -> Result<DbValue, ContractError> {
    match v {
        ValueRef::Null => Ok(DbValue::Null),
        ValueRef::Integer(i) => Ok(DbValue::Integer {
            digits: i.to_string(),
            bits: 64,
            signed: true,
        }),
        ValueRef::Real(f) => Ok(DbValue::Float(float_to_repr(f))),
        ValueRef::Text(bytes) => {
            if bytes.len() > limits.cell_string_max {
                return Err(error::resource_limit(
                    "TEXT exceeds the byte limit. Select a smaller value.",
                    LimitKind::CellString.label(),
                ));
            }
            match std::str::from_utf8(bytes) {
                Ok(s) => Ok(DbValue::Text(s.to_string())),
                Err(_) => Ok(DbValue::Opaque {
                    display: format!("<{} bytes; invalid utf-8 text>", bytes.len()),
                    type_identity: TypeIdentity {
                        engine: EngineId::Sqlite,
                        native_type: "text".to_string(),
                    },
                }),
            }
        }
        ValueRef::Blob(bytes) => {
            if bytes.len() > limits.cell_binary_max {
                return Err(error::resource_limit(
                    "BLOB exceeds the byte limit. Select a smaller value.",
                    LimitKind::CellBinary.label(),
                ));
            }
            Ok(DbValue::Binary(BinaryValue {
                byte_length: bytes.len() as u64,
                content: BinaryContent::InlineBase64(base64_encode(bytes)),
            }))
        }
    }
}

/// Map a typed [`DbValue`] bind parameter into a rusqlite [`Value`]. Supports
/// the variants SQLite can bind natively (NULL/Boolean/Integer/finite Float/
/// Text/inline-Binary); other variants are rejected (not silently coerced).
pub fn dbvalue_to_param(v: &DbValue) -> Result<Value, ContractError> {
    match v {
        DbValue::Null => Ok(Value::Null),
        DbValue::Boolean(b) => Ok(Value::Integer(if *b { 1 } else { 0 })),
        DbValue::Integer { digits, .. } => {
            let i: i64 = digits.parse().map_err(|_| {
                error::query_error("integer parameter out of i64 range", "sqlite.param.int")
            })?;
            Ok(Value::Integer(i))
        }
        DbValue::Float(FloatRepr::Finite(s)) => {
            let f: f64 = s.parse().map_err(|_| {
                error::query_error("float parameter not parseable as f64", "sqlite.param.float")
            })?;
            Ok(Value::Real(f))
        }
        DbValue::Text(s) => Ok(Value::Text(s.clone())),
        DbValue::Binary(BinaryValue {
            content: BinaryContent::InlineBase64(b64),
            ..
        }) => {
            let bytes = base64_decode(b64).ok_or_else(|| {
                error::query_error("binary parameter not valid base64", "sqlite.param.binary")
            })?;
            Ok(Value::Blob(bytes))
        }
        _ => Err(error::query_error(
            "unsupported SQLite bind value variant",
            "sqlite.param.unsupported",
        )),
    }
}

/// Map an `f64` (SQLite REAL) into a [`FloatRepr`], giving NaN/±Inf explicit
/// tags and finite values their shortest round-trip decimal text (Rust's
/// `Display` for `f64` uses a shortest-round-trip algorithm, so `format!("{f}")`
/// parses back to the identical `f64`).
pub fn float_to_repr(f: f64) -> FloatRepr {
    if f.is_nan() {
        FloatRepr::Nan
    } else if f.is_infinite() {
        if f.is_sign_positive() {
            FloatRepr::PositiveInfinity
        } else {
            FloatRepr::NegativeInfinity
        }
    } else {
        FloatRepr::Finite(format!("{f}"))
    }
}

// ---------------------------------------------------------------------------
// base64 codec (dependency-free; keeps rusqlite the only new external dep).
// Standard alphabet with `=` padding (RFC 4648), matching the contract's
// "bounded inline base64" expectation for `BinaryContent::InlineBase64`.
// ---------------------------------------------------------------------------

const B64_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 encode with padding.
pub fn base64_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut chunks = input.chunks_exact(3);
    for c in chunks.by_ref() {
        let n = ((c[0] as u32) << 16) | ((c[1] as u32) << 8) | (c[2] as u32);
        out.push(B64_ALPHABET[((n >> 18) & 0x3f) as usize] as char);
        out.push(B64_ALPHABET[((n >> 12) & 0x3f) as usize] as char);
        out.push(B64_ALPHABET[((n >> 6) & 0x3f) as usize] as char);
        out.push(B64_ALPHABET[(n & 0x3f) as usize] as char);
    }
    let rem = chunks.remainder();
    match rem.len() {
        0 => {}
        1 => {
            let n = (rem[0] as u32) << 16;
            out.push(B64_ALPHABET[((n >> 18) & 0x3f) as usize] as char);
            out.push(B64_ALPHABET[((n >> 12) & 0x3f) as usize] as char);
            out.push_str("==");
        }
        2 => {
            let n = ((rem[0] as u32) << 16) | ((rem[1] as u32) << 8);
            out.push(B64_ALPHABET[((n >> 18) & 0x3f) as usize] as char);
            out.push(B64_ALPHABET[((n >> 12) & 0x3f) as usize] as char);
            out.push(B64_ALPHABET[((n >> 6) & 0x3f) as usize] as char);
            out.push('=');
        }
        _ => unreachable!("chunks_exact remainder is at most 2"),
    }
    out
}

/// Standard base64 decode with padding. Returns `None` on malformed input.
pub fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let s: Vec<u8> = input
        .bytes()
        .filter(|&b| !matches!(b, b'\n' | b'\r' | b' ' | b'\t'))
        .collect();
    if s.is_empty() {
        return Some(Vec::new());
    }
    if !s.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let mut i = 0;
    while i < s.len() {
        let c0 = b64_val(s[i])?;
        let c1 = b64_val(s[i + 1])?;
        let pad1 = s[i + 2] == b'=';
        let pad2 = s[i + 3] == b'=';
        let c2 = if pad1 { 0 } else { b64_val(s[i + 2])? };
        let c3 = if pad2 { 0 } else { b64_val(s[i + 3])? };
        let n = (c0 << 18) | (c1 << 12) | (c2 << 6) | c3;
        out.push((n >> 16) as u8);
        if !pad1 {
            out.push((n >> 8) as u8);
        }
        if !pad2 {
            out.push(n as u8);
        }
        i += 4;
    }
    Some(out)
}

fn b64_val(b: u8) -> Option<u32> {
    match b {
        b'A'..=b'Z' => Some((b - b'A') as u32),
        b'a'..=b'z' => Some((b - b'a') as u32 + 26),
        b'0'..=b'9' => Some((b - b'0') as u32 + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_finite_round_trips() {
        let f = 1.5f64;
        let FloatRepr::Finite(s) = float_to_repr(f) else {
            panic!("expected finite");
        };
        assert_eq!(s.parse::<f64>().unwrap(), f);
    }

    #[test]
    fn float_special_tags() {
        assert!(matches!(float_to_repr(f64::NAN), FloatRepr::Nan));
        assert!(matches!(
            float_to_repr(f64::INFINITY),
            FloatRepr::PositiveInfinity
        ));
        assert!(matches!(
            float_to_repr(f64::NEG_INFINITY),
            FloatRepr::NegativeInfinity
        ));
    }

    #[test]
    fn base64_round_trip() {
        for case in [
            &b""[..],
            b"f",
            b"fo",
            b"foo",
            b"foob",
            b"fooba",
            b"foobar",
            b"\x00\x01\x02\xff",
        ] {
            let enc = base64_encode(case);
            let dec = base64_decode(&enc).unwrap();
            assert_eq!(dec, case, "round-trip failed for {case:?} -> {enc}");
        }
    }

    #[test]
    fn base64_known_vectors() {
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_decode("Zm9vYmFy").unwrap(), b"foobar");
    }
}
