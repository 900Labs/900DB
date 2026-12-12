//! 900DB connector boundary: versioned value/error/envelope contract.
//!
//! This crate is the designated home for "shared adapter traits and tagged wire
//! values" (BUILD-SPEC §4.2). It defines the versioned contract layer that
//! every later M0 packet speaks:
//!
//! - [`WIRE_VERSION`] / [`ADAPTER_BOUNDARY_VERSION`] — explicit contract version.
//! - [`wire::Enveloped<T>`] — generic versioned envelope with a documented
//!   forward/backward compat rule.
//! - [`value::DbValue`] — tagged typed database values matching
//!   `adapter-contract.md` "Typed value invariants" exactly.
//! - [`error::ContractError`] — stable, bounded, redacted error taxonomy with
//!   retry classification.
//! - [`limits::Limits`] / [`envelope::Envelope::validate`] — bounded envelope +
//!   denial-of-service guard from `operation-protocol.md` spike defaults.
//!
//! ## Boundary rules (M0-04)
//!
//! Pure types + `serde` + tests. No async runtime, no driver crate, no
//! `#[tauri::command]`, no IPC channel, no session/operation supervisor, no
//! state machine, no generation tracking, and no credential resolution. The
//! `EngineAdapter` trait is declared in M0-07 (see [`adapter`]); M0-04 fixed
//! only the value/error/envelope *types* that the trait and every adapter
//! produce/consume.
//!
//! ## Dependency direction
//!
//! Per `engineering/system-architecture.md`: this crate depends inward on
//! nothing in the workspace. Engine adapters will depend on it; it never
//! depends on core, the desktop shell, or the renderer. `serde` is its first
//! and only non-dev dependency (build-time only, no network egress).

pub mod adapter;
pub mod envelope;
pub mod error;
pub mod limits;
pub mod value;
pub mod wire;

pub use adapter::{
    BatchResult, ColumnDescriptor, DatabaseObject, EngineAdapter, ExecuteRequest, Interrupt,
    ObjectDescriptor, ObjectKind,
};
pub use envelope::{enforce_preview_cap, Envelope, Row};
pub use error::{
    redact, ContractError, ErrorCategory, RedactedMessage, RetryClassification, ShortText,
    SqlState, MESSAGE_MAX, REDACTED_TOKEN, SHORT_TEXT_MAX, SQLSTATE_LEN,
};
pub use limits::{LimitKind, Limits, DEFAULT_LIMITS, KIB, MIB};
pub use value::{
    BinaryContent, BinaryValue, BsonValue, DateValue, DbValue, EngineId, FloatRepr, JsonValue,
    NaiveTimestamp, OffsetTimestamp, StreamRef, TimeValue, TypeIdentity, ADAPTER_BOUNDARY_VERSION,
    WIRE_VERSION,
};
pub use wire::{deserialize_envelope, serialize_envelope, Enveloped};
