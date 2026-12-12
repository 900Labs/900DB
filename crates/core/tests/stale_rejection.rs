//! Stale-event rejection: an event with a wrong generation, or a duplicate /
//! non-monotonic sequence, is DROPPED and COUNTED, and must not mutate
//! operation state. Unknown operations, session mismatches, and late events on
//! terminal operations are likewise dropped + counted.

mod common;

use db900db_connectors::DEFAULT_LIMITS;
use db900db_core::{
    ApplyOutcome, DropReason, OperationEvent, OperationId, OperationKind,
    OperationLane::Interactive, OperationState, Sequence, Supervisor,
};

#[test]
fn stale_generation_event_dropped_and_counted_no_mutation() {
    let mut sup = Supervisor::with_cap_and_limits(4, DEFAULT_LIMITS);
    let s = common::connected(&mut sup);
    let gen = sup.session_generation(s).unwrap();
    let op = sup
        .start_operation(s, Interactive, OperationKind::Read)
        .unwrap()
        .0;
    assert_eq!(sup.operation_state(op), Some(OperationState::Running));

    let ev = OperationEvent::advance(
        s,
        op,
        gen.succ(),
        Sequence::synthetic(1),
        OperationState::Completed,
    );
    assert_eq!(
        sup.apply_event(ev).unwrap(),
        ApplyOutcome::Dropped(DropReason::StaleGeneration)
    );
    assert_eq!(sup.violations().stale_generation, 1);
    assert_eq!(sup.violations().total(), 1);
    // State must NOT have mutated.
    assert_eq!(sup.operation_state(op), Some(OperationState::Running));
}

#[test]
fn duplicate_and_non_monotonic_sequence_dropped_and_counted() {
    let mut sup = Supervisor::with_cap_and_limits(4, DEFAULT_LIMITS);
    let s = common::connected(&mut sup);
    let gen = sup.session_generation(s).unwrap();
    let op = sup
        .start_operation(s, Interactive, OperationKind::Read)
        .unwrap()
        .0;

    // Valid first event: Running -> CancelRequested, sequence 2.
    let ev = OperationEvent::advance(
        s,
        op,
        gen,
        Sequence::synthetic(2),
        OperationState::CancelRequested,
    );
    assert_eq!(sup.apply_event(ev).unwrap(), ApplyOutcome::Applied);
    assert_eq!(
        sup.operation_state(op),
        Some(OperationState::CancelRequested)
    );

    // Duplicate sequence 2 -> dropped.
    let ev = OperationEvent::advance(
        s,
        op,
        gen,
        Sequence::synthetic(2),
        OperationState::Completed,
    );
    assert_eq!(
        sup.apply_event(ev).unwrap(),
        ApplyOutcome::Dropped(DropReason::StaleSequence)
    );
    // Non-monotonic sequence 1 (< 2) -> dropped.
    let ev = OperationEvent::advance(
        s,
        op,
        gen,
        Sequence::synthetic(1),
        OperationState::Completed,
    );
    assert_eq!(
        sup.apply_event(ev).unwrap(),
        ApplyOutcome::Dropped(DropReason::StaleSequence)
    );

    assert_eq!(sup.violations().stale_sequence, 2);
    // The drops must not have mutated state.
    assert_eq!(
        sup.operation_state(op),
        Some(OperationState::CancelRequested)
    );
}

#[test]
fn unknown_operation_session_mismatch_and_terminal_late_dropped() {
    let mut sup = Supervisor::with_cap_and_limits(4, DEFAULT_LIMITS);
    let s = common::connected(&mut sup);
    let gen = sup.session_generation(s).unwrap();
    let op = sup
        .start_operation(s, Interactive, OperationKind::Read)
        .unwrap()
        .0;

    // Unknown operation id.
    let ghost = OperationEvent::advance(
        s,
        OperationId::synthetic(999),
        gen,
        Sequence::synthetic(1),
        OperationState::Completed,
    );
    assert_eq!(
        sup.apply_event(ghost).unwrap(),
        ApplyOutcome::Dropped(DropReason::UnknownOperation)
    );
    assert_eq!(sup.violations().unknown_operation, 1);

    // Session mismatch (event names a different session for this operation).
    let other = sup.create_session();
    let ev = OperationEvent::advance(
        other,
        op,
        gen,
        Sequence::synthetic(1),
        OperationState::Completed,
    );
    assert_eq!(
        sup.apply_event(ev).unwrap(),
        ApplyOutcome::Dropped(DropReason::SessionMismatch)
    );
    assert_eq!(sup.violations().session_mismatch, 1);

    // Terminal op: a late event is dropped, never applied.
    sup.complete(op).unwrap();
    let ev = OperationEvent::advance(
        s,
        op,
        gen,
        Sequence::synthetic(5),
        OperationState::Completed,
    );
    assert_eq!(
        sup.apply_event(ev).unwrap(),
        ApplyOutcome::Dropped(DropReason::TerminalLate)
    );
    assert_eq!(sup.violations().terminal_late, 1);
    assert_eq!(sup.operation_state(op), Some(OperationState::Completed));
}

#[test]
fn valid_event_applies_and_mutates() {
    let mut sup = Supervisor::with_cap_and_limits(4, DEFAULT_LIMITS);
    let s = common::connected(&mut sup);
    let gen = sup.session_generation(s).unwrap();
    let op = sup
        .start_operation(s, Interactive, OperationKind::Read)
        .unwrap()
        .0;
    let ev = OperationEvent::advance(
        s,
        op,
        gen,
        Sequence::synthetic(1),
        OperationState::Completed,
    );
    assert_eq!(sup.apply_event(ev).unwrap(), ApplyOutcome::Applied);
    assert_eq!(sup.operation_state(op), Some(OperationState::Completed));
    assert_eq!(sup.violations().total(), 0);
}
