//! Shared offline test fixtures: scripted model client/resolver, temp agent
//! home, dummy bridges and an assembled [`AgentRuntime`].
#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::sync::Mutex;

use agent_core::model::{
    ModelClient, ModelError, ModelInfo, ModelRequest, ModelResolver, ModelStream, ProviderApi,
    ResolvedModel,
};
use agent_core::LocalShellRunner;
use agent_protocol::{
    AgentEvent, AgentMessage, AssistantContent, AssistantDelta, LlmContent, StopReason,
};
use agent_runtime::{
    AgentRuntime, AgentSessionHandle, ModelsBackend, RuntimeOptions, UnsupportedBrowserBridge,
    UnsupportedFilesUiBridge, UnsupportedTerminalBridge,
};
use bridge_api::HostBridges;
use session_store::paths::AgentPaths;
use tempfile::TempDir;
use tokio::sync::{broadcast, Notify};

/// Scripted model: one vector of deltas per turn; every request is recorded.
pub struct ScriptedModel {
    pub turns: Vec<Vec<AssistantDelta>>,
    pub current: Mutex<usize>,
    pub requests: Arc<Mutex<Vec<ModelRequest>>>,
    /// When set, every `stream` call waits on this notify before streaming.
    pub gate: Option<Arc<Notify>>,
    /// Notified once a request has entered `stream` (gate held open).
    pub entered: Option<Arc<Notify>>,
    /// Replayed for every compaction summary request (system prompt marker),
    /// independent of the regular turn queue.
    pub summary_turn: Option<Vec<AssistantDelta>>,
    gate_open: Arc<AtomicBool>,
}

