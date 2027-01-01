//! Runtime event bus: global monotonically increasing sequence, broadcast
//! delivery, extension status table and the UI-attached flag.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use agent_core::hooks::EventSink;
use agent_protocol::{AgentEvent, AgentEventPayload};
use tokio::sync::broadcast;

/// Number of buffered events for slow subscribers.
const CAPACITY: usize = 1024;

/// Number of past events retained for late subscribers (RPC `subscribe`
/// replays every event with `seq > sinceSeq`).
const HISTORY_CAP: usize = 1024;

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Shared event bus owned by the runtime.
pub(crate) struct EventBus {
    tx: broadcast::Sender<AgentEvent>,
    history: Mutex<Vec<AgentEvent>>,
    seq: AtomicU64,
    session_id: Mutex<String>,
    statuses: Mutex<BTreeMap<String, String>>,
    /// Whether a UI client is currently attached (extensions may gate prompts).
    pub ui_attached: Arc<AtomicBool>,
}

impl EventBus {
    pub fn new(session_id: String, ui_attached: bool) -> Self {
        let (tx, _rx) = broadcast::channel(CAPACITY);
        Self {
            tx,
            history: Mutex::new(Vec::new()),
            seq: AtomicU64::new(0),
            session_id: Mutex::new(session_id),
            statuses: Mutex::new(BTreeMap::new()),
            ui_attached: Arc::new(AtomicBool::new(ui_attached)),
        }
    }

    /// Subscribe to the event stream.
    pub fn subscribe(&self) -> broadcast::Receiver<AgentEvent> {
        self.tx.subscribe()
    }

    /// Past events with `seq > since`, oldest first, for late subscriber replay.
    pub fn history_since(&self, since: u64) -> Vec<AgentEvent> {
        self.history
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.seq > since)
            .cloned()
            .collect()
    }

    /// Last emitted sequence number (0 when no event was emitted yet).
    pub fn last_seq(&self) -> u64 {
        self.seq.load(Ordering::Relaxed)
    }

    /// Rebind the bus to a (newly opened / resumed) session.
    pub fn set_session_id(&self, session_id: String) {
        *self.session_id.lock().unwrap() = session_id;
    }

    /// Emit a payload, assigning seq + timestamp.
    pub fn emit_payload(&self, payload: AgentEventPayload) {
        if let AgentEventPayload::ExtensionStatusChanged {
            key,
            text,
            extension_name,
        } = &payload
        {
            let map_key = format!("{extension_name}:{key}");
            let mut map = self.statuses.lock().unwrap();
            if text.is_empty() {
                map.remove(&map_key);
            } else {
                map.insert(map_key, text.clone());
            }
        }
        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let session_id = self.session_id.lock().unwrap().clone();
        let event = AgentEvent {
            seq,
            session_id,
            timestamp: now_millis(),
            payload,
        };
        {
            let mut history = self.history.lock().unwrap();
            history.push(event.clone());
            if history.len() > HISTORY_CAP {
                let drop = history.len() - HISTORY_CAP;
                history.drain(..drop);
            }
        }
        let _ = self.tx.send(event);
    }

    /// Current extension status table snapshot.
    pub fn extension_statuses(&self) -> BTreeMap<String, String> {
        self.statuses.lock().unwrap().clone()
    }
}

impl EventSink for EventBus {
    fn emit(&self, payload: AgentEventPayload) {
        self.emit_payload(payload);
    }
}
