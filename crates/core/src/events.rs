//! Operation events, the stale-rejection rule, and the violation counter.
//!
//! An [`OperationEvent`] is what crosses the (future) adapter -> core boundary
//! for one operation. It carries `(session_id, operation_id, generation,
//! sequence)` plus a payload. The supervisor's stale-rejection rule
//! ([`crate::supervisor::Supervisor::apply_event`]) is:
//!
//! 1. Unknown operation id -> drop + count [`DropReason::UnknownOperation`].
//! 2. Event session != operation session -> drop + count
//!    [`DropReason::SessionMismatch`].
//! 3. Event generation != operation generation -> drop + count
//!    [`DropReason::StaleGeneration`].
//! 4. Operation already terminal -> drop + count [`DropReason::TerminalLate`]
//!    (terminal is immutable; a late event must not mutate it).
//! 5. Event sequence duplicate or non-monotonic (<= last applied) -> drop +
//!    count [`DropReason::StaleSequence`].
//!
//! A dropped event is counted in [`ViolationCounter`] and NEVER mutates
//! operation state.

use db900db_connectors::Envelope;

use crate::ids::{Generation, OperationId, Sequence, SessionId};
use crate::operation::OperationState;

/// An event for one operation, carrying the identity triple + sequence.
#[derive(Debug, Clone)]
pub struct OperationEvent {
    pub session: SessionId,
    pub operation: OperationId,
    pub generation: Generation,
    pub sequence: Sequence,
    pub payload: EventPayload,
}

impl OperationEvent {
    /// Construct an event carrying a state-advance payload.
    pub fn advance(
        session: SessionId,
        operation: OperationId,
        generation: Generation,
        sequence: Sequence,
        target: OperationState,
    ) -> Self {
        OperationEvent {
            session,
            operation,
            generation,
            sequence,
            payload: EventPayload::Advance(target),
        }
    }

    /// Construct an event carrying a result-batch payload.
    pub fn batch(
        session: SessionId,
        operation: OperationId,
        generation: Generation,
        sequence: Sequence,
        envelope: Envelope,
    ) -> Self {
        OperationEvent {
            session,
            operation,
            generation,
            sequence,
            payload: EventPayload::Batch(envelope),
        }
    }
}

/// What an event asks the supervisor to do.
#[derive(Debug, Clone)]
pub enum EventPayload {
    /// Advance the operation to the given state (validated; illegal transition
    /// is an error, not a silent overwrite).
    Advance(OperationState),
    /// Deliver a bounded result batch into the operation's channel (subject to
    /// M0-04 limit enforcement + channel capacity).
    Batch(Envelope),
}

/// Outcome of [`crate::supervisor::Supervisor::apply_event`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// The event was applied (state advanced and/or batch accepted).
    Applied,
    /// The event was dropped (stale) and counted; it did not mutate state.
    Dropped(DropReason),
}

/// Why a stale event was dropped + counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropReason {
    /// No operation with that id is known.
    UnknownOperation,
    /// Event session id does not match the operation's session id.
    SessionMismatch,
    /// Event generation does not match the operation's generation.
    StaleGeneration,
    /// The operation is already terminal (immutable); the event is late.
    TerminalLate,
    /// Event sequence is a duplicate or non-monotonic.
    StaleSequence,
}

/// Local invariant-violation counter exposed by the supervisor. Every dropped
/// stale event increments exactly one bucket.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ViolationCounter {
    pub unknown_operation: u64,
    pub session_mismatch: u64,
    pub stale_generation: u64,
    pub terminal_late: u64,
    pub stale_sequence: u64,
}

impl ViolationCounter {
    /// Record one dropped event of the given reason.
    pub fn record(&mut self, reason: DropReason) {
        match reason {
            DropReason::UnknownOperation => self.unknown_operation += 1,
            DropReason::SessionMismatch => self.session_mismatch += 1,
            DropReason::StaleGeneration => self.stale_generation += 1,
            DropReason::TerminalLate => self.terminal_late += 1,
            DropReason::StaleSequence => self.stale_sequence += 1,
        }
    }

    /// Total dropped stale events across all reasons.
    pub fn total(&self) -> u64 {
        self.unknown_operation
            + self.session_mismatch
            + self.stale_generation
            + self.terminal_late
            + self.stale_sequence
    }
}
