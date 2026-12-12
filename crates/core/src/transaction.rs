//! Transaction lifecycle state machine.
//!
//! The usual path moves from `None` through `Beginning` and `Active` to
//! `Committing` or `RollingBack`. A confirmed commit or rollback restores
//! `None`. The adapter must establish a known state before an uncertain or
//! aborted connection can be reused. A disconnect alone proves no outcome.
//!
//! The `Unknown` state is the honest "we do not know the transaction outcome"
//! state. It is reached on connection loss (no native proof) and on reconnect
//! (certainty cleared). Beginning a new transaction from `Unknown` or
//! `FailedAborted` is illegal — those states must be resolved (rollback /
//! reconnect) first.

use crate::error::SupervisorError;

/// Transaction lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransactionState {
    /// No transaction (autocommit).
    #[default]
    None,
    /// `BEGIN` issued, not yet confirmed.
    Beginning,
    /// Transaction is active.
    Active,
    /// `COMMIT` issued, outcome pending.
    Committing,
    /// `ROLLBACK` issued, outcome pending.
    RollingBack,
    /// Outcome could not be determined (connection lost / no native proof).
    Unknown,
    /// The transaction failed/aborted and requires explicit rollback.
    FailedAborted,
}

impl TransactionState {
    /// Begin a transaction: None -> Beginning. Illegal from any other state
    /// (an in-flight / unknown / aborted transaction must be resolved first).
    pub fn begin(self) -> Result<TransactionState, SupervisorError> {
        match self {
            TransactionState::None => Ok(TransactionState::Beginning),
            _ => Err(SupervisorError::IllegalTransactionTransition {
                from: self,
                to: TransactionState::Beginning,
            }),
        }
    }

    /// Begin confirmed: Beginning -> Active.
    pub fn began(self) -> Result<TransactionState, SupervisorError> {
        match self {
            TransactionState::Beginning => Ok(TransactionState::Active),
            _ => Err(SupervisorError::IllegalTransactionTransition {
                from: self,
                to: TransactionState::Active,
            }),
        }
    }

    /// Begin failed: Beginning -> None.
    pub fn begin_failed(self) -> Result<TransactionState, SupervisorError> {
        match self {
            TransactionState::Beginning => Ok(TransactionState::None),
            _ => Err(SupervisorError::IllegalTransactionTransition {
                from: self,
                to: TransactionState::None,
            }),
        }
    }

    /// Commit issued: Active -> Committing.
    pub fn commit(self) -> Result<TransactionState, SupervisorError> {
        match self {
            TransactionState::Active => Ok(TransactionState::Committing),
            _ => Err(SupervisorError::IllegalTransactionTransition {
                from: self,
                to: TransactionState::Committing,
            }),
        }
    }

    /// Rollback issued: Active|FailedAborted -> RollingBack.
    pub fn rollback(self) -> Result<TransactionState, SupervisorError> {
        match self {
            TransactionState::Active | TransactionState::FailedAborted => {
                Ok(TransactionState::RollingBack)
            }
            _ => Err(SupervisorError::IllegalTransactionTransition {
                from: self,
                to: TransactionState::RollingBack,
            }),
        }
    }

    /// Engine error mid-transaction: Active -> FailedAborted.
    pub fn abort(self) -> Result<TransactionState, SupervisorError> {
        match self {
            TransactionState::Active => Ok(TransactionState::FailedAborted),
            _ => Err(SupervisorError::IllegalTransactionTransition {
                from: self,
                to: TransactionState::FailedAborted,
            }),
        }
    }

    /// Connection lost mid-flight: Beginning|Active|Committing|RollingBack ->
    /// Unknown (no native proof). The UI never infers rollback here.
    pub fn lost(self) -> Result<TransactionState, SupervisorError> {
        match self {
            TransactionState::Beginning
            | TransactionState::Active
            | TransactionState::Committing
            | TransactionState::RollingBack => Ok(TransactionState::Unknown),
            _ => Err(SupervisorError::IllegalTransactionTransition {
                from: self,
                to: TransactionState::Unknown,
            }),
        }
    }

    /// Commit succeeded: Committing -> None.
    pub fn committed(self) -> Result<TransactionState, SupervisorError> {
        match self {
            TransactionState::Committing => Ok(TransactionState::None),
            _ => Err(SupervisorError::IllegalTransactionTransition {
                from: self,
                to: TransactionState::None,
            }),
        }
    }

    /// Commit outcome unknown: Committing -> Unknown.
    pub fn commit_unknown(self) -> Result<TransactionState, SupervisorError> {
        match self {
            TransactionState::Committing => Ok(TransactionState::Unknown),
            _ => Err(SupervisorError::IllegalTransactionTransition {
                from: self,
                to: TransactionState::Unknown,
            }),
        }
    }

    /// Commit failed: Committing -> FailedAborted.
    pub fn commit_failed(self) -> Result<TransactionState, SupervisorError> {
        match self {
            TransactionState::Committing => Ok(TransactionState::FailedAborted),
            _ => Err(SupervisorError::IllegalTransactionTransition {
                from: self,
                to: TransactionState::FailedAborted,
            }),
        }
    }

    /// Rollback succeeded: RollingBack -> None.
    pub fn rolled_back(self) -> Result<TransactionState, SupervisorError> {
        match self {
            TransactionState::RollingBack => Ok(TransactionState::None),
            _ => Err(SupervisorError::IllegalTransactionTransition {
                from: self,
                to: TransactionState::None,
            }),
        }
    }

    /// Rollback outcome unknown: RollingBack -> Unknown.
    pub fn rollback_unknown(self) -> Result<TransactionState, SupervisorError> {
        match self {
            TransactionState::RollingBack => Ok(TransactionState::Unknown),
            _ => Err(SupervisorError::IllegalTransactionTransition {
                from: self,
                to: TransactionState::Unknown,
            }),
        }
    }

    /// Rollback failed: RollingBack -> FailedAborted.
    pub fn rollback_failed(self) -> Result<TransactionState, SupervisorError> {
        match self {
            TransactionState::RollingBack => Ok(TransactionState::FailedAborted),
            _ => Err(SupervisorError::IllegalTransactionTransition {
                from: self,
                to: TransactionState::FailedAborted,
            }),
        }
    }

    /// Reconnect certainty clear: any in-flight/uncertain transaction becomes
    /// `Unknown` (there is no native proof in this deterministic model); a
    /// clean `None` stays `None`.
    pub fn reconnect_clear(self) -> TransactionState {
        match self {
            TransactionState::None => TransactionState::None,
            _ => TransactionState::Unknown,
        }
    }
}
