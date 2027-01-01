//! Thread-safe steering / follow-up message queues (design 4.4).
//!
//! - **Steering**: interrupting user corrections injected before the next
//!   model request, after the current tool batch finished.
//! - **Follow-up**: deferred tasks consumed only when the agent would
//!   otherwise stop.
//!
//! Each queue has a mode: `one-at-a-time` (default, pop the oldest message
//! only) or `all` (drain the whole queue in FIFO order).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use agent_protocol::AgentMessage;

use crate::hooks::MessageQueues;

/// Consumption mode of one message queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QueueMode {
    /// Pop only the oldest queued message; the rest wait for the next turn.
    #[default]
    OneAtATime,
    /// Drain every queued message in FIFO order.
    All,
}

/// Shared, lock-protected pair of queues consumed by the agent loop.
#[derive(Clone, Default)]
pub struct AgentQueues {
    steering: Arc<Mutex<VecDeque<AgentMessage>>>,
    follow_up: Arc<Mutex<VecDeque<AgentMessage>>>,
    steering_mode: Arc<Mutex<QueueMode>>,
    follow_up_mode: Arc<Mutex<QueueMode>>,
}

impl AgentQueues {
    /// Create empty queues with the given consumption modes.
    pub fn new(steering_mode: QueueMode, follow_up_mode: QueueMode) -> Self {
        Self {
            steering: Arc::new(Mutex::new(VecDeque::new())),
            follow_up: Arc::new(Mutex::new(VecDeque::new())),
            steering_mode: Arc::new(Mutex::new(steering_mode)),
            follow_up_mode: Arc::new(Mutex::new(follow_up_mode)),
        }
    }

    /// Append a steering message to the back of the queue.
    pub fn push_steering(&self, message: AgentMessage) {
        if let Ok(mut q) = self.steering.lock() {
            q.push_back(message);
        }
    }

    /// Append a follow-up message to the back of the queue.
    pub fn push_follow_up(&self, message: AgentMessage) {
        if let Ok(mut q) = self.follow_up.lock() {
            q.push_back(message);
        }
    }

    /// Remove the steering message at `index` (0 = oldest). Returns it on
    /// success, `None` when the index is out of range.
    pub fn remove_steering(&self, index: usize) -> Option<AgentMessage> {
        self.steering.lock().ok()?.remove(index)
    }

    /// Remove the follow-up message at `index` (0 = oldest).
    pub fn remove_follow_up(&self, index: usize) -> Option<AgentMessage> {
        self.follow_up.lock().ok()?.remove(index)
    }

    /// Immutable preview of the pending steering messages (FIFO order).
    pub fn preview_steering(&self) -> Vec<AgentMessage> {
        self.steering
            .lock()
            .map(|q| q.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Immutable preview of the pending follow-up messages (FIFO order).
    pub fn preview_follow_up(&self) -> Vec<AgentMessage> {
        self.follow_up
            .lock()
            .map(|q| q.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Plain-text preview of the steering messages (for UI queue badges).
    pub fn preview_steering_text(&self) -> Vec<String> {
        self.preview_steering()
            .iter()
            .map(|m| m.plain_text())
            .collect()
    }

    /// Plain-text preview of the follow-up messages (for UI queue badges).
    pub fn preview_follow_up_text(&self) -> Vec<String> {
        self.preview_follow_up()
            .iter()
            .map(|m| m.plain_text())
            .collect()
    }

    /// Drop every pending steering and follow-up message.
    pub fn clear(&self) {
        if let Ok(mut q) = self.steering.lock() {
            q.clear();
        }
        if let Ok(mut q) = self.follow_up.lock() {
            q.clear();
        }
    }

    /// Number of pending steering messages.
    pub fn steering_len(&self) -> usize {
        self.steering.lock().map(|q| q.len()).unwrap_or_default()
    }

    /// Number of pending follow-up messages.
    pub fn follow_up_len(&self) -> usize {
        self.follow_up.lock().map(|q| q.len()).unwrap_or_default()
    }

    pub fn steering_mode(&self) -> QueueMode {
        self.steering_mode.lock().map(|m| *m).unwrap_or_default()
    }

    pub fn follow_up_mode(&self) -> QueueMode {
        self.follow_up_mode.lock().map(|m| *m).unwrap_or_default()
    }

    pub fn set_steering_mode(&self, mode: QueueMode) {
        if let Ok(mut m) = self.steering_mode.lock() {
            *m = mode;
        }
    }

    pub fn set_follow_up_mode(&self, mode: QueueMode) {
        if let Ok(mut m) = self.follow_up_mode.lock() {
            *m = mode;
        }
    }

    fn drain(q: &Mutex<VecDeque<AgentMessage>>, mode: QueueMode) -> Vec<AgentMessage> {
        let Ok(mut q) = q.lock() else {
            return Vec::new();
        };
        match mode {
            QueueMode::OneAtATime => q.pop_front().into_iter().collect(),
            QueueMode::All => q.drain(..).collect(),
        }
    }
}

impl MessageQueues for AgentQueues {
    fn pop_steering(&self) -> Vec<AgentMessage> {
        Self::drain(&self.steering, self.steering_mode())
    }

    fn pop_follow_up(&self) -> Vec<AgentMessage> {
        Self::drain(&self.follow_up, self.follow_up_mode())
    }
}
