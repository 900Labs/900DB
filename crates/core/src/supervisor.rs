//! The deterministic core supervisor.
//!
//! Ties together the session/operation/transaction state machines, the bounded
//! concurrency/batch model, cancellation-truth semantics, stale-event
//! rejection, and reconnect-non-replay. Produces and consumes the M0-04
//! contract types ([`Envelope`], [`Limits`], [`ContractError`]) without
//! redefining them. The supervisor's own types stay core-internal unless a
//! later packet promotes them across the Tauri boundary.
//!
//! No I/O, no async runtime, no real threads, no driver, no tokio.

use std::collections::HashMap;

use db900db_connectors::{EngineId, Envelope, Limits, DEFAULT_LIMITS};

use crate::bounded::{BoundedBatchChannel, ConcurrencyBudget, BATCH_CHANNEL_CAPACITY};
use crate::error::SupervisorError;
use crate::events::{ApplyOutcome, DropReason, EventPayload, OperationEvent, ViolationCounter};
use crate::ids::{Generation, IdSource, OperationId, SessionId};
use crate::operation::{Operation, OperationKind, OperationLane, OperationState, TerminalState};
use crate::session::{Session, SessionMode, SessionState};
use crate::transaction::TransactionState;

/// A visible cancel-request descriptor. The UI shows `cancel requested`, NOT
/// `canceled` (see [`CancelRequest::visible_label`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelRequest {
    pub operation: OperationId,
    pub generation: Generation,
}

impl CancelRequest {
    /// The honest user-visible label the moment a cancel is requested.
    pub fn visible_label(&self) -> &'static str {
        "cancel requested"
    }
}

/// The deterministic core supervisor.
pub struct Supervisor {
    ids: IdSource,
    sessions: HashMap<SessionId, Session>,
    operations: HashMap<OperationId, Operation>,
    transactions: HashMap<SessionId, TransactionState>,
    channels: HashMap<OperationId, BoundedBatchChannel>,
    budget: ConcurrencyBudget,
    violations: ViolationCounter,
    /// Witness for reconnect non-replay: this counter is NEVER incremented
    /// because there is no code path that re-submits a previous request after
    /// reconnect. It stays 0 by construction.
    replays_attempted: u64,
    limits: Limits,
}

impl Default for Supervisor {
    fn default() -> Self {
        Self::new()
    }
}

impl Supervisor {
    /// A supervisor with the runtime-derived global concurrency cap and the
    /// M0-04 default limits.
    pub fn new() -> Self {
        Supervisor {
            ids: IdSource::new(),
            sessions: HashMap::new(),
            operations: HashMap::new(),
            transactions: HashMap::new(),
            channels: HashMap::new(),
            budget: ConcurrencyBudget::from_runtime(),
            violations: ViolationCounter::default(),
            replays_attempted: 0,
            limits: DEFAULT_LIMITS,
        }
    }

    /// Deterministic constructor with an explicit global concurrency cap and
    /// limits (for tests).
    pub fn with_cap_and_limits(cap: usize, limits: Limits) -> Self {
        Supervisor {
            ids: IdSource::new(),
            sessions: HashMap::new(),
            operations: HashMap::new(),
            transactions: HashMap::new(),
            channels: HashMap::new(),
            budget: ConcurrencyBudget::with_cap(cap),
            violations: ViolationCounter::default(),
            replays_attempted: 0,
            limits,
        }
    }

    // ----- session lifecycle -------------------------------------------------

    /// Create a new session (Disconnected, read-only, generation 0).
    pub fn create_session(&mut self) -> SessionId {
        let id = self.ids.next_session();
        self.sessions.insert(id, Session::new(id));
        id
    }

    /// Create a new session carrying the M0-04 engine identity tag.
    pub fn create_session_with_engine(&mut self, engine: EngineId) -> SessionId {
        let id = self.ids.next_session();
        self.sessions.insert(id, Session::with_engine(id, engine));
        id
    }

    pub fn begin_connect(&mut self, session: SessionId) -> Result<Generation, SupervisorError> {
        self.session_mut(session)?.begin_connect()
    }

