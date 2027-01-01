//! Shared services injected into the extension host by the runtime assembly
//! layer (design 7.1 isolation rule: extensions see data callbacks, never
//! mutable kernel state).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_core::file_queue::FileMutationQueue;
use agent_core::hooks::EventSink;
use agent_protocol::AgentMessage;
use agent_protocol::NoticeLevel;
use agent_protocol::UiPromptKind;
use agent_protocol::UiPromptOption;
use bridge_api::ShellRunner;
use serde_json::Value;
use tokio::sync::oneshot;
use uuid::Uuid;

/// Registry of pending `ui_request_input` oneshot waits. The runtime answers
/// prompts through [`ExtensionHost::respond_ui_prompt`](crate::host::ExtensionHost),
/// so the registry lives here rather than inside the API.
#[derive(Debug, Default)]
pub struct UiPromptRegistry {
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<Option<Value>>>>>,
}

impl UiPromptRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a pending prompt and return the receiver the API awaits on.
    pub fn register(&self, prompt_id: String) -> oneshot::Receiver<Option<Value>> {
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(prompt_id, tx);
        rx
    }

    /// Answer a pending prompt. Unknown / already-expired ids are ignored.
    pub fn respond(&self, prompt_id: &str, value: Option<Value>) {
        let sender = self.pending.lock().unwrap().remove(prompt_id);
        if let Some(tx) = sender {
            let _ = tx.send(value);
        }
    }

    /// Drop every pending prompt (called on session shutdown).
    pub fn drop_all(&self) {
        self.pending.lock().unwrap().clear();
    }
}

/// Sink that persists a `Custom` message into the session tree.
pub type CustomMessageSink = Arc<dyn Fn(AgentMessage) + Send + Sync>;

/// Called after the active tool set changes.
pub type ActiveToolsChangeCallback = Arc<dyn Fn(&[String]) + Send + Sync>;

/// Resolves a `/template name args` prompt template; `None` when unknown.
pub type PromptTemplateResolver = Arc<dyn Fn(&str, &str) -> Option<String> + Send + Sync>;

/// Runtime callbacks and shared services handed to every extension.
#[derive(Clone)]
pub struct HostServices {
    /// Shell runner used by `ExtensionApi::exec`.
    pub shell: Arc<dyn ShellRunner>,
    /// Shared per-file mutation queue for `with_file_mutation_queue`.
    pub file_queue: Arc<FileMutationQueue>,
    /// Event sink for extension-originated UI events (notices, status,
    /// prompts, tool updates, errors).
    pub events: Arc<dyn EventSink>,
    /// Sink that persists a `Custom` message (visible or private) into the
    /// session tree. Used by `send_message` / `append_entry`.
    pub custom_message_sink: CustomMessageSink,
    /// Called after the active tool set changes.
    pub on_active_tools_changed: ActiveToolsChangeCallback,
    /// Resolves a `/template name args` prompt template; `None` when unknown.
    pub prompt_template_resolver: PromptTemplateResolver,
    /// Oneshot table for `ui_request_input`.
    pub ui_prompts: Arc<UiPromptRegistry>,
    /// Whether a UI is currently attached. When `false`, `ui_request_input`
    /// returns `None` immediately.
    pub ui_attached: Arc<AtomicBool>,
}

impl HostServices {
    /// Emit an extension notice event.
    pub fn emit_notice(&self, source: &str, text: String, level: NoticeLevel) {
        self.events
            .emit(agent_protocol::AgentEventPayload::ExtensionUiNotice {
                source: source.to_string(),
                text,
                level,
            });
    }

    /// Emit an extension status label event.
    pub fn emit_status(&self, extension: &str, key: String, text: String) {
        self.events
            .emit(agent_protocol::AgentEventPayload::ExtensionStatusChanged {
                key,
                text,
                extension_name: extension.to_string(),
            });
    }

    /// Emit an extension-scoped error event.
    pub fn emit_error(&self, message: String) {
        self.events.emit(agent_protocol::AgentEventPayload::Error {
            scope: agent_protocol::ErrorScope::Extension,
            message,
        });
    }

    /// Whether a UI consumer is attached right now.
    pub fn ui_is_attached(&self) -> bool {
        self.ui_attached.load(Ordering::Relaxed)
    }
}

/// Outcome of a slash-command execution (design 6.2.1: commands are local,
/// never enter the model tool schema).
#[derive(Debug, Clone)]
pub enum CommandAction {
    /// Command handled itself; no prompt inserted.
    Noop,
    /// Command posted a local notice (e.g. status, confirmation).
    Notify(String),
    /// Command inserts the given text as a fresh user prompt.
    InsertPrompt(String),
}

/// Request issued to [`HostServices::request_input`].
pub struct InputRequest {
    pub kind: UiPromptKind,
    pub title: String,
    pub options: Vec<UiPromptOption>,
    pub timeout: Option<Duration>,
}

impl HostServices {
    /// Emit a `UiPromptRequest` event and wait for the runtime answer.
    ///
    /// Returns `None` immediately when no UI is attached, on timeout, or when
    /// the prompt was dropped on shutdown.
    pub async fn request_input(&self, _source: &str, request: InputRequest) -> Option<Value> {
        if !self.ui_is_attached() {
            return None;
        }
        let prompt_id = Uuid::new_v4().to_string();
        let timeout_ms = request.timeout.map(|d| d.as_millis() as u64);
        let receiver = self.ui_prompts.register(prompt_id.clone());
        self.events
            .emit(agent_protocol::AgentEventPayload::UiPromptRequest {
                prompt_id: prompt_id.clone(),
                kind: request.kind,
                title: request.title,
                options: request.options,
                timeout_ms,
            });

        let outcome: Option<Value> = match request.timeout {
            Some(duration) => match tokio::time::timeout(duration, receiver).await {
                Ok(inner) => inner.ok().flatten(),
                Err(_) => None,
            },
            None => receiver.await.ok().flatten(),
        };
        if outcome.is_none() {
            self.ui_prompts.respond(&prompt_id, None);
        }
        outcome
    }
}
