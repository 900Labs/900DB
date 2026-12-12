//! Session / Operation / Transaction state machines: every legal transition
//! succeeds; every illegal transition returns an error (never a silent
//! overwrite); terminal operations are immutable.

use db900db_core::{
    Generation, Operation, OperationId, OperationKind, OperationLane, OperationState, Session,
    SessionId, SessionMode, SessionState, SupervisorError, TerminalState, TransactionState,
};

fn new_session(n: u128) -> Session {
    Session::new(SessionId::synthetic(n))
}

fn new_op() -> Operation {
    Operation::new(
        OperationId::synthetic(1),
        SessionId::synthetic(1),
        Generation::ZERO,
        OperationLane::Interactive,
        OperationKind::Read,
    )
}

fn drive(op: &mut Operation, path: &[OperationState]) {
    for &target in path {
        op.apply_transition(target).expect("legal drive step");
    }
}

// -------------------------------------------------------------------------
// Session
// -------------------------------------------------------------------------

#[test]
fn session_legal_lifecycle() {
    let mut s = new_session(1);
    assert_eq!(s.state(), SessionState::Disconnected);
    assert_eq!(s.generation(), Generation::ZERO);
    assert_eq!(s.mode(), SessionMode::ReadOnly);

    s.begin_connect().unwrap();
    assert_eq!(s.state(), SessionState::Connecting);
    assert_eq!(s.generation().as_u64(), 1);

    s.connect_succeeded().unwrap();
    assert_eq!(s.state(), SessionState::Connected);
    assert_eq!(s.mode(), SessionMode::ReadOnly); // read-only default on connect

    s.degrade().unwrap();
    assert_eq!(s.state(), SessionState::Degraded);
    assert_eq!(s.generation().as_u64(), 2);

    s.begin_close().unwrap();
    assert_eq!(s.state(), SessionState::Closing);
    s.closed().unwrap();
    assert_eq!(s.state(), SessionState::Disconnected);
}

#[test]
fn session_connect_failure_returns_disconnected_with_new_generation() {
    let mut s = new_session(2);
    s.begin_connect().unwrap();
    let g = s.generation();
    s.connect_failed().unwrap();
    assert_eq!(s.state(), SessionState::Disconnected);
    assert_eq!(s.generation().as_u64(), g.as_u64() + 1);
}

#[test]
fn session_reconnect_from_connected_bumps_generation() {
    let mut s = new_session(3);
    s.begin_connect().unwrap();
    s.connect_succeeded().unwrap();
    let g = s.generation();
    s.begin_connect().unwrap(); // reconnect
    assert_eq!(s.state(), SessionState::Connecting);
    assert!(s.generation() > g);
}

#[test]
fn session_illegal_transitions_error_not_silent() {
    let mut s = new_session(4);
    // From Disconnected, these are all illegal.
    assert!(s.connect_succeeded().is_err());
    assert!(s.connect_failed().is_err());
    assert!(s.closed().is_err());
    assert!(s.enable_write().is_err());
    assert!(s.disable_write().is_err());
    assert!(s.degrade().is_err());
    assert!(s.note_credential_change().is_err());
    assert!(s.note_target_change().is_err());

    s.begin_connect().unwrap();
    // From Connecting.
    assert!(s.begin_connect().is_err());
    assert!(s.degrade().is_err());
    assert!(s.enable_write().is_err());
    assert!(s.closed().is_err());

    s.connect_succeeded().unwrap();
    // begin_connect from Connected is legal (reconnect); connect_failed is not.
    assert!(s.connect_failed().is_err());

    s.begin_close().unwrap();
    // From Closing.
    assert!(s.begin_close().is_err());
    assert!(s.connect_succeeded().is_err());
    assert!(s.degrade().is_err());
}

// -------------------------------------------------------------------------
// Operation
// -------------------------------------------------------------------------

#[test]
fn operation_legal_terminal_paths() {
    // happy path -> Completed
    let mut op = new_op();
    drive(
        &mut op,
        &[OperationState::Accepted, OperationState::Running],
    );
    op.apply_transition(OperationState::Completed).unwrap();
    assert_eq!(op.state(), OperationState::Completed);

    // -> Failed (from the execution path)
    let mut op = new_op();
    drive(
        &mut op,
        &[OperationState::Accepted, OperationState::Running],
    );
    op.apply_transition(OperationState::Failed).unwrap();

    // pre-run failure / cancel arcs
    let mut op = new_op();
    op.apply_transition(OperationState::Failed).unwrap(); // Created -> Failed
    let mut op = new_op();
    drive(&mut op, &[OperationState::Accepted]);
    op.apply_transition(OperationState::CancelRequested)
        .unwrap(); // Accepted -> CancelRequested
    op.apply_transition(OperationState::Canceled).unwrap();
}

#[test]
fn operation_cancel_requested_reaches_three_honest_terminals() {
    for terminal in [
        OperationState::Canceled,
        OperationState::Completed,
        OperationState::Unknown,
    ] {
        let mut op = new_op();
        drive(
            &mut op,
            &[
                OperationState::Accepted,
                OperationState::Running,
                OperationState::CancelRequested,
            ],
        );
        op.apply_transition(terminal).unwrap();
        assert_eq!(op.state(), terminal);
    }
}