    pub fn connect_succeeded(&mut self, session: SessionId) -> Result<(), SupervisorError> {
        self.session_mut(session)?.connect_succeeded()
    }

    pub fn connect_failed(&mut self, session: SessionId) -> Result<(), SupervisorError> {
        self.session_mut(session)?.connect_failed()
    }

    pub fn degrade(&mut self, session: SessionId) -> Result<(), SupervisorError> {
        self.session_mut(session)?.degrade()
    }

    pub fn close_session(&mut self, session: SessionId) -> Result<(), SupervisorError> {
        self.session_mut(session)?.begin_close()
    }

    /// Closing finalized: Closing -> Disconnected, and any still-non-terminal
    /// operation of this session is invalidated to `Unknown`.
    pub fn closed(&mut self, session: SessionId) -> Result<(), SupervisorError> {
        self.session_mut(session)?.closed()?;
        let pending: Vec<OperationId> = self
            .operations
            .iter()
            .filter(|(_, op)| op.session() == session && !op.state().is_terminal())
            .map(|(id, _)| *id)
            .collect();
        for id in pending {
            let _ = self.transition_operation(id, OperationState::Unknown);
        }
        Ok(())
    }

    pub fn enable_write(&mut self, session: SessionId) -> Result<(), SupervisorError> {
        self.session_mut(session)?.enable_write()
    }

    pub fn disable_write(&mut self, session: SessionId) -> Result<(), SupervisorError> {
        self.session_mut(session)?.disable_write()
    }

    pub fn note_credential_change(
        &mut self,
        session: SessionId,
    ) -> Result<Generation, SupervisorError> {
        self.session_mut(session)?.note_credential_change()
    }

    pub fn note_target_change(
        &mut self,
        session: SessionId,
    ) -> Result<Generation, SupervisorError> {
        self.session_mut(session)?.note_target_change()
    }

    // ----- operations --------------------------------------------------------

    /// Start an operation in the given lane and kind. Requires the session to
    /// be Connected, the per-session lane to be free, the global active-op
    /// budget to have room, and — for [`OperationKind::Write`] /
    /// [`OperationKind::Ddl`] — the session to be write-enabled. The request is
    /// submitted exactly once (`submit_count == 1`).
    pub fn start_operation(
        &mut self,
        session: SessionId,
        lane: OperationLane,
        kind: OperationKind,
    ) -> Result<(OperationId, Generation), SupervisorError> {
        let (state, generation, mode) = {
            let s = self.session(session)?;
            (s.state(), s.generation(), s.mode())
        };
        if state != SessionState::Connected {
            return Err(SupervisorError::NotConnected(state));
        }
        if kind.requires_write() && mode != SessionMode::WriteEnabled {
            return Err(SupervisorError::WriteDisabled { kind });
        }
        if self.lane_occupied(session, lane) {
            return Err(SupervisorError::LaneBusy { lane });
        }
        if !self.budget.has_room() {
            return Err(SupervisorError::ConcurrencyExhausted {
                cap: self.budget.cap(),
                in_use: self.budget.in_use(),
            });
        }
        let id = self.ids.next_operation();
        let mut op = Operation::new(id, session, generation, lane, kind);
        // Created -> Accepted -> Running (both arcs are legal by construction).
        op.apply_transition(OperationState::Accepted)
            .expect("Created->Accepted is a legal arc");
        // Acquire the global slot now that the operation will run.
        let acquired = self.budget.try_acquire();
        debug_assert!(acquired, "budget had room immediately before acquire");
        op.apply_transition(OperationState::Running)
            .expect("Accepted->Running is a legal arc");
        op.mark_submitted();
        self.operations.insert(id, op);
        self.channels.insert(id, BoundedBatchChannel::default());
        Ok((id, generation))
    }

