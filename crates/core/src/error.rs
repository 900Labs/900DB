//! Core-internal supervisor error type.
//!
//! Failures that correspond to an M0-04 [`ContractError`] category (resource
//! limits, batch validation, channel backpressure) are carried as
//! [`SupervisorError::Contract`]; state-machine violations are core-internal
//! variants. This type is NOT part of the M0-04 wire contract — the supervisor's
//! own types stay core-internal unless a later packet promotes them.

use std::fmt;

use db900db_connectors::ContractError;

use crate::ids::{Generation, OperationId, SessionId};
use crate::operation::{OperationKind, OperationLane, OperationState};
use crate::session::SessionState;
use crate::transaction::TransactionState;

/// A failure raised by the supervisor or one of its state machines.
#[derive(Debug, Clone, PartialEq)]
pub enum SupervisorError {
    /// A session transition was attempted from a state that does not permit it.
    /// `detail` is a short stable label naming the attempted action.
    IllegalSessionTransition {
        from: SessionState,
        detail: &'static str,
    },
    /// An operation transition `from -> to` is not in the legal arc table.
    IllegalOperationTransition {
        from: OperationState,
        to: OperationState,
    },
    /// A transaction transition `from -> to` is not in the legal arc table.
    IllegalTransactionTransition {
        from: TransactionState,
        to: TransactionState,
    },
    /// An operation is already in a terminal state and cannot be moved.
    AlreadyTerminal(OperationState),
    /// No such session id is known to the supervisor.
    UnknownSession(SessionId),
    /// No such operation id is known to the supervisor.
    UnknownOperation(OperationId),
    /// A cancel targeted a generation that is not the current session generation
    /// (the cancel must target the exact operation/generation).
    StaleCancel {
        operation: OperationId,
        requested_generation: Generation,
        current_generation: Generation,
    },
    /// The global active-operation budget (`min(4, logical_cpus)`) is full.
    ConcurrencyExhausted { cap: usize, in_use: usize },
    /// The per-session lane (one interactive, one metadata) is already occupied.
    LaneBusy { lane: OperationLane },
    /// The bounded batch channel (capacity 2) is full; the producer is rejected
    /// (REJECT-on-full backpressure — see [`crate::bounded`]).
    ChannelFull { capacity: usize },
    /// The operation has no live batch channel (it is not running).
    NoChannel(OperationId),
    /// An operation was requested on a session that is not in the connected
    /// state.
    NotConnected(SessionState),
    /// A write/DDL operation was requested on a read-only session.
    WriteDisabled { kind: OperationKind },
    /// An M0-04 contract error (e.g. a resource-limit / batch-validation
    /// failure) surfaced through the supervisor.
    Contract(ContractError),
}

impl From<ContractError> for SupervisorError {
    fn from(e: ContractError) -> Self {
        SupervisorError::Contract(e)
    }
}

impl fmt::Display for SupervisorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::IllegalSessionTransition { detail, .. } => {
                write!(f, "session cannot {detail} from its current state")
            }
            Self::IllegalOperationTransition { .. } => {
                f.write_str("that operation state change is not allowed")
            }
            Self::IllegalTransactionTransition { .. } => {
                f.write_str("that transaction state change is not allowed")
            }
            Self::AlreadyTerminal(_) => f.write_str("that operation has already finished"),
            Self::UnknownSession(_) => f.write_str("unknown session"),
            Self::UnknownOperation(_) => f.write_str("unknown operation"),
            Self::StaleCancel { .. } => {
                f.write_str("cancel targeted a stale operation; nothing changed")
            }
            Self::ConcurrencyExhausted { .. } => f.write_str(
                "the operation concurrency limit is reached; wait for a running operation to finish",
            ),
            Self::LaneBusy { .. } => f.write_str(
                "another operation is already running on this session; cancel it or wait for it to finish",
            ),
            Self::ChannelFull { .. } => f.write_str("the result channel is full; retry later"),
            Self::NoChannel(_) => f.write_str("that operation is not running"),
            Self::NotConnected(_) => f.write_str("the session is not connected"),
            Self::WriteDisabled { .. } => {
                f.write_str("the session is read-only; leave safe mode first")
            }
            Self::Contract(err) => f.write_str(err.redacted_message.as_str()),
        }
    }
}

impl std::error::Error for SupervisorError {}

#[cfg(test)]
mod display_tests {
    use super::SupervisorError;
    use crate::ids::{Generation, OperationId, SessionId};
    use crate::operation::{OperationKind, OperationLane, OperationState};
    use crate::session::SessionState;
    use crate::transaction::TransactionState;

    #[test]
    fn display_is_redacted_and_non_empty() {
        let samples = [
            SupervisorError::IllegalSessionTransition {
                from: SessionState::Disconnected,
                detail: "close",
            },
            SupervisorError::IllegalOperationTransition {
                from: OperationState::Completed,
                to: OperationState::Running,
            },
            SupervisorError::IllegalTransactionTransition {
                from: TransactionState::None,
                to: TransactionState::Active,
            },
            SupervisorError::AlreadyTerminal(OperationState::Failed),
            SupervisorError::UnknownSession(SessionId::synthetic(0)),
            SupervisorError::UnknownOperation(OperationId::synthetic(0)),
            SupervisorError::StaleCancel {
                operation: OperationId::synthetic(0),
                requested_generation: Generation::ZERO,
                current_generation: Generation::ZERO.succ(),
            },
            SupervisorError::ConcurrencyExhausted { cap: 4, in_use: 4 },
            SupervisorError::LaneBusy {
                lane: OperationLane::Interactive,
            },
            SupervisorError::ChannelFull { capacity: 2 },
            SupervisorError::NoChannel(OperationId::synthetic(1)),
            SupervisorError::NotConnected(SessionState::Disconnected),
            SupervisorError::WriteDisabled {
                kind: OperationKind::Write,
            },
        ];
        for error in samples {
            let text = error.to_string();
            assert!(!text.is_empty(), "{error:?}");
            assert!(!text.contains("SessionId"), "{text}");
            assert!(!text.contains("OperationId"), "{text}");
        }
    }
}
