//! Session lifecycle state machine.
//!
//! Sessions start disconnected. A successful connection enters read-only mode.
//! Write mode requires explicit opt-in while connected. Connection failure or
//! degradation advances the generation. Reconnecting invalidates prior
//! operations and transaction state.

use db900db_connectors::EngineId;

use crate::error::SupervisorError;
use crate::ids::{Generation, SessionId};

/// Whether a connected session may write. `ReadOnly` is the default on every
/// new/connected session; `WriteEnabled` is opt-in via [`Session::enable_write`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionMode {
    ReadOnly,
    WriteEnabled,
}

/// Session lifecycle state. [`Session`] tracks write mode separately so a
/// successful reconnect can restore read-only mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Disconnected,
    Connecting,
    Connected,
    Degraded,
    Closing,
}

/// A session: id + lifecycle state + mode + generation + optional engine tag.
///
/// An illegal transition returns an error without changing state. The
/// generation advances on connect attempts, connection failure or degradation,
/// and credential or target changes.
#[derive(Debug, Clone)]
pub struct Session {
    id: SessionId,
    state: SessionState,
    write_enabled: bool,
    generation: Generation,
    engine: Option<EngineId>,
}

impl Session {
    /// A brand-new session starts Disconnected, read-only, generation 0.
    pub fn new(id: SessionId) -> Self {
        Session {
            id,
            state: SessionState::Disconnected,
            write_enabled: false,
            generation: Generation::ZERO,
            engine: None,
        }
    }

    /// Construct a session with an adapter engine identity.
    pub fn with_engine(id: SessionId, engine: EngineId) -> Self {
        let mut s = Self::new(id);
        s.engine = Some(engine);
        s
    }

    pub fn id(&self) -> SessionId {
        self.id
    }
    pub fn state(&self) -> SessionState {
        self.state
    }
    pub fn generation(&self) -> Generation {
        self.generation
    }
    pub fn engine(&self) -> Option<EngineId> {
        self.engine
    }
    pub fn is_connected(&self) -> bool {
        self.state == SessionState::Connected
    }

    /// Current write mode. ReadOnly unless [`Session::enable_write`] has been
    /// called while connected.
    pub fn mode(&self) -> SessionMode {
        if self.write_enabled {
            SessionMode::WriteEnabled
        } else {
            SessionMode::ReadOnly
        }
    }

    /// Begin connecting (initial connect OR explicit reconnect). Legal from
    /// Disconnected, Degraded, or Connected. Bumps the generation.
    pub fn begin_connect(&mut self) -> Result<Generation, SupervisorError> {
        match self.state {
            SessionState::Disconnected | SessionState::Degraded | SessionState::Connected => {
                self.generation = self.generation.succ();
                self.state = SessionState::Connecting;
                Ok(self.generation)
            }
            other => Err(SupervisorError::IllegalSessionTransition {
                from: other,
                detail: "begin_connect",
            }),
        }
    }

    /// Connect succeeded: Connecting -> Connected, and read-only is asserted
    /// (a connected session is never write-enabled by default).
    pub fn connect_succeeded(&mut self) -> Result<(), SupervisorError> {
        match self.state {
            SessionState::Connecting => {
                self.state = SessionState::Connected;
                self.write_enabled = false;
                Ok(())
            }
            other => Err(SupervisorError::IllegalSessionTransition {
                from: other,
                detail: "connect_succeeded",
            }),
        }
    }

    /// Connect failed: Connecting -> Disconnected with a NEW generation.
    pub fn connect_failed(&mut self) -> Result<(), SupervisorError> {
        match self.state {
            SessionState::Connecting => {
                self.generation = self.generation.succ();
                self.state = SessionState::Disconnected;
                Ok(())
            }
            other => Err(SupervisorError::IllegalSessionTransition {
                from: other,
                detail: "connect_failed",
            }),
        }
    }

    /// Connection degraded: Connected -> Degraded with a NEW generation.
    pub fn degrade(&mut self) -> Result<(), SupervisorError> {
        match self.state {
            SessionState::Connected => {
                self.generation = self.generation.succ();
                self.state = SessionState::Degraded;
                Ok(())
            }
            other => Err(SupervisorError::IllegalSessionTransition {
                from: other,
                detail: "degrade",
            }),
        }
    }

    /// Begin closing. Legal from Connecting/Connected/Degraded.
    pub fn begin_close(&mut self) -> Result<(), SupervisorError> {
        match self.state {
            SessionState::Connecting | SessionState::Connected | SessionState::Degraded => {
                self.state = SessionState::Closing;
                Ok(())
            }
            other => Err(SupervisorError::IllegalSessionTransition {
                from: other,
                detail: "begin_close",
            }),
        }
    }

    /// Closing finalized: Closing -> Disconnected.
    pub fn closed(&mut self) -> Result<(), SupervisorError> {
        match self.state {
            SessionState::Closing => {
                self.state = SessionState::Disconnected;
                Ok(())
            }
            other => Err(SupervisorError::IllegalSessionTransition {
                from: other,
                detail: "closed",
            }),
        }
    }

    /// Opt into write mode. Legal only while Connected.
    pub fn enable_write(&mut self) -> Result<(), SupervisorError> {
        match self.state {
            SessionState::Connected => {
                self.write_enabled = true;
                Ok(())
            }
            other => Err(SupervisorError::IllegalSessionTransition {
                from: other,
                detail: "enable_write",
            }),
        }
    }

    /// Drop out of write mode back to read-only. Legal only while Connected.
    pub fn disable_write(&mut self) -> Result<(), SupervisorError> {
        match self.state {
            SessionState::Connected => {
                self.write_enabled = false;
                Ok(())
            }
            other => Err(SupervisorError::IllegalSessionTransition {
                from: other,
                detail: "disable_write",
            }),
        }
    }

    /// Reassert read-only regardless of current mode (used by reconnect).
    pub(crate) fn reassert_read_only(&mut self) {
        self.write_enabled = false;
    }

    /// Credential changed while connected/degraded: bumps the generation.
    pub fn note_credential_change(&mut self) -> Result<Generation, SupervisorError> {
        match self.state {
            SessionState::Connected | SessionState::Degraded => {
                self.generation = self.generation.succ();
                Ok(self.generation)
            }
            other => Err(SupervisorError::IllegalSessionTransition {
                from: other,
                detail: "note_credential_change",
            }),
        }
    }

    /// Target changed while connected/degraded: bumps the generation.
    pub fn note_target_change(&mut self) -> Result<Generation, SupervisorError> {
        match self.state {
            SessionState::Connected | SessionState::Degraded => {
                self.generation = self.generation.succ();
                Ok(self.generation)
            }
            other => Err(SupervisorError::IllegalSessionTransition {
                from: other,
                detail: "note_target_change",
            }),
        }
    }
}