    /// Request cancellation of an operation. Targets the exact operation +
    /// generation: a generation that is not the current session generation is
    /// rejected. The operation moves to `CancelRequested` (visible "cancel
    /// requested", NOT "canceled").
    pub fn cancel(
        &mut self,
        session: SessionId,
        operation: OperationId,
        generation: Generation,
    ) -> Result<CancelRequest, SupervisorError> {
        let current_gen = self.session(session)?.generation();
        if generation != current_gen {
            return Err(SupervisorError::StaleCancel {
                operation,
                requested_generation: generation,
                current_generation: current_gen,
            });
        }
        {
            let op = self.operation(operation)?;
            if op.session() != session {
                return Err(SupervisorError::UnknownOperation(operation));
            }
        }
        self.transition_operation(operation, OperationState::CancelRequested)?;
        Ok(CancelRequest {
            operation,
            generation,
        })
    }

    /// Complete an operation (Running | CancelRequested -> Completed).
    pub fn complete(&mut self, operation: OperationId) -> Result<(), SupervisorError> {
        self.transition_operation(operation, OperationState::Completed)
    }

    /// Fail an operation (Created | Accepted | Running -> Failed).
    pub fn fail(&mut self, operation: OperationId) -> Result<(), SupervisorError> {
        self.transition_operation(operation, OperationState::Failed)
    }

    /// Resolve a cancel-requested operation to one of the honest terminals.
    /// `Failed` is rejected here (not reachable from CancelRequested per the
    /// state-machine diagram).
    pub fn resolve_cancel(
        &mut self,
        operation: OperationId,
        outcome: TerminalState,
    ) -> Result<(), SupervisorError> {
        self.transition_operation(operation, OperationState::from(outcome))
    }

    /// A client timer expired. This does NOT prove server cancellation: it
    /// returns the current state UNCHANGED and never yields `Canceled`. Only an
    /// explicit [`Self::resolve_cancel`] with [`TerminalState::Canceled`] does.
    pub fn timer_expired(&self, operation: OperationId) -> Result<OperationState, SupervisorError> {
        Ok(self.operation(operation)?.state())
    }

    /// Invalidate a pending operation to `Unknown` (connection lost / no proof).
    pub fn invalidate(&mut self, operation: OperationId) -> Result<(), SupervisorError> {
        self.transition_operation(operation, OperationState::Unknown)
    }

    // ----- batches -----------------------------------------------------------

    /// Accept a result batch into the operation's bounded channel. Enforces the
    /// M0-04 [`Limits`] at acceptance and backpressures (REJECT-on-full) when
    /// the channel is at capacity.
    pub fn push_batch(
        &mut self,
        session: SessionId,
        operation: OperationId,
        envelope: Envelope,
    ) -> Result<(), SupervisorError> {
        let owned_by_session = self
            .operations
            .get(&operation)
            .map(|op| op.session() == session)
            .unwrap_or(false);
        if !owned_by_session {
            return Err(SupervisorError::UnknownOperation(operation));
        }
        self.accept_batch(operation, envelope)
    }

    /// Pop the oldest buffered batch for an operation (consumer side).
    pub fn pop_batch(&mut self, operation: OperationId) -> Option<Envelope> {
        self.channels.get_mut(&operation).and_then(|c| c.pop())
    }

    fn accept_batch(
        &mut self,
        operation: OperationId,
        envelope: Envelope,
    ) -> Result<(), SupervisorError> {
        let limits = self.limits;
        let channel = self
            .channels
            .get_mut(&operation)
            .ok_or(SupervisorError::NoChannel(operation))?;
        // DoS guard: enforce M0-04 limits BEFORE taking the batch.
        envelope.validate(&limits).map_err(SupervisorError::from)?;
        // Backpressure: bounded capacity (REJECT-on-full).
        if channel.is_full() {
            return Err(SupervisorError::ChannelFull {
                capacity: BATCH_CHANNEL_CAPACITY,
            });
        }
        if !channel.try_push(envelope) {
            return Err(SupervisorError::ChannelFull {
                capacity: BATCH_CHANNEL_CAPACITY,
            });
        }
        Ok(())
    }

    // ----- events / stale rejection -----------------------------------------

