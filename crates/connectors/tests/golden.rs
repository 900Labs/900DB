//! Golden serialization fixtures: round-trip + deliberate drift detection.
//!
//! For each `DbValue` variant, each error category, and a representative
//! enveloped batch, a canonical JSON fixture is committed under
//! `tests/golden/*.json`. The non-ignored tests prove:
//!
//! 1. **Round-trip**: `serialize -> canonical bytes -> deserialize -> assert_eq`.
//! 2. **Drift detection**: the freshly-serialized canonical bytes EQUAL the
//!    committed fixture bytes. A deliberate change to the wire shape (field
//!    rename, tag change, new field) flips the bytes and FAILS the test,
//!    forcing a conscious fixture bump + a `WIRE_VERSION` review.
//!
//! The `generate` test below is `#[ignore]` and is the ONE conscious way to
//! (re)write the fixture files after an intended contract change. Run it with:
//! `cargo test -p db900db-connectors --test golden generate -- --ignored`.

#![cfg(test)]

use std::fs;
use std::path::PathBuf;

use db900db_connectors::{
    BinaryContent, BinaryValue, BsonValue, ContractError, DateValue, DbValue, EngineId, Envelope,
    Enveloped, ErrorCategory, FloatRepr, JsonValue, NaiveTimestamp, OffsetTimestamp,
    RetryClassification, Row, StreamRef, TimeValue, TypeIdentity, WIRE_VERSION,
};
use serde::Serialize;

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
}

fn write_json<T: Serialize>(name: &str, value: &T) {
    let path = golden_dir().join(format!("{name}.json"));
    let bytes = serde_json::to_vec(value).expect("serialize");
    fs::write(&path, bytes).expect("write golden fixture");
}

/// All canonical sample values, one per `DbValue` variant.
fn sample_values() -> Vec<(&'static str, DbValue)> {
    let date = DateValue {
        year: 2026,
        month: 8,
        day: 11,
    };
    let time = TimeValue {
        hour: 23,
        minute: 45,
        second: 1,
        nano: 5_000,
    };
    let mut json_obj = std::collections::BTreeMap::new();
    json_obj.insert(
        "id".to_string(),
        JsonValue::Int("9007199254740993".to_string()),
    );
    json_obj.insert("active".to_string(), JsonValue::Bool(true));
    json_obj.insert(
        "name".to_string(),
        JsonValue::String("synthetic".to_string()),
    );
    let mut nested = std::collections::BTreeMap::new();
    nested.insert("deep".to_string(), JsonValue::Int("-1".to_string()));
    json_obj.insert("nested".to_string(), JsonValue::Object(nested));
    vec![
        ("null", DbValue::Null),
        ("boolean", DbValue::Boolean(true)),
        (
            "integer_signed",
            DbValue::Integer {
                digits: "9223372036854775807".to_string(),
                bits: 64,
                signed: true,
            },
        ),
        (
            "integer_unsigned",
            DbValue::Integer {
                digits: "18446744073709551615".to_string(),
                bits: 64,
                signed: false,
            },
        ),
        (
            "decimal",
            DbValue::Decimal {
                digits: "123456789.000123".to_string(),
                precision: 15,
                scale: 6,
            },
        ),
        (
            "float_finite",
            DbValue::Float(FloatRepr::Finite("3.14159".to_string())),
        ),
        ("float_nan", DbValue::Float(FloatRepr::Nan)),
        ("float_pos_inf", DbValue::Float(FloatRepr::PositiveInfinity)),
        ("float_neg_inf", DbValue::Float(FloatRepr::NegativeInfinity)),
        ("text", DbValue::Text("hello-900db".to_string())),
        (
            "binary_inline",
            DbValue::Binary(BinaryValue {
                byte_length: 3,
                content: BinaryContent::InlineBase64("AAEC".to_string()),
            }),
        ),
        (
            "binary_streamed",
            DbValue::Binary(BinaryValue {
                byte_length: 1_000_000,
                content: BinaryContent::Streamed(StreamRef {
                    handle: "stream-1".to_string(),
                    mime: Some("application/octet-stream".to_string()),
                }),
            }),
        ),
        ("date", DbValue::Date(date)),
        ("time", DbValue::Time(time)),
        (
            "timestamp_naive",
            DbValue::Timestamp(NaiveTimestamp { date, time }),
        ),
        (
            "timestamp_tz",
            DbValue::TimestampTz(OffsetTimestamp {
                date,
                time,
                offset_minutes: 120,
            }),
        ),
        ("json", DbValue::Json(JsonValue::Object(json_obj))),
        (
            "bson",
            DbValue::Bson(BsonValue {
                canonical_extended_json: r#"{"$oid":"507f1f77bcf86cd799439011"}"#.to_string(),
                native_type: Some("objectid".to_string()),
            }),
        ),
        (
            "opaque",
            DbValue::Opaque {
                display: "<unknown>".to_string(),
                type_identity: TypeIdentity {
                    engine: EngineId::Postgres,
                    native_type: "void".to_string(),
                },
            },
        ),
    ]
}

