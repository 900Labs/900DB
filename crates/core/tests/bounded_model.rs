//! Bounded concurrency / batch model: global cap `min(4, logical_cpus)` (>= 1),
//! per-session one interactive + one metadata lane, bounded batch channel of
//! capacity 2 with REJECT-on-full backpressure, and M0-04 limit enforcement at
//! batch acceptance.

mod common;

use db900db_connectors::{DbValue, Envelope, ErrorCategory, Row, DEFAULT_LIMITS};
use db900db_core::{
    OperationKind,
    OperationLane::{Interactive, Metadata},
    Supervisor, SupervisorError,
};

fn txt(n: usize) -> DbValue {
    DbValue::Text("x".repeat(n))
}

fn batch(rows: Vec<Row>) -> Envelope {
    Envelope { rows }
}

fn assert_resource_limit(err: &SupervisorError) {
    match err {
        SupervisorError::Contract(e) => assert_eq!(e.category, ErrorCategory::ResourceLimit),
        other => panic!("expected Contract(ResourceLimit), got {other:?}"),
    }
}

#[test]
fn runtime_global_cap_is_min_four_logical_cpus_floor_one() {
    let sup = Supervisor::new();
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    assert_eq!(sup.global_cap(), cpus.clamp(1, 4));
    assert!(sup.global_cap() >= 1);
}

#[test]
fn global_concurrency_cap_enforced_and_released() {
    let mut sup = Supervisor::with_cap_and_limits(2, DEFAULT_LIMITS);
    let a = common::connected(&mut sup);
    let b = common::connected(&mut sup);
    let c = common::connected(&mut sup);
    assert_eq!(sup.global_cap(), 2);

    let (op_a, _) = sup
        .start_operation(a, Interactive, OperationKind::Read)
        .unwrap();
    assert_eq!(sup.budget_in_use(), 1);
    let (op_b, _) = sup
        .start_operation(b, Interactive, OperationKind::Read)
        .unwrap();
    assert_eq!(sup.budget_in_use(), 2);

    // Global budget full -> rejected.
    let err = sup
        .start_operation(c, Interactive, OperationKind::Read)
        .unwrap_err();
    assert!(matches!(
        err,
        SupervisorError::ConcurrencyExhausted { cap: 2, in_use: 2 }
    ));

    // Completing one releases a slot.
    sup.complete(op_a).unwrap();
    assert_eq!(sup.budget_in_use(), 1);
    sup.start_operation(c, Interactive, OperationKind::Read)
        .unwrap();
    assert_eq!(sup.budget_in_use(), 2);

    // op_b still running; completing it releases too.
    sup.complete(op_b).unwrap();
    assert_eq!(sup.budget_in_use(), 1);
}

#[test]
fn per_session_one_interactive_plus_one_metadata_lane() {
    let mut sup = Supervisor::with_cap_and_limits(8, DEFAULT_LIMITS);
    let s = common::connected(&mut sup);

    sup.start_operation(s, Interactive, OperationKind::Read)
        .unwrap();
    // A second non-terminal interactive op in the same session is rejected.
    let err = sup
        .start_operation(s, Interactive, OperationKind::Read)
        .unwrap_err();
    assert!(matches!(
        err,
        SupervisorError::LaneBusy { lane: Interactive }
    ));

    // The metadata lane is independent and allowed (one op).
    let (meta, _) = sup
        .start_operation(s, Metadata, OperationKind::Read)
        .unwrap();
    // A second metadata op is rejected.
    let err = sup
        .start_operation(s, Metadata, OperationKind::Read)
        .unwrap_err();
    assert!(matches!(err, SupervisorError::LaneBusy { lane: Metadata }));

    // Completing the interactive op frees that lane.
    sup.complete(meta).unwrap();
}

#[test]
fn operation_requires_connected_session() {
    let mut sup = Supervisor::with_cap_and_limits(4, DEFAULT_LIMITS);
    let s = sup.create_session(); // Disconnected
    assert!(matches!(
        sup.start_operation(s, Interactive, OperationKind::Read),
        Err(SupervisorError::NotConnected(_))
    ));
}

#[test]
fn channel_backpressure_at_capacity_two() {
    let mut sup = Supervisor::with_cap_and_limits(4, DEFAULT_LIMITS);
    let s = common::connected(&mut sup);
    let (op, _) = sup
        .start_operation(s, Interactive, OperationKind::Read)
        .unwrap();

    let small = batch(vec![Row {
        values: vec![DbValue::Null],
    }]);

    sup.push_batch(s, op, small.clone()).unwrap();
    assert_eq!(sup.channel_len(op), Some(1));
    sup.push_batch(s, op, small.clone()).unwrap();
    assert_eq!(sup.channel_len(op), Some(2));

    // Third batch: channel full -> rejected. Capacity can NEVER be exceeded.
    let err = sup.push_batch(s, op, small).unwrap_err();
    assert!(matches!(err, SupervisorError::ChannelFull { capacity: 2 }));
    assert_eq!(sup.channel_len(op), Some(2));

    // Consumer pops FIFO, freeing capacity.
    assert!(sup.pop_batch(op).is_some());
    assert_eq!(sup.channel_len(op), Some(1));
    sup.push_batch(
        s,
        op,
        batch(vec![Row {
            values: vec![DbValue::Null],
        }]),
    )
    .unwrap();
    assert_eq!(sup.channel_len(op), Some(2));
}

#[test]
fn m0_04_limits_enforced_at_batch_acceptance() {
    let mut sup = Supervisor::with_cap_and_limits(4, DEFAULT_LIMITS);
    let s = common::connected(&mut sup);
    let (op, _) = sup
        .start_operation(s, Interactive, OperationKind::Read)
        .unwrap();

    // Rows: 201 > absolute 200.
    let over_rows = batch(
        (0..201)
            .map(|_| Row {
                values: vec![DbValue::Null],
            })
            .collect(),
    );
    assert_resource_limit(&sup.push_batch(s, op, over_rows).unwrap_err());
    assert_eq!(sup.channel_len(op), Some(0)); // not accepted

    // Bytes: 200 rows of a ~4 KiB text cell exceed the 512 KiB batch ceiling,
    // while each cell stays under the 64 KiB cell-string ceiling.
    let over_bytes = batch(
        (0..200)
            .map(|_| Row {
                values: vec![txt(4000)],
            })
            .collect(),
    );
    assert_resource_limit(&sup.push_batch(s, op, over_bytes).unwrap_err());

    // Cell string: a single Text cell over the 64 KiB ceiling.
    let over_cell = batch(vec![Row {
        values: vec![txt(DEFAULT_LIMITS.cell_string_max + 1)],
    }]);
    assert_resource_limit(&sup.push_batch(s, op, over_cell).unwrap_err());

    // A valid small batch IS accepted.
    sup.push_batch(
        s,
        op,
        batch(vec![Row {
            values: vec![DbValue::Null],
        }]),
    )
    .unwrap();
    assert_eq!(sup.channel_len(op), Some(1));
}