#[test]
fn operation_invalidation_to_unknown_from_each_non_terminal() {
    for path in [
        vec![],
        vec![OperationState::Accepted],
        vec![OperationState::Accepted, OperationState::Running],
        vec![
            OperationState::Accepted,
            OperationState::Running,
            OperationState::CancelRequested,
        ],
    ] {
        let mut op = new_op();
        drive(&mut op, &path);
        op.apply_transition(OperationState::Unknown).unwrap();
        assert_eq!(op.state(), OperationState::Unknown);
    }
}

#[test]
fn operation_illegal_transitions_error_not_silent() {
    // Running -> Canceled is illegal (must go through CancelRequested).
    let mut op = new_op();
    drive(
        &mut op,
        &[OperationState::Accepted, OperationState::Running],
    );
    let err = op.apply_transition(OperationState::Canceled).unwrap_err();
    assert!(matches!(
        err,
        SupervisorError::IllegalOperationTransition {
            from: OperationState::Running,
            to: OperationState::Canceled,
        }
    ));

    // CancelRequested -> Failed is illegal (failed not reachable from cancel-requested).
    let mut op = new_op();
    drive(
        &mut op,
        &[
            OperationState::Accepted,
            OperationState::Running,
            OperationState::CancelRequested,
        ],
    );
    assert!(op.apply_transition(OperationState::Failed).is_err());

    // Created -> Canceled illegal (cancel only from Accepted/Running).
    let mut op = new_op();
    assert!(op.apply_transition(OperationState::Canceled).is_err());
}

#[test]
fn operation_terminal_is_immutable() {
    let mut op = new_op();
    drive(
        &mut op,
        &[
            OperationState::Accepted,
            OperationState::Running,
            OperationState::Completed,
        ],
    );
    for target in [
        OperationState::Accepted,
        OperationState::Running,
        OperationState::Failed,
        OperationState::Canceled,
        OperationState::Unknown,
        OperationState::Completed,
    ] {
        let err = op.apply_transition(target).unwrap_err();
        assert!(
            matches!(
                err,
                SupervisorError::AlreadyTerminal(OperationState::Completed)
            ),
            "terminal transition to {target:?} must be rejected"
        );
    }
    assert_eq!(op.state(), OperationState::Completed);
}

#[test]
fn terminal_state_maps_round_trip() {
    use OperationState as S;
    for (s, t) in [
        (S::Completed, TerminalState::Completed),
        (S::Failed, TerminalState::Failed),
        (S::Canceled, TerminalState::Canceled),
        (S::Unknown, TerminalState::Unknown),
    ] {
        assert!(s.is_terminal());
        assert_eq!(s.terminal(), Some(t));
        assert_eq!(S::from(t), s);
    }
    for non_terminal in [S::Created, S::Accepted, S::Running, S::CancelRequested] {
        assert!(!non_terminal.is_terminal());
        assert_eq!(non_terminal.terminal(), None);
    }
}

// -------------------------------------------------------------------------
// Transaction
// -------------------------------------------------------------------------

#[test]
fn transaction_legal_commit_and_rollback_paths() {
    use TransactionState as T;
    assert_eq!(T::default(), T::None);

    // commit path
    let s = T::None.begin().unwrap();
    assert_eq!(s, T::Beginning);
    let s = s.began().unwrap();
    assert_eq!(s, T::Active);
    let s = s.commit().unwrap();
    assert_eq!(s, T::Committing);
    assert_eq!(s.committed().unwrap(), T::None);

    // rollback path
    assert_eq!(
        T::None
            .begin()
            .unwrap()
            .began()
            .unwrap()
            .rollback()
            .unwrap()
            .rolled_back()
            .unwrap(),
        T::None
    );

    // abort then rollback recovery
    let s = T::None.begin().unwrap().began().unwrap().abort().unwrap();
    assert_eq!(s, T::FailedAborted);
    let s = s.rollback().unwrap();
    assert_eq!(s, T::RollingBack);
    assert_eq!(s.rolled_back().unwrap(), T::None);
}

#[test]
fn transaction_unknown_and_quarantine_semantics() {
    use TransactionState as T;
    // lost connection mid-flight -> Unknown (never infer rollback)
    assert_eq!(
        T::None.begin().unwrap().began().unwrap().lost().unwrap(),
        T::Unknown
    );
    assert_eq!(
        T::None
            .begin()
            .unwrap()
            .began()
            .unwrap()
            .commit()
            .unwrap()
            .commit_unknown()
            .unwrap(),
        T::Unknown
    );

    // beginning from a non-None / quarantined state is illegal
    assert!(T::Active.begin().is_err());
    assert!(T::Unknown.begin().is_err());
    assert!(T::FailedAborted.begin().is_err());
    assert!(T::Committing.begin().is_err());

    // reconnect certainty clear
    assert_eq!(T::None.reconnect_clear(), T::None);
    assert_eq!(T::Active.reconnect_clear(), T::Unknown);
    assert_eq!(T::Committing.reconnect_clear(), T::Unknown);
    assert_eq!(T::FailedAborted.reconnect_clear(), T::Unknown);
}

#[test]
fn transaction_illegal_transitions_error() {
    use TransactionState as T;
    assert!(T::None.commit().is_err());
    assert!(T::None.rollback().is_err());
    assert!(T::None.abort().is_err());
    assert!(T::None.committed().is_err());
    assert!(T::None.lost().is_err());
    // Active cannot begin again (a tx is already in flight).
    assert!(T::Active.begin().is_err());
    // Active cannot go back to Beginning directly.
    assert!(T::Active.began().is_err());
    // None cannot commit_unknown.
    assert!(T::None.commit_unknown().is_err());
}
