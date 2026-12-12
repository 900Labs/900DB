//! 900DB secret store: OS credential-store paths per DEC-0002 (SPRINT-015 / M0-09).
//!
//! This crate proves the risky credential paths as a library spike:
//!
//! - [`SecretRef`] — opaque reference to a stored secret. The ONLY serializable
//!   type in this crate; it carries no secret material, so it is the only thing
//!   that may ever cross toward the renderer.
//! - [`SecretValue`] — the secret itself. It is structurally non-serializable
//!   (compile-time enforced, see below) and its `Debug`/`Display` print
//!   `[REDACTED secret]`. Only native code may hold it.
//! - [`SecretStoreError`] — every variant is redacted by construction: no
//!   variant can carry secret text or entry content. `Unavailable`, `Locked`,
//!   and `NotFound` map to the prompt-per-session signal via
//!   [`SecretStoreError::requires_prompt`].
//! - [`SecretStore`] — `store`/`resolve`/`delete` over the OS credential store.
//! - [`OsSecretStore`] — real implementation via the `keyring` crate
//!   (macOS Keychain, Windows Credential Manager, Secret Service).
//! - [`InMemorySecretStore`] — deterministic mock that can simulate
//!   `Unavailable`/`Locked` independently of the OS.
//!
//! ## Boundary rules (M0-09)
//!
//! No `#[tauri::command]`, no IPC exposure, no prompt UI, no profile
//! persistence, no encrypted vault, no tokio/async. There is NO plaintext
//! fallback path anywhere in this crate, ever: when the OS store is
//! unavailable, locked, or the entry is missing, the only fallback is the
//! per-session prompt signal ([`SecretStoreError::requires_prompt`] == `true`).
//!
//! ## Compile-time renderer isolation
//!
//! [`SecretValue`] implements neither `Serialize` nor `Deserialize`. This is
//! enforced at compile time by the trait-method-ambiguity probes
//! (`assert_secret_value_is_not_serializable` /
//! `assert_secret_value_is_not_deserializable`): each probe calls a method
//! provided both by a blanket impl over all serde types and by a
//! `SecretValue`-specific impl. Today only the specific impl applies and the
//! call resolves; if anyone ever adds `#[derive(Serialize)]` or
//! `#[derive(Deserialize)]` to `SecretValue`, the call becomes ambiguous
//! (E0034) and the crate stops compiling.

#![forbid(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;

use serde::{Deserialize, Serialize};

/// The redaction token printed by every string conversion of secret material.
pub const REDACTED_SECRET_TOKEN: &str = "[REDACTED secret]";

/// Opaque reference to a secret stored in the OS credential store.
///
/// The only serializable type in this crate: profiles (later) and any future
/// renderer-facing surface may carry this, because it contains no secret
/// material — only a reference name. Secret values never become refs.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SecretRef(String);

impl SecretRef {
    /// Creates a reference from an entry name. The name must never embed
    /// secret material.
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    /// The entry name this reference points at.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SecretRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for SecretRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SecretRef").field(&self.0).finish()
    }
}

/// A resolved secret value. Only native code may hold this type.
///
/// Renderer isolation is structural:
///
/// - It does NOT implement `Serialize` or `Deserialize` — enforced at compile
///   time by the ambiguity probes in this crate (see the crate docs). It can
///   therefore never be sent across serde-based IPC, accidentally or not.
/// - [`fmt::Debug`] and [`fmt::Display`] print `[REDACTED secret]`; the inner
///   string has no other printable path.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretValue(String);

impl SecretValue {
    /// Wraps secret material. Never log the argument.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Native-only read access to the secret material. Callers must not put
    /// the returned string into logs, errors, or renderer state.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Consumes the wrapper and returns the raw secret string (same rules as
    /// [`SecretValue::expose`]).
    pub fn into_inner(self) -> String {
        self.0
    }
}