fn sample_errors() -> Vec<(&'static str, ContractError)> {
    let raw = "native diagnostic text synthetic";
    vec![
        (
            "err_connection",
            ContractError::new(
                ErrorCategory::Connection,
                RetryClassification::UserMayRetry,
                raw,
                Some("08001"),
                Some("ECONN"),
                "connection_refused",
            ),
        ),
        (
            "err_auth",
            ContractError::new(
                ErrorCategory::AuthPermission,
                RetryClassification::Never,
                raw,
                Some("28P01"),
                Some("AUTH"),
                "auth_failed",
            ),
        ),
        (
            "err_query",
            ContractError::new(
                ErrorCategory::QuerySyntax,
                RetryClassification::Never,
                raw,
                Some("42601"),
                None,
                "syntax_error",
            ),
        ),
        (
            "err_timeout",
            ContractError::new(
                ErrorCategory::Timeout,
                RetryClassification::SafeReadOnlyRetryOnly,
                raw,
                None,
                None,
                "timeout",
            ),
        ),
        (
            "err_cancelled",
            ContractError::new(
                ErrorCategory::Cancelled,
                RetryClassification::Never,
                raw,
                Some("57014"),
                None,
                "cancelled",
            ),
        ),
        (
            "err_resource_limit",
            ContractError::new(
                ErrorCategory::ResourceLimit,
                RetryClassification::Never,
                raw,
                None,
                None,
                "limit.batch_bytes",
            ),
        ),
        (
            "err_protocol_version",
            ContractError::new(
                ErrorCategory::ProtocolVersion,
                RetryClassification::Never,
                raw,
                None,
                None,
                "protocol.version",
            ),
        ),
        (
            "err_unknown",
            ContractError::new(
                ErrorCategory::Unknown,
                RetryClassification::SafeReadOnlyRetryOnly,
                raw,
                None,
                Some("EXXX"),
                "unknown",
            ),
        ),
    ]
}

#[test]
#[ignore = "run deliberately to regenerate golden fixtures after an intended wire change"]
fn generate() {
    for (name, value) in sample_values() {
        write_json(name, &value);
    }
    for (name, error) in sample_errors() {
        write_json(name, &error);
    }
    let batch = Enveloped::new(Envelope {
        rows: vec![
            Row {
                values: vec![
                    DbValue::Integer {
                        digits: "1".to_string(),
                        bits: 32,
                        signed: true,
                    },
                    DbValue::Text("row-one".to_string()),
                ],
            },
            Row {
                values: vec![DbValue::Null, DbValue::Boolean(false)],
            },
        ],
    });
    write_json("enveloped_batch", &batch);

    // Pin the wire version alongside the fixtures so a bump is visible here too.
    fs::write(
        golden_dir().join("wire_version.txt"),
        WIRE_VERSION.to_string(),
    )
    .expect("write wire_version fixture");
}

/// Read a golden fixture file as bytes.
fn read_golden(name: &str) -> Vec<u8> {
    let path = golden_dir().join(format!("{name}.json"));
    fs::read(&path).unwrap_or_else(|e| panic!("read golden {name}: {e}; run `generate` first"))
}

/// Canonical freshly-serialized bytes for a value.
fn canonical_bytes<T: Serialize>(value: &T) -> Vec<u8> {
    serde_json::to_vec(value).expect("serialize")
}

/// Round-trip + drift check for one sample.
fn check<T>(name: &str, value: &T)
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let golden = read_golden(name);
    let fresh = canonical_bytes(value);

    // Drift detection: canonical bytes must equal the committed fixture.
    assert_eq!(
        fresh, golden,
        "canonical bytes drift for {name}: fixture is stale or the wire shape changed; \
         regenerate with `cargo test --test golden generate -- --ignored` and review WIRE_VERSION"
    );

    // Round-trip: golden bytes -> value, equal to original.
    let back: T = serde_json::from_slice(&golden).expect("deserialize golden");
    assert_eq!(back, *value, "round-trip mismatch for {name}");
}

#[test]
fn golden_dbvalue_round_trip_and_drift() {
    for (name, value) in sample_values() {
        check(name, &value);
    }
}

#[test]
fn golden_error_round_trip_and_drift() {
    for (name, error) in sample_errors() {
        check(name, &error);
    }
}

#[test]
fn golden_enveloped_batch_round_trip_and_drift() {
    let batch = Enveloped::new(Envelope {
        rows: vec![
            Row {
                values: vec![
                    DbValue::Integer {
                        digits: "1".to_string(),
                        bits: 32,
                        signed: true,
                    },
                    DbValue::Text("row-one".to_string()),
                ],
            },
            Row {
                values: vec![DbValue::Null, DbValue::Boolean(false)],
            },
        ],
    });
    check("enveloped_batch", &batch);

    // Wire version pinned in a separate fixture (text, not JSON).
    let pinned = fs::read_to_string(golden_dir().join("wire_version.txt")).unwrap();
    assert_eq!(pinned.trim().parse::<u32>(), Ok(WIRE_VERSION));
}

#[test]
fn deliberate_drift_is_detectable() {
    // If the canonical bytes for `text` were tampered to differ from a fresh
    // serialization, `check` would fail. Here we prove the detector fires by
    // constructing a DIFFERENT value and confirming its bytes diverge from the
    // committed fixture (i.e. the comparison is discriminating, not a no-op).
    let other = DbValue::Text("a-different-synthetic-value".to_string());
    let golden = read_golden("text");
    let other_bytes = canonical_bytes(&other);
    assert_ne!(
        other_bytes, golden,
        "drift detector is a no-op: two distinct values produced identical bytes"
    );
}
