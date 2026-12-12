//! Real OS credential-store round trip (SPRINT-015 / M0-09).
//!
//! Uses the REAL [`OsSecretStore`] against the macOS login Keychain under the
//! dedicated disposable namespace `900DB-SPIKE-TEST`, with a per-run entry
//! name and a synthetic marker value. A RAII guard deletes the entry even on
//! assertion failure. If the OS store is genuinely unavailable in this
//! environment, these tests fail honestly with a clear message — there is no
//! silent skip.

use db900db_secrets::{OsSecretStore, SecretRef, SecretStore, SecretStoreError, SecretValue};
use std::time::{SystemTime, UNIX_EPOCH};

const SERVICE: &str = "900DB-SPIKE-TEST";

fn per_run_nonce() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock is after the Unix epoch")
        .as_nanos();
    format!("{nanos:x}-{}", std::process::id())
}

/// Deletes the entry on drop unless disarmed, so a failed assertion never
/// leaks a spike entry into the login keychain.
struct EntryGuard<'a> {
    store: &'a OsSecretStore,
    reference: SecretRef,
    armed: bool,
}

impl EntryGuard<'_> {
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for EntryGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            if let Err(error) = self.store.delete(&self.reference) {
                eprintln!(
                    "SPRINT-015 cleanup: could not delete {} entry {:?}: {error}",
                    SERVICE, self.reference
                );
            }
        }
    }
}

fn honest_panic(operation: &str, error: SecretStoreError) -> ! {
    panic!(
        "real OS credential store test failed at {operation}: this environment \
         must provide a working login keychain (SPRINT-015 fails honestly, no \
         silent skip): {error}"
    )
}

#[test]
fn real_store_round_trip_store_resolve_delete() {
    let store = OsSecretStore::new(SERVICE);
    let nonce = per_run_nonce();
    let reference = SecretRef::new(format!("spike-entry-{nonce}"));
    let marker = format!("SYNTHETIC-SECRET-MARKER-{nonce}");

    let mut guard = EntryGuard {
        store: &store,
        reference: reference.clone(),
        armed: true,
    };

    if let Err(error) = store.store(&reference, &SecretValue::new(marker.clone())) {
        honest_panic("store", error);
    }
    let resolved = match store.resolve(&reference) {
        Ok(value) => value,
        Err(error) => honest_panic("resolve", error),
    };
    assert_eq!(
        resolved.expose(),
        marker,
        "resolved secret must match exactly"
    );

    if let Err(error) = store.delete(&reference) {
        honest_panic("delete", error);
    }
    guard.disarm();

    match store.resolve(&reference) {
        Err(error @ SecretStoreError::NotFound) => {
            assert!(
                error.requires_prompt(),
                "NotFound must map to the prompt signal"
            );
        }
        other => panic!("expected NotFound after delete, got: {other:?}"),
    }
}

#[test]
fn real_store_delete_of_never_stored_entry_is_not_found() {
    let store = OsSecretStore::new(SERVICE);
    let reference = SecretRef::new(format!("spike-absent-{}", per_run_nonce()));

    match store.delete(&reference) {
        Err(SecretStoreError::NotFound) => {}
        other => panic!("expected NotFound deleting a never-stored entry, got: {other:?}"),
    }
}