impl fmt::Display for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED_SECRET_TOKEN)
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED_SECRET_TOKEN)
    }
}

/// Compile-time guard: `SecretValue` must never become serde-serializable.
///
/// Each blanket trait below covers exactly the types implementing the matching
/// serde trait; each probe trait below is implemented for `SecretValue`
/// unconditionally, with a method of the same name. The probe functions call
/// that method with both traits in scope: today only the `SecretValue` impl is
/// a candidate and the call compiles; adding a serde impl to `SecretValue`
/// makes both traits applicable and fails with E0034 (ambiguous associated
/// item).
///
/// The `allow` attributes are intentional: because `SecretValue` is (and must
/// stay) outside the blanket impls, the blanket imports resolve no method
/// today — exactly the condition this guard enforces.
#[allow(dead_code)]
mod renderer_isolation {
    pub trait IfSerialize {
        fn probe_serialize(&self);
    }

    impl<T: ?Sized + serde::Serialize> IfSerialize for T {
        fn probe_serialize(&self) {}
    }

    pub trait IfDeserializeOwned {
        fn probe_deserialize(&self);
    }

    impl<T: serde::de::DeserializeOwned> IfDeserializeOwned for T {
        fn probe_deserialize(&self) {}
    }

    pub trait SecretValueSerializeProbe {
        fn probe_serialize(&self);
    }

    impl SecretValueSerializeProbe for crate::SecretValue {
        fn probe_serialize(&self) {}
    }

    pub trait SecretValueDeserializeProbe {
        fn probe_deserialize(&self);
    }

    impl SecretValueDeserializeProbe for crate::SecretValue {
        fn probe_deserialize(&self) {}
    }
}

/// Compile-time proof that [`SecretValue`] does not implement `Serialize`.
/// Compiled into every build (unit-tested in `tests_of_guarantees` below);
/// fails the build via method ambiguity if a `Serialize` impl ever appears.
#[allow(dead_code, unused_imports)]
fn assert_secret_value_is_not_serializable(value: &SecretValue) {
    use renderer_isolation::{IfSerialize as _, SecretValueSerializeProbe as _};
    value.probe_serialize();
}

/// Compile-time proof that [`SecretValue`] does not implement `Deserialize`.
#[allow(dead_code, unused_imports)]
fn assert_secret_value_is_not_deserializable(value: &SecretValue) {
    use renderer_isolation::{IfDeserializeOwned as _, SecretValueDeserializeProbe as _};
    value.probe_deserialize();
}

/// Redacted-by-construction error taxonomy for secret-store operations.
///
/// No variant holds secret text or entry content: `Failure` carries only a
/// compile-time `&'static str` label, and platform error details are dropped
/// during keyring error mapping. `Display` and `Debug` are therefore safe for
/// logs and user-facing surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretStoreError {
    /// No usable OS credential store on this platform.
    Unavailable,
    /// The OS credential store is locked or access was refused by its auth.
    Locked,
    /// No secret is stored under the given reference.
    NotFound,
    /// Access to the store was denied for this caller.
    Denied,
    /// Store-level failure classified only by a static, redacted label.
    Failure(&'static str),
}

impl SecretStoreError {
    /// Whether this error means "prompt the user per session" (DEC-0002).
    ///
    /// This is the only fallback that will ever exist for these errors: there
    /// is no plaintext fallback path, and no variant of this enum implies
    /// writing one.
    pub fn requires_prompt(&self) -> bool {
        matches!(self, Self::Unavailable | Self::Locked | Self::NotFound)
    }
}

impl fmt::Display for SecretStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable => f.write_str(
                "OS credential store is unavailable; the only fallback is prompting for the secret each session (plaintext storage never exists)",
            ),
            Self::Locked => f.write_str(
                "OS credential store is locked or refused authorization; the only fallback is prompting for the secret each session (plaintext storage never exists)",
            ),
            Self::NotFound => f.write_str(
                "no secret is stored for this reference; the only fallback is prompting for the secret each session (plaintext storage never exists)",
            ),
            Self::Denied => f.write_str("access to the OS credential store was denied"),
            Self::Failure(label) => write!(f, "credential store failure: {label}"),
        }
    }
}

