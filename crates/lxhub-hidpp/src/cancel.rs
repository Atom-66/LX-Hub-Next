//! Cooperative cancellation shared between the UI command thread and the
//! single blocking HID++ worker thread.
//!
//! Each device switch advances a shared epoch. Every transport opened for a
//! device captures the epoch it belongs to; as soon as the epoch advances
//! (a newer device was selected), in-flight polls/retries observe the change
//! and abort with [`crate::HidppError::Cancelled`] instead of blocking until
//! a long read timeout expires.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

/// Shared monotonic epoch advanced whenever the user selects another device.
#[derive(Clone, Debug, Default)]
pub struct CancelSignal {
    epoch: Arc<AtomicU64>,
}

impl CancelSignal {
    pub fn new() -> Self {
        Self::default()
    }

    /// Advances the epoch and returns the new value.
    pub fn advance(&self) -> u64 {
        self.epoch.fetch_add(1, Ordering::SeqCst).wrapping_add(1)
    }

    /// Current epoch.
    pub fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::SeqCst)
    }

    /// Token bound to the current epoch.
    pub fn token(&self) -> CancelToken {
        self.token_for(self.epoch())
    }

    /// Token bound to a specific epoch (cancelled as soon as epoch advances).
    pub fn token_for(&self, epoch: u64) -> CancelToken {
        CancelToken {
            signal: self.clone(),
            epoch,
        }
    }
}

/// Cancellation view handed to a transport for one device-open generation.
#[derive(Clone, Debug)]
pub struct CancelToken {
    signal: CancelSignal,
    epoch: u64,
}

impl CancelToken {
    /// `true` once a newer device selection superseded this operation.
    pub fn is_cancelled(&self) -> bool {
        self.signal.epoch() != self.epoch
    }

    /// Epoch this token was created for.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
}
