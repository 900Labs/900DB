//! Tagged database value model (`DbValue`) and its structural sub-types.
//!
//! Integers, decimals, and finite floats travel as decimal text. Non-finite
//! floats use explicit tags. Binary carries a byte length and has a bounded
//! inline form. Temporal values preserve calendar fields and any engine-reported
//! offset without applying the local timezone. The fixture and invariant tests
//! exercise these representations.
//!
//! Every variant is `serde`-serializable with a stable adjacent-tagged
//! discriminant (`{"kind": "...", "value": {...}}`), so a future wire change is
//! detectable and the golden round-trip fixtures remain meaningful.

use serde::{Deserialize, Serialize};

use crate::error::ContractError;
use crate::limits::Limits;

/// Stable wire version for the value, error, and envelope schemas. Version `0`
/// was a placeholder. Update the fixtures and review compatibility before
/// changing this version. See [`crate::wire`].
pub const WIRE_VERSION: u32 = 1;

/// Legacy alias retained so existing re-exports (e.g. `db900db-core`) keep a
/// single source of truth. Equal to [`WIRE_VERSION`].
pub const ADAPTER_BOUNDARY_VERSION: u32 = WIRE_VERSION;

/// Database engine identity carried by opaque type metadata.
///
/// Stable snake_case serde tags. Adding an engine is a wire-affecting change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineId {
    Postgres,
    Mysql,
    Sqlite,
    Mongodb,
}

/// Identity of an unknown/native type, carried by [`DbValue::Opaque`] so the
/// value is never silently dropped or coerced.
///
/// `native_type` is a short engine-supplied type name (e.g. `"xml"`, `"uuid"`,
/// `"interval"`). It is bounded at validation time and treated as untrusted
/// text; it is not a freeform secret sink (see the no-secret invariant test).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TypeIdentity {
    pub engine: EngineId,
    pub native_type: String,
}

/// Representation of a binary cell.
///
/// Invariant ("Binary carries bytes length and bounded base64/stream reference"):
/// the on-the-wire byte length is ALWAYS present. Inline content is bounded
/// base64 (validated against [`Limits::cell_binary_max`]); values larger than
/// the inline ceiling MUST use [`BinaryContent::Streamed`] with a stream
/// reference descriptor and never carry raw unbounded bytes inline.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BinaryValue {
    /// Number of raw bytes the engine reported for this cell. Always present,
    /// even when the content is streamed and not inline.
    pub byte_length: u64,
    /// Bounded inline base64 OR a stream-reference descriptor. Never unbounded.
    pub content: BinaryContent,
}

/// Bounded binary content.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum BinaryContent {
    /// Inline base64 text, bounded by [`Limits::cell_binary_max`] raw bytes
    /// (the base64 text length is the standard 4/3 expansion of that).
    InlineBase64(String),
    /// Stream reference: the bytes are NOT carried inline. The descriptor
    /// identifies an out-of-band inspector/export path owned by a later packet.
    /// `display_length`/`mime` are short bounded strings (untrusted text).
    Streamed(StreamRef),
}

/// Descriptor for binary content delivered out of band (not inline).
///
/// No raw bytes and no credential/URI field is carried here; it is an opaque,
/// bounded handle for a later streaming path.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StreamRef {
    /// Short opaque handle identifier (bounded, untrusted).
    pub handle: String,
    /// Optional short mime/type label (bounded, untrusted).
    pub mime: Option<String>,
}

/// Finite/non-finite float representation.
///
/// Invariant ("Float supports NaN/±Infinity text tags"): `NaN`, `+Inf`, and
/// `-Inf` are explicit variants, never coerced to JSON `null`. Finite values
/// are carried as canonical decimal text to remain lossless across the boundary
/// (an `f64` field would be lossy for many decimal floats).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum FloatRepr {
    /// Canonical decimal text of a finite float (e.g. `"3.14159"`, `"-0.0"`).
    Finite(String),
    /// Not-a-Number.
    Nan,
    /// Positive infinity.
    PositiveInfinity,
    /// Negative infinity.
    NegativeInfinity,
}