impl ScriptedModel {
    pub fn new(turns: Vec<Vec<AssistantDelta>>) -> Self {
        Self {
            turns,
            current: Mutex::new(0),
            requests: Arc::new(Mutex::new(Vec::new())),
            gate: None,
            entered: None,
            summary_turn: None,
            gate_open: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Block every `stream` call until [`Self::release`] is called.
    pub fn gate(&mut self) -> (Arc<Notify>, Arc<Notify>) {
        let gate = Arc::new(Notify::new());
        let entered = Arc::new(Notify::new());
        self.gate = Some(gate.clone());
        self.entered = Some(entered.clone());
        (gate, entered)
    }

    /// Open the gate: waiting calls resume and later calls skip the barrier.
    pub fn release(&self) {
        self.gate_open.store(true, Ordering::Relaxed);
        if let Some(gate) = &self.gate {
            gate.notify_waiters();
        }
    }

    /// Text blocks carried by every recorded request, in order.
    pub fn request_texts(&self) -> Vec<String> {
        let guard = self.requests.lock().unwrap();
        guard
            .iter()
            .flat_map(|r| r.messages.iter())
            .flat_map(|m| m.content.iter())
            .filter_map(|c| match c {
                LlmContent::Text { text } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    /// Number of recorded requests.
    pub fn request_count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
}

#[async_trait::async_trait]
impl ModelClient for ScriptedModel {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let is_summary = request
            .system_prompt
            .as_deref()
            .unwrap_or_default()
            .contains("压缩器");
        self.requests.lock().unwrap().push(request);
        if let Some(entered) = &self.entered {
            entered.notify_one();
        }
        if let Some(gate) = &self.gate {
            if !self.gate_open.load(Ordering::Relaxed) {
                gate.notified().await;
            }
        }
        let script = if is_summary {
            self.summary_turn.clone().unwrap_or_default()
        } else {
            let idx = {
                let mut c = self.current.lock().unwrap();
                let i = *c;
                *c += 1;
                i
            };
            self.turns.get(idx).cloned().unwrap_or_default()
        };
        let (tx, rx) = tokio::sync::mpsc::channel::<AssistantDelta>(32);
        tokio::spawn(async move {
            for ev in script {
                if tx.send(ev).await.is_err() {
                    break;
                }
            }
        });
        Ok(rx)
    }
}

/// Resolver returning a fixed mock endpoint with configurable window.
pub struct MockResolver {
    pub provider: String,
    pub model_id: String,
    pub context_window: u32,
    pub max_tokens: u32,
}

impl MockResolver {
    pub fn new(provider: &str, model_id: &str, context_window: u32, max_tokens: u32) -> Self {
        Self {
            provider: provider.to_string(),
            model_id: model_id.to_string(),
            context_window,
            max_tokens,
        }
    }
}

#[async_trait::async_trait]
impl ModelResolver for MockResolver {
    async fn resolve(&self, _provider: &str, _model_id: &str) -> Result<ResolvedModel, ModelError> {
        Ok(ResolvedModel {
            provider: self.provider.clone(),
            model_id: self.model_id.clone(),
            api: ProviderApi::Anthropic,
            base_url: "http://localhost".to_string(),
            api_key: "test-key".to_string(),
            headers: Vec::new(),
            context_window: self.context_window,
            max_tokens: self.max_tokens,
            supports_images: false,
            supports_reasoning: true,
        })
    }

    fn list_models(&self) -> Vec<ModelInfo> {
        vec![ModelInfo {
            provider: self.provider.clone(),
            model_id: self.model_id.clone(),
            api: ProviderApi::Anthropic,
            display_name: None,
            context_window: self.context_window,
            max_tokens: self.max_tokens,
            supports_images: false,
            supports_reasoning: true,
        }]
    }
}

/// Assembled runtime for a test.
pub struct TestEnv {
    pub runtime: Arc<AgentRuntime>,
    pub handle: AgentSessionHandle,
    #[allow(dead_code)]
    pub events: broadcast::Receiver<AgentEvent>,
    #[allow(dead_code)]
    pub model: Option<Arc<ScriptedModel>>,
    #[allow(dead_code)]
    pub _temp: Option<TempDir>,
}

/// Build an agent home in a temp dir and assemble a runtime wired to the
/// scripted model.
pub async fn setup(turns: Vec<Vec<AssistantDelta>>) -> TestEnv {
    let temp = TempDir::new().unwrap();
    let mut env = setup_with_temp(&temp, turns).await;
    env._temp = Some(temp);
    env
}

/// Build a runtime over an externally-owned temp dir (used by tests that need
/// to seed files in the session cwd).
pub async fn setup_with_temp(temp: &TempDir, turns: Vec<Vec<AssistantDelta>>) -> TestEnv {
    let paths = AgentPaths::new(temp.path().to_path_buf());
    let client = Arc::new(ScriptedModel::new(turns));
    let resolver = Arc::new(MockResolver::new("mock", "mock-model", 32_768, 4_096));
    let models = ModelsBackend {
        client: client.clone(),
        resolver,
        registry: None,
    };
    let bridges = HostBridges {
        shell: Arc::new(LocalShellRunner),
        terminal: Arc::new(UnsupportedTerminalBridge),
        browser: Arc::new(UnsupportedBrowserBridge),
        files_ui: Arc::new(UnsupportedFilesUiBridge),
    };
    let options = RuntimeOptions {
        paths,
        bridges,
        models,
        bundled_skills_dir: None,
        external_extensions_dir: None,
        default_cwd: temp.path().to_path_buf(),
        initial_session_file: None,
        ui_attached: true,
        extra_skill_dirs: Vec::new(),
    };
    let runtime = AgentRuntime::new(options).unwrap();
    let handle = runtime.handle();
    let events = handle.subscribe_events();
    TestEnv {
        runtime,
        handle,
        events,
        model: Some(client),
        _temp: None,
    }
}

/// A one-shot text delta turn.
pub fn text_turn(text: &str) -> Vec<AssistantDelta> {
    vec![
        AssistantDelta::TextStart,
        AssistantDelta::TextDelta {
            delta: text.to_string(),
        },
        AssistantDelta::TextEnd,
        AssistantDelta::Done {
            message: agent_message_text(text),
        },
    ]
}

/// Build a finished assistant text message for the `Done` delta.
pub fn agent_message_text(text: &str) -> AgentMessage {
    AgentMessage::Assistant {
        content: vec![AssistantContent::Text {
            text: text.to_string(),
        }],
        api: None,
        provider: Some("mock".to_string()),
        model: Some("mock-model".to_string()),
        stop_reason: Some(StopReason::Stop),
        error_message: None,
        usage: None,
        timestamp: agent_protocol::now_ms(),
    }
}

/// Build a finished assistant message carrying one tool-call block.
pub fn agent_message_tool_call(call_id: &str, name: &str, arguments_json: &str) -> AgentMessage {
    AgentMessage::Assistant {
        content: vec![AssistantContent::ToolCall {
            id: call_id.to_string(),
            name: name.to_string(),
            arguments_json: arguments_json.to_string(),
            raw_arguments: None,
        }],
        api: None,
        provider: Some("mock".to_string()),
        model: Some("mock-model".to_string()),
        stop_reason: Some(StopReason::ToolUse),
        error_message: None,
        usage: None,
        timestamp: agent_protocol::now_ms(),
    }
}

/// A turn whose finished message calls one tool.
pub fn tool_call_turn(call_id: &str, name: &str, arguments_json: &str) -> Vec<AssistantDelta> {
    vec![
        AssistantDelta::ToolCallStart {
            index: 0,
            id: call_id.to_string(),
            name: name.to_string(),
        },
        AssistantDelta::ToolCallEnd { index: 0 },
        AssistantDelta::Done {
            message: agent_message_tool_call(call_id, name, arguments_json),
        },
    ]
}

/// Drain events until an `AgentEnd` is seen (or the channel closes).
#[allow(dead_code)]
pub async fn collect_until_end(events: &mut broadcast::Receiver<AgentEvent>) -> Vec<AgentEvent> {
    let mut out = Vec::new();
    while let Ok(event) = events.recv().await {
        let done = matches!(
            event.payload,
            agent_protocol::AgentEventPayload::AgentEnd { .. }
        );
        out.push(event);
        if done {
            break;
        }
    }
    out
}