    /// Apply an adapter event with stale-rejection. See [`crate::events`] for
    /// the drop rules. A dropped event is counted and never mutates state.
    pub fn apply_event(&mut self, event: OperationEvent) -> Result<ApplyOutcome, SupervisorError> {
        let drop_reason = {
            let Some(op) = self.operations.get(&event.operation) else {
                self.violations.record(DropReason::UnknownOperation);
                return Ok(ApplyOutcome::Dropped(DropReason::UnknownOperation));
            };
            if op.session() != event.session {
                Some(DropReason::SessionMismatch)
            } else if op.generation() != event.generation {
                Some(DropReason::StaleGeneration)
            } else if op.state().is_terminal() {
                Some(DropReason::TerminalLate)
            } else if event.sequence <= op.last_sequence() {
                Some(DropReason::StaleSequence)
            } else {
                None
            }
        };
        if let Some(reason) = drop_reason {
            self.violations.record(reason);
            return Ok(ApplyOutcome::Dropped(reason));
        }
        let operation = event.operation;
        let seq = event.sequence;
        match event.payload {
            EventPayload::Advance(target) => {
                self.transition_operation(operation, target)?;
                if let Some(op) = self.operations.get_mut(&operation) {
                    op.set_last_sequence(seq);
                }
                Ok(ApplyOutcome::Applied)
            }
            EventPayload::Batch(envelope) => {
                self.accept_batch(operation, envelope)?;
                if let Some(op) = self.operations.get_mut(&operation) {
                    op.set_last_sequence(seq);
                }
                Ok(ApplyOutcome::Applied)
            }
        }
    }

    // ----- transactions ------------------------------------------------------

    pub fn begin_transaction(&mut self, session: SessionId) -> Result<(), SupervisorError> {
        self.apply_tx(session, TransactionState::begin)
    }
    pub fn transaction_began(&mut self, session: SessionId) -> Result<(), SupervisorError> {
        self.apply_tx(session, TransactionState::began)
    }
    pub fn begin_transaction_failed(&mut self, session: SessionId) -> Result<(), SupervisorError> {
        self.apply_tx(session, TransactionState::begin_failed)
    }
    pub fn commit_transaction(&mut self, session: SessionId) -> Result<(), SupervisorError> {
        self.apply_tx(session, TransactionState::commit)
    }
    pub fn rollback_transaction(&mut self, session: SessionId) -> Result<(), SupervisorError> {
        self.apply_tx(session, TransactionState::rollback)
    }
    pub fn abort_transaction(&mut self, session: SessionId) -> Result<(), SupervisorError> {
        self.apply_tx(session, TransactionState::abort)
    }
    pub fn transaction_committed(&mut self, session: SessionId) -> Result<(), SupervisorError> {
        self.apply_tx(session, TransactionState::committed)
    }
    pub fn transaction_commit_unknown(
        &mut self,
        session: SessionId,
    ) -> Result<(), SupervisorError> {
        self.apply_tx(session, TransactionState::commit_unknown)
    }
    pub fn transaction_commit_failed(&mut self, session: SessionId) -> Result<(), SupervisorError> {
        self.apply_tx(session, TransactionState::commit_failed)
    }
    pub fn transaction_rolled_back(&mut self, session: SessionId) -> Result<(), SupervisorError> {
        self.apply_tx(session, TransactionState::rolled_back)
    }
    pub fn transaction_rollback_unknown(
        &mut self,
        session: SessionId,
    ) -> Result<(), SupervisorError> {
        self.apply_tx(session, TransactionState::rollback_unknown)
    }
    pub fn transaction_rollback_failed(
        &mut self,
        session: SessionId,
    ) -> Result<(), SupervisorError> {
        self.apply_tx(session, TransactionState::rollback_failed)
    }
    pub fn transaction_lost(&mut self, session: SessionId) -> Result<(), SupervisorError> {
        self.apply_tx(session, TransactionState::lost)
    }

    fn apply_tx(
        &mut self,
        session: SessionId,
        f: fn(TransactionState) -> Result<TransactionState, SupervisorError>,
    ) -> Result<(), SupervisorError> {
        let tx = self.transactions.entry(session).or_default();
        let prev = *tx;
        *tx = f(prev)?;
        Ok(())
    }

    // ----- reconnect ---------------------------------------------------------