/// Lossless JSON value model.
///
/// Invariant ("JSON preserves raw value/native type"): numbers are NOT coerced
/// through `f64`. Integers stay as decimal strings and floats stay as decimal
/// strings, so a JSON `9007199254740993` round-trips exactly. This deliberately
/// avoids pulling in `serde_json::Value` (which collapses all numbers to `f64`)
/// and keeps the crate's only non-dev dependency as `serde`.
///
/// Object keys are stored in a [`std::collections::BTreeMap`] so canonical
/// serialization is sorted and deterministic (required by the golden fixtures).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum JsonValue {
    Null,
    Bool(bool),
    /// Integer as canonical decimal string (signed).
    Int(String),
    /// Float as canonical decimal string.
    Float(String),
    /// Bounded UTF-8 string.
    String(String),
    Array(Vec<JsonValue>),
    Object(std::collections::BTreeMap<String, JsonValue>),
}

impl JsonValue {
    /// Nesting depth of this JSON tree (a scalar is depth 0; a container is
    /// one more than its deepest child). Used by the depth ceiling guard.
    pub fn nesting_depth(&self) -> usize {
        match self {
            JsonValue::Null
            | JsonValue::Bool(_)
            | JsonValue::Int(_)
            | JsonValue::Float(_)
            | JsonValue::String(_) => 0,
            JsonValue::Array(items) => items.iter().map(Self::nesting_depth).max().unwrap_or(0) + 1,
            JsonValue::Object(map) => map.values().map(Self::nesting_depth).max().unwrap_or(0) + 1,
        }
    }
}

/// BSON canonical Extended JSON slot.
///
/// A producer supplies canonical Extended JSON text such as `{"$oid":"..."}`
/// or `{"$date":{"$numberLong":"..."}}`. Validation bounds the text length.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BsonValue {
    /// Canonical Extended JSON text (bounded).
    pub canonical_extended_json: String,
    /// Optional short native BSON type hint (e.g. `"objectid"`, `"date"`).
    pub native_type: Option<String>,
}

/// Calendar date (no time, no timezone).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DateValue {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

/// Time of day with fractional seconds (no date, no timezone).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TimeValue {
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub nano: u32,
}

/// Naive timestamp: calendar date + time with NO timezone. Carried as inert
/// fields so it cannot "acquire a local timezone accidentally".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NaiveTimestamp {
    pub date: DateValue,
    pub time: TimeValue,
}

/// Timestamp with an explicitly captured UTC offset (minutes east of UTC).
///
/// Invariant ("do not acquire a local timezone accidentally"): the offset is
/// the one reported by the engine, captured verbatim. The contract layer NEVER
/// converts to the process local timezone and NEVER computes from an ambiguous
/// epoch. Rendering in a local zone is a presentation concern, not a data one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OffsetTimestamp {
    pub date: DateValue,
    pub time: TimeValue,
    /// Minutes east of UTC as reported by the engine. Range: [-12*60, +14*60].
    pub offset_minutes: i32,
}

