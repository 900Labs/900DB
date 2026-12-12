//! Reconnect non-replay: reconnect is explicit; it creates a NEW generation,
//! invalidates old non-terminal operations as Unknown, clears transaction
//! certainty to Unknown, reasserts read-only, and NEVER runs the previous
//! request. Terminal operations stay immutable across reconnect.

mod common;

use db900db_connectors::DEFAULT_LIMITS;
use db900db_core::{
    ApplyOutcome, OperationEvent, OperationKind, OperationLane::Interactive, OperationState,
    Sequence, SessionMode, SessionState, Supervisor, TransactionState,
};

#[test]
fn reconnect_new_generation_unknown_tx_readonly_no_replay() {
    let mut sup = Supervisor::with_cap_and_limits(4, DEFAULT_LIMITS);
    let s = common::connected(&mut sup);
    let gen_before = sup.session_generation(s).unwrap();

    // Opt into write, start a pending op, and open a transaction.
    sup.enable_write(s).unwrap();
    assert_eq!(sup.session_mode(s), Some(SessionMode::WriteEnabled));
    let (op, _) = sup
        .start_operation(s, Interactive, OperationKind::Read)
        .unwrap();
    assert_eq!(sup.operation_state(op), Some(OperationState::Running));
    sup.begin_transaction(s).unwrap();
    sup.transaction_began(s).unwrap();
    assert_eq!(sup.transaction_state(s), TransactionState::Active);

    let new_gen = sup.reconnect(s).unwrap();
    assert!(new_gen > gen_before); // new generation
    assert_eq!(sup.session_state(s), Some(SessionState::Connecting)); // reconnect enters connecting
    assert_eq!(sup.session_mode(s), Some(SessionMode::ReadOnly)); // read-only reasserted
    assert_eq!(sup.operation_state(op), Some(OperationState::Unknown)); // pending op invalidated, not replayed
    assert_eq!(sup.transaction_state(s), TransactionState::Unknown); // certainty cleared
    assert_eq!(sup.replays_attempted(), 0); // never replayed
    assert_eq!(sup.operation_submit_count(op), Some(1)); // submitted exactly once
}

#[test]
fn reconnect_does_not_replay_pending_request() {
    let mut sup = Supervisor::with_cap_and_limits(4, DEFAULT_LIMITS);
    let s = common::connected(&mut sup);
    let (op, gen) = sup
        .start_operation(s, Interactive, OperationKind::Read)
        .unwrap();

    sup.reconnect(s).unwrap();

    // The pending op was invalidated, not re-run.
    assert_eq!(sup.operation_state(op), Some(OperationState::Unknown));
    assert_eq!(sup.replays_attempted(), 0);
    assert_eq!(sup.operation_submit_count(op), Some(1));

    // A stale event for the old-generation op is dropped, not applied/replayed.
    let ev = OperationEvent::advance(
        s,
        op,
        gen,
        Sequence::synthetic(1),
        OperationState::Completed,
    );
    let out = sup.apply_event(ev).unwrap();
    assert!(matches!(out, ApplyOutcome::Dropped(_)));
    assert_eq!(sup.operation_state(op), Some(OperationState::Unknown));
}

#[test]
fn reconnect_keeps_terminal_operations_immutable() {
    let mut sup = Supervisor::with_cap_and_limits(4, DEFAULT_LIMITS);
    let s = common::connected(&mut sup);
    let (completed, _) = sup
        .start_operation(s, Interactive, OperationKind::Read)
        .unwrap();
    sup.complete(completed).unwrap();

    sup.reconnect(s).unwrap();

    // A terminal op is NOT invalidated; it stays Completed (immutable).
    assert_eq!(
        sup.operation_state(completed),
        Some(OperationState::Completed)
    );
    // A clean (None) transaction stays None across reconnect.
    assert_eq!(sup.transaction_state(s), TransactionState::None);
}
