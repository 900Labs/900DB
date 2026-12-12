//! Versioned wire wrapper.
//!
//! [`Enveloped<T>`] is the generic versioned envelope that wraps any payload
//! crossing the IPC boundary. The version field is stamped from
//! [`crate::WIRE_VERSION`] by [`Enveloped::new`].
//!
//! ## Compat rule
//!
//! - Backward (old payload, new code): a payload with `version` less than
//!   [`crate::WIRE_VERSION`] is accepted only if the carrier can still decode it.
//!   For M0, the contract is single-version, so a payload with a lesser version
//!   than the constant is treated as a protocol error at the layer that knows
//!   the historical shapes; this layer only records the version.
//! - Forward (new payload, old code): a payload with `version` GREATER than the
//!   version the receiver knows is rejected as a `ProtocolVersion` error by
//!   [`Enveloped::require_current`]. An unknown future payload is never silently
//!   coerced (per BUILD-SPEC §4.5 "no fake abstraction" and §5 item 11).
//!
//! Bumping [`crate::WIRE_VERSION`] is a wire change and MUST ship paired golden
//! fixtures + a documented migration in the same change set.

use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::error::{ContractError, ErrorCategory, RetryClassification};
use crate::WIRE_VERSION;

/// Generic versioned envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Enveloped<T> {
    pub version: u32,
    pub payload: T,
}

impl<T> Enveloped<T> {
    /// Wrap `payload` stamped with the current [`WIRE_VERSION`].
    pub fn new(payload: T) -> Self {
        Enveloped {
            version: WIRE_VERSION,
            payload,
        }
    }

    /// True iff the recorded version equals the current [`WIRE_VERSION`].
    pub fn is_current_version(&self) -> bool {
        self.version == WIRE_VERSION
    }

    /// Reject a forward-versioned (future) payload as a protocol error.
    ///
    /// A payload strictly NEWER than the known version is never silently
    /// accepted. Equal-version payloads pass. (Older-version handling is the
    /// caller's responsibility, since only the caller knows the historical
    /// shapes; this layer records but does not translate history.)
    pub fn require_current(&self) -> Result<(), ContractError>
    where
        T: Sized,
    {
        if self.version > WIRE_VERSION {
            return Err(ContractError::new(
                ErrorCategory::ProtocolVersion,
                RetryClassification::Never,
                "envelope version is newer than the known wire version",
                None,
                None,
                "protocol.envelope_version_too_new",
            ));
        }
        Ok(())
    }
}

/// Convenience: stamp + serialize an envelope to a generic writer via serde.
///
/// Kept generic over the serializer so this crate does not depend on a specific
/// format crate at runtime (only `serde`).
pub fn serialize_envelope<S, T>(envelope: &Enveloped<T>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
    T: Serialize,
{
    envelope.serialize(serializer)
}

/// Convenience: deserialize + record version via serde.
pub fn deserialize_envelope<'de, D, T>(deserializer: D) -> Result<Enveloped<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: DeserializeOwned,
{
    Enveloped::<T>::deserialize(deserializer)
}
