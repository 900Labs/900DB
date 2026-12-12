//! Defaults and generation triggers: new/connected sessions are read-only;
//! write-enabled is opt-in only; generation increments on each defined trigger
//! (connect, reconnect, credential change, target change) and on
//! connect-failed / degrade.

use db900db_core::{
    Generation, OperationKind, OperationLane, Session, SessionId, SessionMode, SessionState,
    Supervisor, SupervisorError,
};

#[test]
fn new_and_connected_sessions_default_to_read_only() {
    let mut sup = Supervisor::new();
    let s = sup.create_session();
    assert_eq!(sup.session_mode(s), Some(SessionMode::ReadOnly));
    sup.begin_connect(s).unwrap();
    assert_eq!(sup.session_mode(s), Some(SessionMode::ReadOnly));
    sup.connect_succeeded(s).unwrap();
    assert_eq!(sup.session_state(s), Some(SessionState::Connected));
    assert_eq!(sup.session_mode(s), Some(SessionMode::ReadOnly));
    // Write-enabled is opt-in only.
    sup.enable_write(s).unwrap();
    assert_eq!(sup.session_mode(s), Some(SessionMode::WriteEnabled));
    // Reasserting read-only drops back.
    sup.disable_write(s).unwrap();
    assert_eq!(sup.session_mode(s), Some(SessionMode::ReadOnly));
}

#[test]
fn generation_increments_on_each_defined_trigger() {
    let mut s = Session::new(SessionId::synthetic(7));
    assert_eq!(s.generation(), Generation::ZERO);

    // 1) connect
    s.begin_connect().unwrap();
    assert_eq!(s.generation().as_u64(), 1);
    s.connect_succeeded().unwrap();

    // 2) credential change
    let g = s.generation();
    s.note_credential_change().unwrap();
    assert_eq!(s.generation().as_u64(), g.as_u64() + 1);

    // 3) target change
    let g = s.generation();
    s.note_target_change().unwrap();
    assert_eq!(s.generation().as_u64(), g.as_u64() + 1);

    // 4) reconnect (Connected -> Connecting) bumps generation
    let g = s.generation();
    s.begin_connect().unwrap();
    assert_eq!(s.generation().as_u64(), g.as_u64() + 1);
}

#[test]
fn connect_failed_and_degrade_each_bump_generation() {
    let mut s = Session::new(SessionId::synthetic(8));

    // connect_failed bumps.
    s.begin_connect().unwrap();
    let g = s.generation();
    s.connect_failed().unwrap();
    assert_eq!(s.generation().as_u64(), g.as_u64() + 1);
    assert_eq!(s.state(), SessionState::Disconnected);

    // degrade bumps.
    s.begin_connect().unwrap();
    s.connect_succeeded().unwrap();
    let g = s.generation();
    s.degrade().unwrap();
    assert_eq!(s.generation().as_u64(), g.as_u64() + 1);
    assert_eq!(s.state(), SessionState::Degraded);
}

#[test]
fn supervisor_mints_distinct_opaque_ids() {
    let mut sup = Supervisor::new();
    let a = sup.create_session();
    let b = sup.create_session();
    assert_ne!(a, b);
    assert_ne!(format!("{a:?}"), format!("{b:?}"));
}

#[test]
fn readonly_session_rejects_write_and_ddl_kind() {
    let mut sup = Supervisor::new();
    let s = sup.create_session();
    sup.begin_connect(s).unwrap();
    sup.connect_succeeded(s).unwrap();
    assert_eq!(sup.session_mode(s), Some(SessionMode::ReadOnly));

    let err = sup
        .start_operation(s, OperationLane::Interactive, OperationKind::Write)
        .unwrap_err();
    assert_eq!(
        err,
        SupervisorError::WriteDisabled {
            kind: OperationKind::Write
        }
    );

    let err = sup
        .start_operation(s, OperationLane::Interactive, OperationKind::Ddl)
        .unwrap_err();
    assert_eq!(
        err,
        SupervisorError::WriteDisabled {
            kind: OperationKind::Ddl
        }
    );

    let (op, _) = sup
        .start_operation(s, OperationLane::Interactive, OperationKind::Read)
        .unwrap();
    assert_eq!(sup.operation_kind(op), Some(OperationKind::Read));
}

#[test]
fn write_enabled_session_allows_write_kind() {
    let mut sup = Supervisor::new();
    let s = sup.create_session();
    sup.begin_connect(s).unwrap();
    sup.connect_succeeded(s).unwrap();
    sup.enable_write(s).unwrap();
    let (op, _) = sup
        .start_operation(s, OperationLane::Interactive, OperationKind::Write)
        .unwrap();
    assert_eq!(sup.operation_kind(op), Some(OperationKind::Write));
}

#[test]
fn reconnect_reasserts_readonly_and_rejects_write_kind() {
    let mut sup = Supervisor::new();
    let s = sup.create_session();
    sup.begin_connect(s).unwrap();
    sup.connect_succeeded(s).unwrap();
    sup.enable_write(s).unwrap();
    assert_eq!(sup.session_mode(s), Some(SessionMode::WriteEnabled));
    sup.reconnect(s).unwrap();
    sup.connect_succeeded(s).unwrap();
    assert_eq!(sup.session_mode(s), Some(SessionMode::ReadOnly));
    let err = sup
        .start_operation(s, OperationLane::Interactive, OperationKind::Write)
        .unwrap_err();
    assert_eq!(
        err,
        SupervisorError::WriteDisabled {
            kind: OperationKind::Write
        }
    );
}
