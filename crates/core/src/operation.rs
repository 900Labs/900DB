//! Operation lifecycle state machine.
//!
//! Once an operation reaches a terminal state, further transitions fail.
//!
//! Allowed transitions
//!
//! ```text
//! Created         -> Accepted | Failed | Unknown(invalidate)
//! Accepted        -> Running | CancelRequested | Failed | Unknown(invalidate)
//! Running         -> Completed | Failed | CancelRequested | Unknown(invalidate)
//! CancelRequested -> Canceled | Completed | Unknown
//! ```
//!
//! The `Unknown(invalidate)` arcs model connection loss / reconnect: a pending
//! operation whose outcome can no longer be determined becomes `Unknown`. They
//! are NOT a way for a client timer to claim cancellation (see
//! [`crate::supervisor::Supervisor::timer_expired`]).
//!
//! A failure during cancellation resolves to `Canceled`, `Completed`, or
//! `Unknown` according to the adapter outcome.

use crate::error::SupervisorError;
use crate::ids::{Generation, OperationId, Sequence, SessionId};

/// Which per-session lane an operation occupies. A session may have at most one
/// non-terminal operation per lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationLane {
    /// The single interactive query lane.
    Interactive,
    /// The optional separate metadata lane.
    Metadata,
}

/// What the operation intends to do. Orthogonal to [`OperationLane`].
///
/// Read-only is the default session mode; [`OperationKind::Write`] and
/// [`OperationKind::Ddl`] are refused unless the session is write-enabled.
/// Adapter-level read-only flags remain defense in depth, not this check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationKind {
    /// A read (SELECT / find / metadata inspect). Legal on a read-only session.
    Read,
    /// A data-changing statement. Requires [`crate::session::SessionMode::WriteEnabled`].
    Write,
    /// Schema-changing / DDL. Requires [`crate::session::SessionMode::WriteEnabled`].
    Ddl,
}

impl OperationKind {
    /// True if this kind is refused on a read-only session.
    pub fn requires_write(self) -> bool {
        matches!(self, OperationKind::Write | OperationKind::Ddl)
    }
}

/// Operation lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationState {
    Created,
    Accepted,
    Running,
    CancelRequested,
    /// Terminal: the operation completed normally.
    Completed,
    /// Terminal: the operation failed.
    Failed,
    /// Terminal: cancellation was confirmed by the adapter.
    Canceled,
    /// Terminal: the outcome could not be determined (honest gap).
    Unknown,
}

/// The four honest terminal outcomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalState {
    Completed,
    Failed,
    Canceled,
    Unknown,
}

impl From<TerminalState> for OperationState {
    fn from(t: TerminalState) -> Self {
        match t {
            TerminalState::Completed => OperationState::Completed,
            TerminalState::Failed => OperationState::Failed,
            TerminalState::Canceled => OperationState::Canceled,
            TerminalState::Unknown => OperationState::Unknown,
        }
    }
}

impl OperationState {
    /// True for the four terminal outcomes.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            OperationState::Completed
                | OperationState::Failed
                | OperationState::Canceled
                | OperationState::Unknown
        )
    }

    /// The terminal outcome, if this state is terminal.
    pub fn terminal(self) -> Option<TerminalState> {
        match self {
            OperationState::Completed => Some(TerminalState::Completed),
            OperationState::Failed => Some(TerminalState::Failed),
            OperationState::Canceled => Some(TerminalState::Canceled),
            OperationState::Unknown => Some(TerminalState::Unknown),
            _ => None,
        }
    }

    /// True iff `from -> to` is a legal operation transition (the arc table
    /// documented at the top of this module).
    pub fn is_legal_transition(from: OperationState, to: OperationState) -> bool {
        use OperationState::*;
        matches!(
            (from, to),
            (Created, Accepted)
                | (Created, Failed)
                | (Created, Unknown)
                | (Accepted, Running)
                | (Accepted, CancelRequested)
                | (Accepted, Failed)
                | (Accepted, Unknown)
                | (Running, Completed)
                | (Running, Failed)
                | (Running, CancelRequested)
                | (Running, Unknown)
                | (CancelRequested, Canceled)
                | (CancelRequested, Completed)
                | (CancelRequested, Unknown)
        )
    }
}

/// An operation: identity + the session/generation it belongs to + lane + state
/// + the last applied event sequence + a once-only submission witness.
#[derive(Debug, Clone)]
pub struct Operation {
    id: OperationId,
    session: SessionId,
    generation: Generation,
    lane: OperationLane,
    kind: OperationKind,
    state: OperationState,
    last_sequence: Sequence,
    submit_count: u32,
}

impl Operation {
    /// New operation in the Created state, belonging to `session`/`generation`.
    pub fn new(
        id: OperationId,
        session: SessionId,
        generation: Generation,
        lane: OperationLane,
        kind: OperationKind,
    ) -> Self {
        Operation {
            id,
            session,
            generation,
            lane,
            kind,
            state: OperationState::Created,
            last_sequence: Sequence::ZERO,
            submit_count: 0,
        }
    }

    pub fn id(&self) -> OperationId {
        self.id
    }
    pub fn session(&self) -> SessionId {
        self.session
    }
    pub fn generation(&self) -> Generation {
        self.generation
    }
    pub fn lane(&self) -> OperationLane {
        self.lane
    }
    pub fn kind(&self) -> OperationKind {
        self.kind
    }
    pub fn state(&self) -> OperationState {
        self.state
    }
    pub fn last_sequence(&self) -> Sequence {
        self.last_sequence
    }
    /// How many times the request was submitted to the (future) adapter. Always
    /// 0 until start, then 1. Used as the reconnect non-replay witness.
    pub fn submit_count(&self) -> u32 {
        self.submit_count
    }

    /// Record that the request was submitted once (at start).
    pub(crate) fn mark_submitted(&mut self) {
        if self.submit_count == 0 {
            self.submit_count = 1;
        }
    }

    /// Record the sequence of the most-recent applied (non-stale) event.
    pub(crate) fn set_last_sequence(&mut self, seq: Sequence) {
        self.last_sequence = seq;
    }

    /// Validate and apply `from -> to`. Returns the new state or an error.
    /// Terminal immutability is enforced: a transition out of a terminal state
    /// is rejected (and reported as [`SupervisorError::AlreadyTerminal`]).
    pub fn apply_transition(
        &mut self,
        target: OperationState,
    ) -> Result<OperationState, SupervisorError> {
        let from = self.state;
        if !OperationState::is_legal_transition(from, target) {
            return Err(if from.is_terminal() {
                SupervisorError::AlreadyTerminal(from)
            } else {
                SupervisorError::IllegalOperationTransition { from, to: target }
            });
        }
        self.state = target;
        Ok(target)
    }
}
