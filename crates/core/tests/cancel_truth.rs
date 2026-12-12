//! Cancellation truth: cancel yields "cancel requested" (not "canceled"); the
//! terminal after cancel-requested is exactly one of {canceled, completed,
//! failed, unknown}; and a client timer expiring does NOT prove cancellation.

mod common;

use db900db_connectors::DEFAULT_LIMITS;
use db900db_core::{
    OperationKind, OperationLane::Interactive, OperationState, Supervisor, SupervisorError,
    TerminalState,
};

#[test]
fn cancel_is_requested_then_four_honest_terminals() {
    let mut sup = Supervisor::with_cap_and_limits(4, DEFAULT_LIMITS);
    let s = common::connected(&mut sup);
    let gen = sup.session_generation(s).unwrap();

    // 1) canceled
    let op = sup
        .start_operation(s, Interactive, OperationKind::Read)
        .unwrap()
        .0;
    let req = sup.cancel(s, op, gen).unwrap();
    assert_eq!(req.visible_label(), "cancel requested");
    assert_eq!(req.generation, gen);
    assert_eq!(
        sup.operation_state(op),
        Some(OperationState::CancelRequested)
    );
    sup.resolve_cancel(op, TerminalState::Canceled).unwrap();
    assert_eq!(sup.operation_state(op), Some(OperationState::Canceled));

    // 2) completed (the op finished despite the cancel request)
    let op = sup
        .start_operation(s, Interactive, OperationKind::Read)
        .unwrap()
        .0;
    sup.cancel(s, op, gen).unwrap();
    sup.resolve_cancel(op, TerminalState::Completed).unwrap();
    assert_eq!(sup.operation_state(op), Some(OperationState::Completed));

    // 3) unknown (honest gap after cancel-requested)
    let op = sup
        .start_operation(s, Interactive, OperationKind::Read)
        .unwrap()
        .0;
    sup.cancel(s, op, gen).unwrap();
    sup.resolve_cancel(op, TerminalState::Unknown).unwrap();
    assert_eq!(sup.operation_state(op), Some(OperationState::Unknown));

    // 4) failed arises from the Running path, not from cancel-requested
    let op = sup
        .start_operation(s, Interactive, OperationKind::Read)
        .unwrap()
        .0;
    sup.fail(op).unwrap();
    assert_eq!(sup.operation_state(op), Some(OperationState::Failed));
}

#[test]
fn timer_expiring_never_yields_canceled() {
    let mut sup = Supervisor::with_cap_and_limits(4, DEFAULT_LIMITS);
    let s = common::connected(&mut sup);
    let gen = sup.session_generation(s).unwrap();
    let op = sup
        .start_operation(s, Interactive, OperationKind::Read)
        .unwrap()
        .0;

    // A client timer expiring on a running op does NOT change state to Canceled.
    let observed = sup.timer_expired(op).unwrap();
    assert_eq!(observed, OperationState::Running);
    assert_ne!(observed, OperationState::Canceled);
    assert_eq!(sup.operation_state(op), Some(OperationState::Running)); // unchanged

    // After cancel-requested, a timer expiring still does NOT yield Canceled.
    sup.cancel(s, op, gen).unwrap();
    let observed = sup.timer_expired(op).unwrap();
    assert_eq!(observed, OperationState::CancelRequested);
    assert_ne!(observed, OperationState::Canceled);

    // Only an explicit adapter confirmation (Canceled) yields Canceled.
    sup.resolve_cancel(op, TerminalState::Canceled).unwrap();
    assert_eq!(sup.operation_state(op), Some(OperationState::Canceled));

    // A pure timer path without any cancel never reaches Canceled either.
    let op = sup
        .start_operation(s, Interactive, OperationKind::Read)
        .unwrap()
        .0;
    for _ in 0..3 {
        assert_ne!(sup.timer_expired(op).unwrap(), OperationState::Canceled);
    }
    assert_eq!(sup.operation_state(op), Some(OperationState::Running));
}

#[test]
fn cancel_rejects_stale_generation_terminal_and_illegal_resolution() {
    let mut sup = Supervisor::with_cap_and_limits(4, DEFAULT_LIMITS);
    let s = common::connected(&mut sup);
    let gen = sup.session_generation(s).unwrap();
    let op = sup
        .start_operation(s, Interactive, OperationKind::Read)
        .unwrap()
        .0;

    // Stale generation (cancel must target the exact operation/generation).
    let stale = gen.succ();
    let err = sup.cancel(s, op, stale).unwrap_err();
    assert!(matches!(
        err,
        SupervisorError::StaleCancel {
            requested_generation,
            current_generation,
            ..
        } if requested_generation == stale && current_generation == gen
    ));

    // A terminal op cannot be canceled.
    sup.complete(op).unwrap();
    assert!(sup.cancel(s, op, gen).is_err());

    // Failed is NOT reachable from cancel-requested (resolve to Failed errors).
    let op = sup
        .start_operation(s, Interactive, OperationKind::Read)
        .unwrap()
        .0;
    sup.cancel(s, op, gen).unwrap();
    assert!(sup.resolve_cancel(op, TerminalState::Failed).is_err());
    assert_eq!(
        sup.operation_state(op),
        Some(OperationState::CancelRequested)
    );
}

#[test]
fn cancel_unknown_operation_errors() {
    let mut sup = Supervisor::with_cap_and_limits(4, DEFAULT_LIMITS);
    let s = common::connected(&mut sup);
    let gen = sup.session_generation(s).unwrap();
    let ghost = db900db_core::OperationId::synthetic(404);
    assert!(matches!(
        sup.cancel(s, ghost, gen),
        Err(SupervisorError::UnknownOperation(_))
    ));
}