    /// Explicit reconnect. Creates a NEW generation, invalidates old
    /// non-terminal operations as `Unknown`, clears transaction certainty to
    /// `Unknown`, reasserts read-only, and NEVER replays the previous request.
    pub fn reconnect(&mut self, session: SessionId) -> Result<Generation, SupervisorError> {
        let old_gen = self.session(session)?.generation();
        // Invalidate non-terminal ops on the old generation. The request is NOT
        // replayed: there is no re-submission path (replays_attempted stays 0).
        let to_invalidate: Vec<OperationId> = self
            .operations
            .iter()
            .filter(|(_, op)| {
                op.session() == session && op.generation() == old_gen && !op.state().is_terminal()
            })
            .map(|(id, _)| *id)
            .collect();
        for id in to_invalidate {
            let _ = self.transition_operation(id, OperationState::Unknown);
        }
        // Clear transaction certainty (-> Unknown unless cleanly None).
        if let Some(tx) = self.transactions.get_mut(&session) {
            let prev = *tx;
            *tx = prev.reconnect_clear();
        }
        // New generation + Connecting + read-only reasserted.
        let gen = {
            let s = self.session_mut(session)?;
            s.begin_connect()?;
            s.reassert_read_only();
            s.generation()
        };
        Ok(gen)
    }

    // ----- internal helpers --------------------------------------------------

    fn session(&self, id: SessionId) -> Result<&Session, SupervisorError> {
        self.sessions
            .get(&id)
            .ok_or(SupervisorError::UnknownSession(id))
    }

    fn session_mut(&mut self, id: SessionId) -> Result<&mut Session, SupervisorError> {
        self.sessions
            .get_mut(&id)
            .ok_or(SupervisorError::UnknownSession(id))
    }

    fn operation(&self, id: OperationId) -> Result<&Operation, SupervisorError> {
        self.operations
            .get(&id)
            .ok_or(SupervisorError::UnknownOperation(id))
    }

    fn lane_occupied(&self, session: SessionId, lane: OperationLane) -> bool {
        self.operations
            .values()
            .any(|op| op.session() == session && op.lane() == lane && !op.state().is_terminal())
    }

    fn transition_operation(
        &mut self,
        operation: OperationId,
        target: OperationState,
    ) -> Result<(), SupervisorError> {
        let became_terminal = {
            let op = self
                .operations
                .get_mut(&operation)
                .ok_or(SupervisorError::UnknownOperation(operation))?;
            let was = op.state();
            op.apply_transition(target)?;
            !was.is_terminal() && op.state().is_terminal()
        };
        if became_terminal {
            self.budget.release();
            self.channels.remove(&operation);
        }
        Ok(())
    }

    // ----- observation -------------------------------------------------------

    pub fn session_state(&self, session: SessionId) -> Option<SessionState> {
        self.sessions.get(&session).map(Session::state)
    }
    pub fn session_generation(&self, session: SessionId) -> Option<Generation> {
        self.sessions.get(&session).map(Session::generation)
    }
    pub fn session_mode(&self, session: SessionId) -> Option<SessionMode> {
        self.sessions.get(&session).map(Session::mode)
    }
    pub fn operation_state(&self, operation: OperationId) -> Option<OperationState> {
        self.operations.get(&operation).map(Operation::state)
    }
    pub fn operation_kind(&self, operation: OperationId) -> Option<OperationKind> {
        self.operations.get(&operation).map(Operation::kind)
    }
    pub fn operation_submit_count(&self, operation: OperationId) -> Option<u32> {
        self.operations.get(&operation).map(Operation::submit_count)
    }
    pub fn transaction_state(&self, session: SessionId) -> TransactionState {
        self.transactions
            .get(&session)
            .copied()
            .unwrap_or(TransactionState::None)
    }
    pub fn channel_len(&self, operation: OperationId) -> Option<usize> {
        self.channels.get(&operation).map(BoundedBatchChannel::len)
    }
    pub fn violations(&self) -> ViolationCounter {
        self.violations
    }
    pub fn replays_attempted(&self) -> u64 {
        self.replays_attempted
    }
    pub fn global_cap(&self) -> usize {
        self.budget.cap()
    }
    pub fn budget_in_use(&self) -> usize {
        self.budget.in_use()
    }
    pub fn limits(&self) -> Limits {
        self.limits
    }
}
