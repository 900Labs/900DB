//! Shared helpers for the deterministic supervisor tests.
//!
//! Synthetic values only; no real I/O, no timing.

#![allow(dead_code)]

use db900db_core::{SessionId, SessionState, Supervisor};

/// Create a session and drive it to the Connected (read-only) state.
pub fn connected(sup: &mut Supervisor) -> SessionId {
    let id = sup.create_session();
    sup.begin_connect(id).expect("begin_connect");
    sup.connect_succeeded(id).expect("connect_succeeded");
    assert_eq!(sup.session_state(id), Some(SessionState::Connected));
    id
}
