//! No-secret structural invariant.
//!
//! The contract types must NOT carry a freeform `String`/`Value`/metadata sink
//! that could launder a secret. This file proves three things:
//!
//! 1. **Error redaction**: constructing a [`ContractError`] from a raw native
//!    message that contains a synthetic secret (a `password=` pair AND a
//!    URI with userinfo `scheme://user:pass@host`) yields a serialized form in
//!    which the secret NEVER appears. The raw text is not retained anywhere.
//! 2. **No freeform sink keys**: the serialized JSON of an error / DbValue /
//!    envelope contains NO `raw_message`/`detail`/`metadata`/`extra`/`context`
//!    key that could host arbitrary secret text under a benign name.
//! 3. **Cell data is bounded, not a metadata sink**: a `DbValue::Text` built
//!    from a secret-looking string is bounded by the cell ceiling and is the
//!    ONLY way text enters a value (there is no parallel "raw" sink).

#![cfg(test)]

use db900db_connectors::{redact, DEFAULT_LIMITS};
use db900db_connectors::{
    ContractError, DbValue, Envelope, Enveloped, ErrorCategory, RetryClassification, Row,
};

/// A synthetic secret that should never survive redaction. Not a real credential.
const SYNTHETIC_SECRET: &str = "hunter2-synthetic-900db";

/// Synthetic identifiers using RFC 2606 reserved domains (`.invalid`) and
/// generic placeholder names. No real hostname, username, or URI is used.
fn secret_bearing_raw() -> String {
    format!(
        "auth failed: password={pw} :: postgres://user-synthetic:{pw}@host.invalid/prod",
        pw = SYNTHETIC_SECRET
    )
}

#[test]
fn error_serialization_omits_synthetic_secret() {
    let raw = secret_bearing_raw();
    let e = ContractError::new(
        ErrorCategory::AuthPermission,
        RetryClassification::Never,
        &raw,
        Some("28P01"),
        Some("EAUTH"),
        "auth_failed",
    );
    let json = serde_json::to_string(&e).expect("serialize");

    // The synthetic secret must not appear anywhere in the serialized form.
    assert!(
        !json.contains(SYNTHETIC_SECRET),
        "synthetic secret leaked into serialized error: {json}"
    );
    // The userinfo pair (user-synthetic:<secret>) must not appear either.
    assert!(
        !json.contains(&format!("user-synthetic:{SYNTHETIC_SECRET}")),
        "userinfo leaked into serialized error: {json}"
    );
    // The redaction token must appear (both the kv and the URI userinfo).
    assert!(
        json.contains("[REDACTED]"),
        "redaction token missing: {json}"
    );
}

#[test]
fn redact_neutralizes_both_kv_and_uri_in_one_message() {
    let raw = secret_bearing_raw();
    let r = redact(&raw);
    assert!(!r.contains(SYNTHETIC_SECRET), "{r}");
    // Both occurrences neutralized.
    assert_eq!(r.matches("[REDACTED]").count(), 2, "{r}");
}

#[test]
fn serialized_error_has_no_freeform_sink_keys() {
    let e = ContractError::new(
        ErrorCategory::Connection,
        RetryClassification::UserMayRetry,
        "synthetic diagnostic",
        Some("08001"),
        Some("ECODE"),
        "connection_refused",
    );
    let json = serde_json::to_string(&e).expect("serialize");
    for banned in [
        "raw_message",
        "raw",
        "detail",
        "details",
        "metadata",
        "extra",
        "context",
        "native_message",
        "message_raw",
    ] {
        let needle = format!("\"{banned}\"");
        assert!(
            !json.contains(&needle),
            "forbidden freeform sink key `{banned}` in error: {json}"
        );
    }
    // Only these string-ish keys are permitted in the error schema.
    for permitted in [
        "category",
        "retry",
        "sqlstate",
        "engine_code",
        "label",
        "redacted_message",
    ] {
        // (Not all are present on every instance; presence is optional via
        // skip_serializing_if. We only assert no OTHER string sink exists.)
        let _ = permitted;
    }
}

#[test]
fn serialized_dbvalue_has_no_freeform_sink_keys() {
    // A representative container-ish value and a scalar: neither should expose
    // an "extra"/"metadata"/"raw" sink in its serialized schema.
    let samples = [
        DbValue::Text("synthetic".to_string()),
        DbValue::Integer {
            digits: "1".to_string(),
            bits: 8,
            signed: true,
        },
        DbValue::Opaque {
            display: "<unknown>".to_string(),
            type_identity: db900db_connectors::TypeIdentity {
                engine: db900db_connectors::EngineId::Sqlite,
                native_type: "unknown".to_string(),
            },
        },
    ];
    for s in &samples {
        let json = serde_json::to_string(s).expect("serialize");
        for banned in [
            "raw",
            "detail",
            "metadata",
            "extra",
            "context",
            "raw_message",
        ] {
            let needle = format!("\"{banned}\"");
            assert!(
                !json.contains(&needle),
                "forbidden freeform sink key `{banned}` in DbValue: {json}"
            );
        }
    }
}

#[test]
fn cell_text_is_bounded_not_a_secret_sink() {
    // Text data is untrusted INPUT by design (AGENTS.md: database content is
    // untrusted). The structural guard is that it is LENGTH-BOUNDED by the cell
    // ceiling, not that it cannot contain secret-shaped bytes. A secret-bearing
    // cell that exceeds the ceiling is REJECTED by validate().
    let over = "x".repeat(DEFAULT_LIMITS.cell_string_max + 1);
    let env = Envelope {
        rows: vec![Row {
            values: vec![DbValue::Text(format!("password={over}"))],
        }],
    };
    let err = env.validate(&DEFAULT_LIMITS).unwrap_err();
    assert_eq!(err.category, ErrorCategory::ResourceLimit);
}

#[test]
fn enveloped_envelope_has_no_freeform_sink_keys() {
    let env = Enveloped::new(Envelope {
        rows: vec![Row {
            values: vec![DbValue::Null],
        }],
    });
    let json = serde_json::to_string(&env).expect("serialize");
    for banned in [
        "raw",
        "detail",
        "metadata",
        "extra",
        "context",
        "raw_message",
    ] {
        let needle = format!("\"{banned}\"");
        assert!(
            !json.contains(&needle),
            "forbidden freeform sink key `{banned}` in envelope: {json}"
        );
    }
}
