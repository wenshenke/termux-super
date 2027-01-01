//! Shared offline test fixtures: scripted model client/resolver, temp agent
//! home, dummy bridges and an assembled [`AgentRuntime`].

use std::sync::Arc;

use agent_core::model::{
    ModelClient, ModelError, ModelInfo, ModelRequest, ModelResolver, ModelStream, ProviderApi,
    ResolvedModel,
};
use agent_core::LocalShellRunner;
use agent_protocol::{AgentEvent, AssistantDelta};
use agent_runtime::{
    AgentRuntime, AgentSessionHandle, ModelsBackend, RuntimeOptions, UnsupportedBrowserBridge,
    UnsupportedFilesUiBridge, UnsupportedTerminalBridge,
};
use bridge_api::HostBridges;
use session_store::paths::AgentPaths;
use tempfile::TempDir;
use tokio::sync::broadcast;

/// Scripted model: one vector of deltas per turn; channel closes after them.
pub struct ScriptedModel {
    pub turns: Vec<Vec<AssistantDelta>>,
    pub current: std::sync::Mutex<usize>,
}

impl ScriptedModel {
    pub fn new(turns: Vec<Vec<AssistantDelta>>) -> Self {
        Self {
            turns,
            current: std::sync::Mutex::new(0),
        }
    }
}

#[async_trait::async_trait]
impl ModelClient for ScriptedModel {
    async fn stream(&self, _request: ModelRequest) -> Result<ModelStream, ModelError> {
        let idx = {
            let mut c = self.current.lock().unwrap();
            let i = *c;
            *c += 1;
            i
        };
        let script = self.turns.get(idx).cloned().unwrap_or_default();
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

/// Resolver returning a fixed mock endpoint.
pub struct MockResolver {
    pub provider: String,
    pub model_id: String,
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
            context_window: 32_768,
            max_tokens: 4_096,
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
            context_window: 32_768,
            max_tokens: 4_096,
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
    pub _temp: TempDir,
}

/// Build an agent home in a temp dir and assemble a runtime wired to the
/// scripted model.
pub async fn setup(turns: Vec<Vec<AssistantDelta>>) -> TestEnv {
    let temp = TempDir::new().unwrap();
    let paths = AgentPaths::new(temp.path().to_path_buf());
    let client = Arc::new(ScriptedModel::new(turns));
    let resolver = Arc::new(MockResolver {
        provider: "mock".to_string(),
        model_id: "mock-model".to_string(),
    });
    let models = ModelsBackend { client, resolver };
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
        _temp: temp,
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
            message: agent_protocol::AgentMessage::Assistant {
                content: vec![agent_protocol::AssistantContent::text(text)],
                api: None,
                provider: Some("mock".to_string()),
                model: Some("mock-model".to_string()),
                stop_reason: Some(agent_protocol::StopReason::Stop),
                error_message: None,
                usage: None,
                timestamp: agent_protocol::now_ms(),
            },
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
