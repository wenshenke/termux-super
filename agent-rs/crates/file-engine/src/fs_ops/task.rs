//! Background task control: cancellation / pause handles and progress reports
//! shared by copy, move, delete and recursive-size tasks.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Shared control handle for a long-running filesystem operation.
///
/// The handle is cheap to clone; cancel/pause state lives behind an `Arc`.
#[derive(Clone, Default)]
pub struct TaskHandle {
    cancel: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
}

impl TaskHandle {
    /// Create a fresh, running task handle.
    pub fn new() -> Self {
        Self::default()
    }

    /// Request cancellation. Implementations must observe this between files /
    /// buffer chunks and abort the current task with [`crate::error::FileEngineError::Cancelled`].
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Pause the task (cooperative: the worker stops advancing but keeps the handle alive).
    pub fn pause(&self) {
        self.paused.store(true, Ordering::Relaxed);
    }

    /// Resume a paused task.
    pub fn resume(&self) {
        self.paused.store(false, Ordering::Relaxed);
    }

    /// Whether cancellation was requested.
    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Whether the task is currently paused.
    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    /// Block while paused; returns immediately when not paused, and returns
    /// `false` if the task was cancelled while parked.
    pub fn wait_if_paused(&self) -> bool {
        while self.paused.load(Ordering::Relaxed) && !self.is_cancelled() {
            std::thread::sleep(Duration::from_millis(50));
        }
        !self.is_cancelled()
    }
}

/// Progress snapshot for a copy / move / delete task.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Progress {
    /// Bytes processed so far.
    pub bytes_done: u64,
    /// Total bytes known in advance (0 when unknown, e.g. recursive sizes).
    pub total: u64,
    /// Current file being processed (name or relative path).
    pub current_file: String,
    /// Instantaneous transfer speed in bytes/second.
    pub speed_bps: u64,
}

/// Mutable speed tracker for the progress callback.
pub(crate) struct SpeedTracker {
    window: Instant,
    bytes_at_start: u64,
    current_speed: u64,
}

impl SpeedTracker {
    pub fn new() -> Self {
        Self {
            window: Instant::now(),
            bytes_at_start: 0,
            current_speed: 0,
        }
    }

    /// Update the instantaneous speed (recomputed roughly once per second).
    pub fn update(&mut self, bytes_done: u64) -> u64 {
        let elapsed = self.window.elapsed().as_secs_f64();
        if elapsed >= 1.0 {
            self.current_speed = ((bytes_done - self.bytes_at_start) as f64 / elapsed) as u64;
            self.window = Instant::now();
            self.bytes_at_start = bytes_done;
        }
        self.current_speed
    }
}