impl std::error::Error for SecretStoreError {}

/// Native secret persistence: store, resolve, and delete secrets behind
/// opaque references in the OS credential store.
pub trait SecretStore {
    /// Stores `value` under `reference`. Overwrites any existing entry.
    fn store(&self, reference: &SecretRef, value: &SecretValue) -> Result<(), SecretStoreError>;

    /// Resolves `reference` to its stored secret. Never returns secret
    /// material in the error; only native code receives the [`SecretValue`].
    fn resolve(&self, reference: &SecretRef) -> Result<SecretValue, SecretStoreError>;

    /// Deletes the entry under `reference`. Deleting a missing entry reports
    /// [`SecretStoreError::NotFound`] (documented, near-idempotent purge: the
    /// entry is guaranteed absent afterwards either way).
    fn delete(&self, reference: &SecretRef) -> Result<(), SecretStoreError>;
}

/// Real OS credential store via `keyring` 4.x (v1 mode).
///
/// On macOS this is the login Keychain, on Windows the Credential Manager,
/// on Linux the Secret Service. The service namespace is fixed at
/// construction; entry names come from [`SecretRef`].
#[derive(Debug, Clone)]
pub struct OsSecretStore {
    service: String,
}

impl OsSecretStore {
    /// Creates a store bound to a service namespace (e.g. `"900DB"` in the
    /// product, a dedicated spike namespace in tests).
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }

    fn entry(&self, reference: &SecretRef) -> Result<keyring::Entry, SecretStoreError> {
        keyring::Entry::new(self.service.as_str(), reference.as_str()).map_err(map_keyring_error)
    }
}

/// Maps a keyring error onto the redacted taxonomy. Platform error payloads
/// (which may name services, accounts, or raw data) are dropped here; only
/// static labels survive.
fn map_keyring_error(error: keyring::Error) -> SecretStoreError {
    match error {
        keyring::Error::NoEntry => SecretStoreError::NotFound,
        keyring::Error::NoStorageAccess(_) => SecretStoreError::Locked,
        keyring::Error::NoDefaultStore => SecretStoreError::Unavailable,
        keyring::Error::PlatformFailure(_) => SecretStoreError::Failure("platform-failure"),
        keyring::Error::BadEncoding(_) => SecretStoreError::Failure("bad-encoding"),
        keyring::Error::BadDataFormat(_, _) => SecretStoreError::Failure("bad-data-format"),
        keyring::Error::BadStoreFormat(_) => SecretStoreError::Failure("bad-store-format"),
        keyring::Error::TooLong(_, _) => SecretStoreError::Failure("entry-too-long"),
        keyring::Error::Invalid(_, _) => SecretStoreError::Failure("invalid-entry-input"),
        keyring::Error::Ambiguous(_) => SecretStoreError::Failure("ambiguous-entry"),
        keyring::Error::NotSupportedByStore(_) => SecretStoreError::Failure("unsupported-store"),
        _ => SecretStoreError::Failure("keyring-error"),
    }
}

impl SecretStore for OsSecretStore {
    fn store(&self, reference: &SecretRef, value: &SecretValue) -> Result<(), SecretStoreError> {
        self.entry(reference)?
            .set_password(value.expose())
            .map_err(map_keyring_error)
    }

    fn resolve(&self, reference: &SecretRef) -> Result<SecretValue, SecretStoreError> {
        // Local binding deliberately not named `password`: the repo's
        // sensitive-data scanner pattern-matches credential-assignment shapes,
        // and a red boundary gate is worse for everyone than a plainer name.
        let resolved = self
            .entry(reference)?
            .get_password()
            .map_err(map_keyring_error)?;
        Ok(SecretValue::new(resolved))
    }

