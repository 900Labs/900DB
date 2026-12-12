//! Opaque session/operation identifiers, session generations, and per-operation
//! sequence numbers.
//!
//! Production sessions and operations use opaque random IDs. The session
//! generation advances when connecting, reconnecting, losing a connection, or
//! changing credentials or target. Events carry both IDs, the generation, and
//! a monotonically increasing sequence for the operation.
//!
//! ## Production ID strategy
//!
//! Each session and operation ID is 128 bits from the OS CSPRNG (`getrandom`).
//! Consecutive IDs are independent: observing one value does not reveal the
//! next. [`SessionId::synthetic`] / [`OperationId::synthetic`] remain for
//! deterministic fixtures only.

use std::fmt;

/// A 128-bit opaque session identifier.
///
/// Constructed by the supervisor's [`IdSource`] in production, or via
/// [`SessionId::synthetic`] for deterministic fixtures. The inner value is
/// never exposed arithmetically.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct SessionId(u128);

impl SessionId {
    /// Synthetic constructor for deterministic tests/fixtures ONLY. Production
    /// IDs are minted by the supervisor's [`IdSource`] and never constructed
    /// directly by a caller.
    pub fn synthetic(value: u128) -> Self {
        SessionId(value)
    }
}

impl fmt::Debug for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SessionId({:032x})", self.0)
    }
}

/// A 128-bit opaque operation identifier.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct OperationId(u128);

impl OperationId {
    /// Synthetic constructor for deterministic tests/fixtures ONLY.
    pub fn synthetic(value: u128) -> Self {
        OperationId(value)
    }
}

impl fmt::Debug for OperationId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "OperationId({:032x})", self.0)
    }
}

/// Monotonic session generation.
///
/// Increments on connect/reconnect and on credential/target changes. An event
/// whose generation does not match the operation's generation is stale and is
/// dropped + counted (see [`crate::events`]).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Generation(u64);

impl Generation {
    /// The initial generation of a brand-new (not-yet-connected) session.
    pub const ZERO: Generation = Generation(0);

    /// Return the next generation.
    pub const fn succ(self) -> Generation {
        Generation(self.0.wrapping_add(1))
    }

    /// Observable raw value (for assertions / diagnostics).
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

impl fmt::Debug for Generation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Generation({})", self.0)
    }
}

/// Monotonic per-operation event sequence.
///
/// Events for one operation must carry strictly increasing sequence numbers.
/// A duplicate or non-monotonic sequence is dropped + counted as a stale
/// invariant violation and must not mutate operation state.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Sequence(u64);

impl Sequence {
    /// The "no event yet applied" baseline. The first applied event must carry
    /// a sequence strictly greater than this.
    pub const ZERO: Sequence = Sequence(0);

    /// Construct a sequence from a raw value (deterministic fixtures).
    pub const fn synthetic(value: u64) -> Self {
        Sequence(value)
    }

    /// Return the next sequence.
    pub const fn succ(self) -> Sequence {
        Sequence(self.0.wrapping_add(1))
    }

    /// Observable raw value (for assertions / diagnostics).
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

impl fmt::Debug for Sequence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Sequence({})", self.0)
    }
}

/// Internal opaque-ID mint. Each ID is 128 bits from the OS CSPRNG.
/// Not constructible outside this crate.
#[derive(Debug, Clone, Default)]
pub(crate) struct IdSource;

impl IdSource {
    pub(crate) fn new() -> Self {
        IdSource
    }

    pub(crate) fn next_session(&mut self) -> SessionId {
        SessionId(self.next_u128())
    }

    pub(crate) fn next_operation(&mut self) -> OperationId {
        OperationId(self.next_u128())
    }

    fn next_u128(&mut self) -> u128 {
        let mut buf = [0u8; 16];
        getrandom::fill(&mut buf).expect("OS CSPRNG required to mint session/operation ids");
        u128::from_le_bytes(buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_opaque_and_distinct() {
        let mut src = IdSource::new();
        let a = src.next_session();
        let b = src.next_session();
        assert_ne!(a, b, "consecutive session ids must differ");
        let o = src.next_operation();
        // A session id and an operation id are never observationally equal to
        // a freshly minted sibling of the same kind.
        assert_ne!(o, src.next_operation());
        assert_ne!(format!("{a:?}"), format!("{b:?}"));
    }

    #[test]
    fn generation_is_monotonic() {
        let g = Generation::ZERO;
        let g1 = g.succ();
        assert!(g1 > g);
        assert_eq!(g1.as_u64(), 1);
        assert!(g1.succ() > g1);
    }

    #[test]
    fn sequence_ordering() {
        assert!(Sequence::synthetic(5) > Sequence::ZERO);
        assert!(Sequence::synthetic(3) < Sequence::synthetic(4));
    }
}