/// The tagged database value union.
///
/// Adjacent-tagged (`{"kind": "...", "value": {...}}`) for a stable discriminant.
/// Each variant preserves the corresponding value semantics.
///
/// | Value semantics | Variant |
/// |---|---|
/// | Null is distinct | [`Null`][DbValue::Null] |
/// | Signed/unsigned ints = decimal strings + width/sign | [`Integer`][DbValue::Integer] |
/// | Decimal = exact string + precision/scale | [`Decimal`][DbValue::Decimal] |
/// | Float NaN/±Inf explicit tags | [`Float`][DbValue::Float] (`FloatRepr`) |
/// | Binary length + bounded base64/stream | [`Binary`][DbValue::Binary] (`BinaryValue`) |
/// | Date with no tz drift | [`Date`][DbValue::Date] |
/// | Time with no tz drift | [`Time`][DbValue::Time] |
/// | Timestamp without tz | [`Timestamp`][DbValue::Timestamp] (`NaiveTimestamp`) |
/// | Timestamp with captured tz offset | [`TimestampTz`][DbValue::TimestampTz] (`OffsetTimestamp`) |
/// | JSON preserves raw/native type | [`Json`][DbValue::Json] (`JsonValue`) |
/// | BSON canonical Extended JSON | [`Bson`][DbValue::Bson] (`BsonValue`) |
/// | Unknown native type = opaque display + identity | [`Opaque`][DbValue::Opaque] |
/// | Boolean | [`Boolean`][DbValue::Boolean] |
/// | Bounded string | [`Text`][DbValue::Text] |
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum DbValue {
    /// SQL `NULL` (distinct from absent, empty string, zero, or JSON null).
    Null,
    /// Boolean.
    Boolean(bool),
    /// Signed or unsigned integer as canonical decimal text.
    Integer {
        /// Canonical decimal text (no sign for non-negative; leading `-` for negative).
        digits: String,
        /// Bit width (e.g. 8, 16, 32, 64, 128). Metadata only; never used to coerce.
        bits: u16,
        /// Sign metadata: `true` = signed type, `false` = unsigned type.
        signed: bool,
    },
    /// Exact decimal: canonical text + precision/scale.
    Decimal {
        /// Canonical decimal text (no exponent).
        digits: String,
        /// Total number of digits in the precision (engine-reported).
        precision: u32,
        /// Number of digits after the decimal point.
        scale: u32,
    },
    /// Float with explicit NaN/±Inf tags (never JSON null).
    Float(FloatRepr),
    /// Bounded text (UTF-8). Length-bounded at validation.
    Text(String),
    /// Binary: byte length + bounded inline base64 OR stream reference.
    Binary(BinaryValue),
    /// Calendar date (no timezone).
    Date(DateValue),
    /// Time of day (no timezone).
    Time(TimeValue),
    /// Naive timestamp (no timezone).
    Timestamp(NaiveTimestamp),
    /// Timestamp with an explicitly captured UTC offset (never local-converted).
    TimestampTz(OffsetTimestamp),
    /// JSON preserving raw/native numeric type (no f64 coercion).
    Json(JsonValue),
    /// BSON as canonical Extended JSON text supplied by the producer.
    Bson(BsonValue),
    /// Unknown native type: bounded display + type identity. No panic, no drop.
    Opaque {
        /// Short display form (bounded, untrusted text).
        display: String,
        /// Engine + native type name.
        type_identity: TypeIdentity,
    },
}

impl DbValue {
    /// Conservative upper-bound estimate of this value's serialized byte cost,
    /// used by the DoS guard ([`crate::envelope::Envelope::validate`]) to reject
    /// oversized batches BEFORE a consumer allocates a serialized buffer.
    ///
    /// Over-estimates on purpose: a DoS guard that rejects slightly too much is
    /// safe; one that under-counts is not. O(1) per scalar, O(n) over containers.
    pub fn estimated_encoded_bytes(&self) -> usize {
        let base = 16; // discriminant + framing overhead per cell
        match self {
            DbValue::Null => base,
            DbValue::Boolean(_) => base + 8,
            DbValue::Integer { digits, .. } => base + digits.len(),
            DbValue::Decimal { digits, .. } => base + digits.len() + 16,
            DbValue::Float(FloatRepr::Finite(s)) => base + s.len(),
            DbValue::Float(_) => base + 8,
            DbValue::Text(s) => base + s.len(),
            DbValue::Binary(b) => {
                let inline = match &b.content {
                    BinaryContent::InlineBase64(s) => s.len(),
                    BinaryContent::Streamed(StreamRef { handle, mime }) => {
                        handle.len() + mime.as_ref().map(|m| m.len()).unwrap_or(0)
                    }
                };
                base + inline + 24
            }
            DbValue::Date(_)
            | DbValue::Time(_)
            | DbValue::Timestamp(_)
            | DbValue::TimestampTz(_) => base + 64,
            DbValue::Json(v) => base + json_text_len(v),
            DbValue::Bson(b) => base + b.canonical_extended_json.len(),
            DbValue::Opaque {
                display,
                type_identity,
            } => base + display.len() + type_identity.native_type.len() + 32,
        }
    }

    /// Nesting depth contributed by this value (containers only; scalars are 0).
    pub fn nesting_depth(&self) -> usize {
        match self {
            DbValue::Json(v) => v.nesting_depth(),
            _ => 0,
        }
    }