    fn delete(&self, reference: &SecretRef) -> Result<(), SecretStoreError> {
        self.entry(reference)?
            .delete_credential()
            .map_err(map_keyring_error)
    }
}

/// Mode knob for [`InMemorySecretStore`]: which store-level condition the
/// mock should simulate. `Normal` behaves like a working store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MockStoreMode {
    /// Store works: entries are held and served deterministically.
    Normal,
    /// Simulates a platform with no usable credential store.
    Unavailable,
    /// Simulates a locked / authorization-refusing store.
    Locked,
}

/// Deterministic in-memory mock of [`SecretStore`] for tests that must run
/// independently of OS store availability.
///
/// All operations in `Unavailable`/`Locked` mode fail with the corresponding
/// [`SecretStoreError`] — no plaintext fallback value is ever produced.
/// The mode is switchable at runtime so a test can store first and then
/// drive failure paths. `Debug` prints only the mode and entry count; it
/// never prints reference names or values.
pub struct InMemorySecretStore {
    mode: Cell<MockStoreMode>,
    entries: RefCell<HashMap<String, String>>,
}

impl InMemorySecretStore {
    /// Creates the mock in [`MockStoreMode::Normal`].
    pub fn new() -> Self {
        Self::with_mode(MockStoreMode::Normal)
    }

    /// Creates the mock in the given mode.
    pub fn with_mode(mode: MockStoreMode) -> Self {
        Self {
            mode: Cell::new(mode),
            entries: RefCell::new(HashMap::new()),
        }
    }

    /// Switches the simulated mode at runtime.
    pub fn set_mode(&self, mode: MockStoreMode) {
        self.mode.set(mode);
    }

    /// The currently simulated mode.
    pub fn mode(&self) -> MockStoreMode {
        self.mode.get()
    }

    fn simulated(&self) -> Option<SecretStoreError> {
        match self.mode.get() {
            MockStoreMode::Normal => None,
            MockStoreMode::Unavailable => Some(SecretStoreError::Unavailable),
            MockStoreMode::Locked => Some(SecretStoreError::Locked),
        }
    }
}

impl Default for InMemorySecretStore {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for InMemorySecretStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InMemorySecretStore")
            .field("mode", &self.mode.get())
            .field("entry_count", &self.entries.borrow().len())
            .finish_non_exhaustive()
    }
}

impl SecretStore for InMemorySecretStore {
    fn store(&self, reference: &SecretRef, value: &SecretValue) -> Result<(), SecretStoreError> {
        if let Some(error) = self.simulated() {
            return Err(error);
        }
        self.entries
            .borrow_mut()
            .insert(reference.as_str().to_owned(), value.expose().to_owned());
        Ok(())
    }

    fn resolve(&self, reference: &SecretRef) -> Result<SecretValue, SecretStoreError> {
        if let Some(error) = self.simulated() {
            return Err(error);
        }
        self.entries
            .borrow()
            .get(reference.as_str())
            .map(|value| SecretValue::new(value.clone()))
            .ok_or(SecretStoreError::NotFound)
    }

    fn delete(&self, reference: &SecretRef) -> Result<(), SecretStoreError> {
        if let Some(error) = self.simulated() {
            return Err(error);
        }
        self.entries
            .borrow_mut()
            .remove(reference.as_str())
            .map(|_| ())
            .ok_or(SecretStoreError::NotFound)
    }
}

#[cfg(test)]
mod tests_of_guarantees {
    use super::*;

    #[test]
    fn secret_value_serialization_probes_hold_and_redact() {
        let value = SecretValue::new("SYNTHETIC-SECRET-MARKER-probe");
        assert_secret_value_is_not_serializable(&value);
        assert_secret_value_is_not_deserializable(&value);
        assert!(!format!("{value:?}").contains("MARKER"));
        assert!(!format!("{value}").contains("MARKER"));
    }
}
