//! 900DB core boundary: operation/session/transaction supervisor.
//!
//! Owns operation/session/transaction state and the deterministic supervisor
//! that produces and consumes the M0-04 connector contract ([`WIRE_VERSION`],
//! [`Envelope`], [`Limits`], [`ContractError`]). Dependency direction
//! (engineering/system-architecture.md): core depends on the abstract adapter
//! boundary in `db900db-connectors`; it never contains presentation or
//! engine-specific SQL, and the renderer cannot reach this crate.
//!
//! As of M0-05 this crate implements the deterministic, synchronous
//! supervisor: opaque CSPRNG IDs + generations, validated Session/Operation/Transaction
//! state machines, bounded concurrency/batch model with backpressure,
//! cancellation-truth semantics, stale-event rejection (drop + count), and
//! reconnect-non-replay. There is no async runtime, no driver, no real I/O, and
//! no Tauri/IPC wiring here.

pub use db900db_connectors::{ADAPTER_BOUNDARY_VERSION, WIRE_VERSION};

pub mod bounded;
pub mod commands;
pub mod error;
pub mod events;
pub mod ids;
pub mod operation;
pub mod session;
pub mod supervisor;
pub mod transaction;

pub use bounded::{BoundedBatchChannel, ConcurrencyBudget, BATCH_CHANNEL_CAPACITY};
pub use commands::{
    CapabilityRequirement, CommandAvailability, CommandContext, CommandDescriptor, CommandRegistry,
    Confirmation, Menu, MutationClass, OperationRequirement, ResourceCost, SessionRequirement,
    Surface, TargetType, REGISTRY_VERSION,
};
pub use error::SupervisorError;
pub use events::{ApplyOutcome, DropReason, EventPayload, OperationEvent, ViolationCounter};
pub use ids::{Generation, OperationId, Sequence, SessionId};
pub use operation::{Operation, OperationKind, OperationLane, OperationState, TerminalState};
pub use session::{Session, SessionMode, SessionState};
pub use supervisor::{CancelRequest, Supervisor};
pub use transaction::TransactionState;

#[cfg(test)]
mod tests {
    //! The workspace manifest is embedded at compile time, so these assertions
    //! fail if the renderer/core/adapter boundary is restructured (a member is
    //! removed or renamed) or if the core -> connectors link is severed. A
    //! different/empty layout that still compiles would fail here.

    const WORKSPACE_MANIFEST: &str = include_str!("../../../Cargo.toml");

    #[test]
    fn workspace_members_reflect_boundary() {
        // Quoted member paths pin the explicit member list (globs would fail here,
        // forcing a conscious decision). A renamed/removed member fails this test.
        assert!(
            WORKSPACE_MANIFEST.contains("\"crates/core\""),
            "core must remain a workspace member (renderer/core/adapter boundary)"
        );
        assert!(
            WORKSPACE_MANIFEST.contains("\"crates/connectors\""),
            "connectors (adapter boundary) must remain a separate workspace member"
        );
        assert!(
            WORKSPACE_MANIFEST.contains("\"src-tauri\""),
            "src-tauri (desktop boundary) must remain a workspace member"
        );
    }

    #[test]
    fn core_links_the_adapter_boundary() {
        // Real compile-time dependency on the connectors crate, not just declared.
        // M0-02 carried version 0 (no contract); M0-04 introduced the first real
        // value/error/envelope contract at version 1. Both names agree.
        assert_eq!(super::WIRE_VERSION, 1);
        assert_eq!(super::ADAPTER_BOUNDARY_VERSION, super::WIRE_VERSION);
    }
}