    /// Validate this single cell against the given limits. Used per-cell by the
    /// envelope DoS guard. Returns the first violation encountered.
    pub fn validate_cell(&self, limits: &Limits) -> Result<(), ContractError> {
        use crate::error::{ErrorCategory, RetryClassification};
        use crate::limits::{cell_binary_base64_max, LimitKind};
        let reject = |kind: LimitKind, detail: &'static str| {
            ContractError::new(
                ErrorCategory::ResourceLimit,
                RetryClassification::Never,
                detail,
                None,
                None,
                kind.label(),
            )
        };
        match self {
            DbValue::Text(s) if s.len() > limits.cell_string_max => Err(reject(
                LimitKind::CellString,
                "text cell exceeds string length ceiling",
            )),
            DbValue::Opaque { display, .. } if display.len() > limits.cell_string_max => {
                Err(reject(
                    LimitKind::CellString,
                    "opaque display exceeds string length ceiling",
                ))
            }
            DbValue::Integer { digits, .. } if digits.len() > limits.numeric_text_max => {
                Err(reject(
                    LimitKind::CellNumeric,
                    "integer digits exceed numeric text ceiling",
                ))
            }
            DbValue::Decimal { digits, .. } if digits.len() > limits.numeric_text_max => {
                Err(reject(
                    LimitKind::CellNumeric,
                    "decimal digits exceed numeric text ceiling",
                ))
            }
            DbValue::Float(FloatRepr::Finite(s)) if s.len() > limits.numeric_text_max => {
                Err(reject(
                    LimitKind::CellNumeric,
                    "float text exceeds numeric text ceiling",
                ))
            }
            DbValue::Binary(BinaryValue {
                byte_length,
                content,
            }) => match content {
                BinaryContent::InlineBase64(s) => {
                    if *byte_length as usize > limits.cell_binary_max {
                        return Err(reject(
                            LimitKind::CellBinary,
                            "inline binary exceeds byte ceiling; use a stream reference",
                        ));
                    }
                    if s.len() > cell_binary_base64_max(limits.cell_binary_max) {
                        return Err(reject(
                            LimitKind::CellBinary,
                            "inline base64 text exceeds bounded expansion",
                        ));
                    }
                    Ok(())
                }
                BinaryContent::Streamed(StreamRef { handle, mime }) => {
                    if handle.len() > limits.stream_handle_max {
                        return Err(reject(
                            LimitKind::CellBinary,
                            "stream handle exceeds bounded length",
                        ));
                    }
                    if let Some(m) = mime {
                        if m.len() > limits.stream_handle_max {
                            return Err(reject(
                                LimitKind::CellBinary,
                                "stream mime exceeds bounded length",
                            ));
                        }
                    }
                    Ok(())
                }
            },
            DbValue::Json(v) => {
                let depth = v.nesting_depth();
                if depth > limits.nesting_depth_max {
                    return Err(reject(
                        LimitKind::NestingDepth,
                        "json nesting depth exceeds ceiling",
                    ));
                }
                let len = json_text_len(v);
                if len > limits.cell_document_max {
                    return Err(reject(
                        LimitKind::CellDocument,
                        "json document exceeds length ceiling",
                    ));
                }
                Ok(())
            }
            DbValue::Bson(b) => {
                if b.canonical_extended_json.len() > limits.cell_document_max {
                    return Err(reject(
                        LimitKind::CellDocument,
                        "bson document exceeds length ceiling",
                    ));
                }
                if let Some(t) = &b.native_type {
                    if t.len() > limits.numeric_text_max {
                        return Err(reject(LimitKind::CellDocument, "bson type hint too long"));
                    }
                }
                Ok(())
            }
            DbValue::TimestampTz(OffsetTimestamp { offset_minutes, .. }) => {
                if !(*offset_minutes >= -(14 * 60) && *offset_minutes <= (14 * 60)) {
                    return Err(reject(
                        LimitKind::Temporal,
                        "timestamp offset out of representable range",
                    ));
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

/// Conservative text-length estimate of a [`JsonValue`] for the byte guard.
fn json_text_len(v: &JsonValue) -> usize {
    match v {
        JsonValue::Null => 4,
        JsonValue::Bool(_) => 8,
        JsonValue::Int(s) | JsonValue::Float(s) | JsonValue::String(s) => s.len() + 8,
        JsonValue::Array(items) => 8 + items.iter().map(json_text_len).sum::<usize>(),
        JsonValue::Object(map) => {
            8 + map
                .iter()
                .map(|(k, v)| k.len() + json_text_len(v) + 8)
                .sum::<usize>()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_nesting_depth_basic() {
        assert_eq!(JsonValue::Null.nesting_depth(), 0);
        assert_eq!(JsonValue::Array(vec![JsonValue::Null]).nesting_depth(), 1);
        assert_eq!(
            JsonValue::Array(vec![JsonValue::Array(vec![JsonValue::Bool(true)])]).nesting_depth(),
            2
        );
    }
}
