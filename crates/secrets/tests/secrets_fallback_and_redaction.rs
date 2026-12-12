//! Deterministic fallback/redaction/isolation tests (SPRINT-015 / M0-09).
//!
//! Everything here runs against [`InMemorySecretStore`] (plus constructed
//! error values), independent of OS store availability. A synthetic marker is
//! stored as secret material, every error path is driven, and no reachable
//! string — error `Display`/`Debug`, store `Debug`, reference `Display`/
//! `Debug`, `SecretValue` `Display`/`Debug`, serialized `SecretRef` — may ever
//! contain the marker.

use db900db_secrets::{
    InMemorySecretStore, MockStoreMode, SecretRef, SecretStore, SecretStoreError, SecretValue,
};

fn assert_no_marker(context: &str, text: &str, marker: &str) {
    assert!(
        !text.contains(marker),
        "marker leaked via {context}: {text:?}"
    );
}

fn error_strings(context: &str, error: &SecretStoreError, marker: &str, sink: &mut Vec<String>) {
    assert!(
        error.requires_prompt()
            == matches!(
                error,
                SecretStoreError::Unavailable
                    | SecretStoreError::Locked
                    | SecretStoreError::NotFound
            ),
        "requires_prompt disagrees for {error:?}"
    );
    let display = error.to_string();
    let debug = format!("{error:?}");
    assert_no_marker(context, &display, marker);
    assert_no_marker(context, &debug, marker);
    sink.push(display);
    sink.push(debug);
}

#[test]
fn prompt_fallback_mapping_and_no_plaintext_fallback_path() {
    // Store the marker in Normal mode first.
    let store = InMemorySecretStore::new();
    let reference = SecretRef::new("spike/prompt-mapping");
    let marker = "SYNTHETIC-SECRET-MARKER-prompt-mapping".to_owned();
    store
        .store(&reference, &SecretValue::new(marker.clone()))
        .expect("normal-mode mock store must succeed");

    for mode in [MockStoreMode::Unavailable, MockStoreMode::Locked] {
        store.set_mode(mode);
        for operation in ["store", "resolve", "delete"] {
            let result: Result<(), SecretStoreError> = match operation {
                "store" => store.store(&reference, &SecretValue::new(marker.clone())),
                "resolve" => store.resolve(&reference).map(|_| ()),
                _ => store.delete(&reference),
            };
            match result {
                // The failing paths must NEVER return Ok with a fallback
                // plaintext value: prompt-per-session is the only fallback.
                Err(error @ (SecretStoreError::Unavailable | SecretStoreError::Locked)) => {
                    assert!(error.requires_prompt(), "{error:?} must require a prompt");
                }
                other => panic!("{mode:?} {operation} must fail, got: {other:?}"),
            }
        }
    }

    // Deterministic and repeatable: the same modes fail the same way.
    store.set_mode(MockStoreMode::Unavailable);
    assert_eq!(
        store.resolve(&reference),
        Err(SecretStoreError::Unavailable),
        "mock must be deterministic"
    );

    // NotFound also means prompt; Denied and Failure do not.
    store.set_mode(MockStoreMode::Normal);
    let absent = SecretRef::new("spike/never-stored");
    match store.resolve(&absent) {
        Err(error @ SecretStoreError::NotFound) => assert!(error.requires_prompt()),
        other => panic!("expected NotFound, got: {other:?}"),
    }
    assert!(!SecretStoreError::Denied.requires_prompt());
    assert!(!SecretStoreError::Failure("synthetic-failure-label").requires_prompt());
}

#[test]
fn marker_never_appears_in_any_reachable_string() {
    let marker = "SYNTHETIC-SECRET-MARKER-redaction".to_owned();
    let store = InMemorySecretStore::new();
    let reference = SecretRef::new("spike/redaction");
    let absent = SecretRef::new("spike/redaction-absent");

    store
        .store(&reference, &SecretValue::new(marker.clone()))
        .expect("normal-mode mock store must succeed");

    let mut all_strings: Vec<String> = Vec::new();

    // Simulated Unavailable and Locked across every operation.
    for mode in [MockStoreMode::Unavailable, MockStoreMode::Locked] {
        store.set_mode(mode);
        for result in [
            store.store(&reference, &SecretValue::new("overwrite")),
            store.resolve(&reference).map(|_| ()),
            store.delete(&reference),
        ] {
            if let Err(error) = result {
                error_strings(
                    &format!("{mode:?} error"),
                    &error,
                    &marker,
                    &mut all_strings,
                );
            }
        }
    }

    // NotFound via resolve and delete of a missing entry (Normal mode).
    store.set_mode(MockStoreMode::Normal);
    for result in [store.resolve(&absent).map(|_| ()), store.delete(&absent)] {
        let error: SecretStoreError = result.expect_err("missing entry must fail");
        assert_eq!(error, SecretStoreError::NotFound);
        error_strings("NotFound error", &error, &marker, &mut all_strings);
    }

    // Denied and Failure carry no payload that could hold the marker.
    for error in [
        SecretStoreError::Denied,
        SecretStoreError::Failure("synthetic-failure-label"),
    ] {
        error_strings(
            "directly constructed error",
            &error,
            &marker,
            &mut all_strings,
        );
    }

    // SecretValue Display/Debug are redacted even though it holds the marker.
    let value = SecretValue::new(marker.clone());
    assert_no_marker("SecretValue Display", &value.to_string(), &marker);
    assert_no_marker("SecretValue Debug", &format!("{value:?}"), &marker);
    all_strings.push(value.to_string());
    all_strings.push(format!("{value:?}"));

    // The store Debug never prints values (or even reference names).
    assert_no_marker("store Debug (normal)", &format!("{store:?}"), &marker);
    store.set_mode(MockStoreMode::Locked);
    assert_no_marker("store Debug (locked)", &format!("{store:?}"), &marker);
    all_strings.push(format!("{store:?}"));

    // The reference strings never contain the marker (refs hold names only).
    assert_no_marker("SecretRef Display", &reference.to_string(), &marker);
    assert_no_marker("SecretRef Debug", &format!("{reference:?}"), &marker);

    // Guard rail: the probe strings really are non-empty, so the assertions
    // above cannot pass vacuously.
    assert!(
        all_strings.iter().all(|text| !text.is_empty()),
        "redaction probe strings must be non-empty"
    );
    assert!(marker.len() > 8);
}

#[test]
fn secret_ref_round_trips_serde_json_without_secret_material() {
    let marker = "SYNTHETIC-SECRET-MARKER-serde".to_owned();
    let value = SecretValue::new(marker.clone());
    let reference = SecretRef::new("spike/serde-round-trip");

    // Prove the value really holds the marker before proving it cannot leak.
    assert_eq!(value.expose(), marker);

    let json = serde_json::to_string(&reference).expect("SecretRef serializes");
    assert!(
        !json.contains(&marker),
        "serialized SecretRef must not carry secret material"
    );
    let round_tripped: SecretRef = serde_json::from_str(&json).expect("SecretRef deserializes");
    assert_eq!(round_tripped, reference);

    // And the ref still resolves to the marker-holding value in the mock,
    // proving the material lives behind the store, not in the ref.
    let store = InMemorySecretStore::new();
    store
        .store(&reference, &value)
        .expect("mock store succeeds");
    assert_eq!(
        store
            .resolve(&reference)
            .expect("resolve succeeds")
            .expose(),
        marker
    );
}
