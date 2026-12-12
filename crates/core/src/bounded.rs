//! Bounded global concurrency budget and bounded batch channel with backpressure.
//!
//! ## Supervisor defaults
//!
//! - Global active operations: `min(4, logical_cpu_count)`, minimum one.
//! - Per session: one interactive query; optional separate metadata lane with
//!   one operation.
//! - Channel: two batches.
//!
//! ## Backpressure
//!
//! The batch channel rejects a push when two batches are queued. It returns
//! [`ChannelFull`](crate::error::SupervisorError::ChannelFull) immediately so a
//! synchronous caller can drain the channel without deadlocking.

use std::collections::VecDeque;
use std::num::NonZeroUsize;

use db900db_connectors::Envelope;

/// Channel capacity in batches.
pub const BATCH_CHANNEL_CAPACITY: usize = 2;

/// Global active-operation budget: `min(4, logical_cpus)`, minimum one.
///
/// A slot is acquired when an operation starts running and released when it
/// reaches a terminal state.
#[derive(Debug, Clone, Copy)]
pub struct ConcurrencyBudget {
    cap: usize,
    in_use: usize,
}

impl ConcurrencyBudget {
    /// Derive the cap from the runtime: `min(4, available_parallelism)`,
    /// minimum 1 (falls back to 1 if the platform cannot report parallelism).
    pub fn from_runtime() -> Self {
        let cpus = std::thread::available_parallelism()
            .map(NonZeroUsize::get)
            .unwrap_or(1);
        let cap = cpus.clamp(1, 4);
        ConcurrencyBudget { cap, in_use: 0 }
    }

    /// Deterministic constructor with an explicit cap (clamped to >= 1).
    pub fn with_cap(cap: usize) -> Self {
        ConcurrencyBudget {
            cap: cap.max(1),
            in_use: 0,
        }
    }

    pub fn cap(&self) -> usize {
        self.cap
    }
    pub fn in_use(&self) -> usize {
        self.in_use
    }
    pub fn has_room(&self) -> bool {
        self.in_use < self.cap
    }

    /// Acquire a slot; returns false if the budget is full (no slot taken).
    pub fn try_acquire(&mut self) -> bool {
        if self.has_room() {
            self.in_use += 1;
            true
        } else {
            false
        }
    }

    /// Release a previously acquired slot.
    pub fn release(&mut self) {
        if self.in_use > 0 {
            self.in_use -= 1;
        }
    }
}

impl Default for ConcurrencyBudget {
    fn default() -> Self {
        Self::from_runtime()
    }
}

/// A FIFO bounded batch channel of capacity [`BATCH_CHANNEL_CAPACITY`].
///
/// REJECT-on-full: [`BoundedBatchChannel::try_push`] returns `Err(())` when the
/// channel is full; the producer is never blocked and the capacity is never
/// exceeded.
#[derive(Debug, Clone, Default)]
pub struct BoundedBatchChannel {
    batches: VecDeque<Envelope>,
}

impl BoundedBatchChannel {
    pub fn capacity() -> usize {
        BATCH_CHANNEL_CAPACITY
    }
    pub fn len(&self) -> usize {
        self.batches.len()
    }
    pub fn is_empty(&self) -> bool {
        self.batches.is_empty()
    }
    pub fn is_full(&self) -> bool {
        self.batches.len() >= BATCH_CHANNEL_CAPACITY
    }

    /// Push a batch if there is room; otherwise return false (backpressure).
    pub fn try_push(&mut self, envelope: Envelope) -> bool {
        if self.is_full() {
            false
        } else {
            self.batches.push_back(envelope);
            true
        }
    }

    /// Pop the oldest batch (FIFO).
    pub fn pop(&mut self) -> Option<Envelope> {
        self.batches.pop_front()
    }
}
